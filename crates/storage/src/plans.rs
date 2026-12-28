//! Saves the plans of a day and reads them back. A new plan is a new version; the old ones stay.

use chrono::NaiveDate;
use lifescheduler_core::activity::WORK;
use lifescheduler_core::planner::{AnytimeBlock, BlockKind, PlanReason};
use rusqlite::params;

use crate::{Db, StorageError};

/// What a free block has instead of a category.
const FREE: &str = "Free";

/// A saved plan. Times are UTC Unix seconds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredPlan {
    /// Counts from 1 on every day.
    pub version: u32,
    pub created_at: i64,
    pub reason: PlanReason,
    /// In order, without gaps or overlaps.
    pub blocks: Vec<StoredBlock>,
    /// Tasks that may be done whenever the user likes.
    pub anytime: Vec<AnytimeBlock>,
}

/// One planned stretch of time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredBlock {
    pub start_at: i64,
    pub end_at: i64,
    pub kind: BlockKind,
    /// When the user was told that it starts, or `None` if they weren't yet.
    pub notified_at: Option<i64>,
}

impl Db {
    /// Saves a plan for this logical date as its next version, and returns that. Either all of it
    /// is saved or nothing.
    ///
    /// A block that was announced in an earlier version of the day (same start, kind and category)
    /// stays announced, because a new plan repeats the blocks that are past or still going on.
    pub fn save_plan(
        &mut self,
        date: NaiveDate,
        created_at: i64,
        reason: PlanReason,
        blocks: &[StoredBlock],
        anytime: &[AnytimeBlock],
    ) -> Result<u32, StorageError> {
        let date = date.to_string();
        // Dropping the transaction on an error undoes all of it.
        let tx = self.conn.transaction()?;
        let version: u32 = tx.query_row(
            "SELECT COALESCE(MAX(version), 0) + 1 FROM plan WHERE logical_date = ?1",
            [&date],
            |row| row.get(0),
        )?;
        tx.execute(
            "INSERT INTO plan (logical_date, version, created_at, reason) VALUES (?1, ?2, ?3, ?4)",
            params![date, version, created_at, reason_to_text(reason)],
        )?;
        for block in blocks {
            let (kind, category) = kind_to_text(&block.kind);
            tx.prepare_cached(
                "INSERT INTO plan_block
                     (logical_date, version, start_at, end_at, category, kind, notified_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, COALESCE(?7, (
                     SELECT MIN(notified_at) FROM plan_block
                     WHERE logical_date = ?1 AND start_at = ?3 AND category = ?5 AND kind = ?6)))",
            )?
            .execute(params![
                date,
                version,
                block.start_at,
                block.end_at,
                category,
                kind,
                block.notified_at
            ])?;
        }
        for task in anytime {
            tx.execute(
                "INSERT INTO plan_anytime (logical_date, version, category, minutes)
                 VALUES (?1, ?2, ?3, ?4)",
                params![date, version, task.category, task.minutes],
            )?;
        }
        tx.commit()?;
        Ok(version)
    }

    /// The newest plan for this logical date, or `None` if there is none.
    pub fn latest_plan(&self, date: NaiveDate) -> Result<Option<StoredPlan>, StorageError> {
        let date = date.to_string();
        let mut stmt = self.conn.prepare_cached(
            "SELECT version, created_at, reason FROM plan
             WHERE logical_date = ?1 ORDER BY version DESC LIMIT 1",
        )?;
        let mut rows = stmt.query([&date])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        let version = row.get(0)?;
        Ok(Some(StoredPlan {
            version,
            created_at: row.get(1)?,
            reason: reason_from_text(row.get(2)?)?,
            blocks: self.plan_blocks(&date, version)?,
            anytime: self.plan_anytime(&date, version)?,
        }))
    }

    /// Remembers that the user was told at `at` that the block of this plan version with this start
    /// begins. The first time counts. Returns whether it was set now: `false` if it was set before
    /// or there is no such block.
    pub fn mark_block_notified(
        &mut self,
        date: NaiveDate,
        version: u32,
        start_at: i64,
        at: i64,
    ) -> Result<bool, StorageError> {
        let changed = self.conn.execute(
            "UPDATE plan_block SET notified_at = ?4
             WHERE logical_date = ?1 AND version = ?2 AND start_at = ?3 AND notified_at IS NULL",
            params![date.to_string(), version, start_at, at],
        )?;
        Ok(changed > 0)
    }

    fn plan_blocks(&self, date: &str, version: u32) -> Result<Vec<StoredBlock>, StorageError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT start_at, end_at, kind, category, notified_at FROM plan_block
             WHERE logical_date = ?1 AND version = ?2 ORDER BY start_at",
        )?;
        let mut rows = stmt.query(params![date, version])?;
        let mut blocks = Vec::new();
        while let Some(row) = rows.next()? {
            blocks.push(StoredBlock {
                start_at: row.get(0)?,
                end_at: row.get(1)?,
                kind: kind_from_text(row.get(2)?, row.get(3)?)?,
                notified_at: row.get(4)?,
            });
        }
        Ok(blocks)
    }

    fn plan_anytime(&self, date: &str, version: u32) -> Result<Vec<AnytimeBlock>, StorageError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT category, minutes FROM plan_anytime
             WHERE logical_date = ?1 AND version = ?2 ORDER BY id",
        )?;
        let rows = stmt.query_map(params![date, version], |row| {
            Ok(AnytimeBlock {
                category: row.get(0)?,
                minutes: row.get(1)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

/// The kind and the category to store for a block.
fn kind_to_text(kind: &BlockKind) -> (&'static str, &str) {
    match kind {
        BlockKind::Fixed(name) => ("meal", name),
        BlockKind::Work => ("work", WORK),
        BlockKind::Allowance(category) => ("allowance", category),
        BlockKind::Task(category) => ("task", category),
        BlockKind::Free => ("free", FREE),
    }
}

fn kind_from_text(kind: String, category: String) -> Result<BlockKind, StorageError> {
    match kind.as_str() {
        "meal" => Ok(BlockKind::Fixed(category)),
        "work" => Ok(BlockKind::Work),
        "allowance" => Ok(BlockKind::Allowance(category)),
        "task" => Ok(BlockKind::Task(category)),
        "free" => Ok(BlockKind::Free),
        _ => Err(StorageError::UnreadableValue {
            column: "kind",
            value: kind,
        }),
    }
}

fn reason_to_text(reason: PlanReason) -> &'static str {
    match reason {
        PlanReason::DayStart => "day_start",
        PlanReason::WorkModeOff => "work_mode_off",
        PlanReason::WorkEnd => "work_end",
        PlanReason::ConfigReload => "config_reload",
        PlanReason::Manual => "manual",
    }
}

fn reason_from_text(text: String) -> Result<PlanReason, StorageError> {
    match text.as_str() {
        "day_start" => Ok(PlanReason::DayStart),
        "work_mode_off" => Ok(PlanReason::WorkModeOff),
        "work_end" => Ok(PlanReason::WorkEnd),
        "config_reload" => Ok(PlanReason::ConfigReload),
        "manual" => Ok(PlanReason::Manual),
        _ => Err(StorageError::UnreadableValue {
            column: "reason",
            value: text,
        }),
    }
}
