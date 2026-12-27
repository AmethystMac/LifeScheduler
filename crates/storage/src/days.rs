//! Reads and saves the days the user has started.

use chrono::NaiveDate;
use lifescheduler_core::day::DayType;
use rusqlite::{Connection, params};
use serde_json::json;

use crate::{Db, StorageError};

/// A day the user has started. Times are UTC Unix seconds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredDay {
    pub day_type: DayType,
    /// The user's order of the categories for this day, first one first. `None` means the
    /// config's order.
    pub priority: Option<Vec<String>>,
    pub started_at: i64,
    /// Workdays only: when work was over and the evening began.
    pub work_ended_at: Option<i64>,
}

impl Db {
    /// The day with this logical date, or `None` if the user hasn't started it.
    pub fn day_on(&self, date: NaiveDate) -> Result<Option<StoredDay>, StorageError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT day_type, priority, started_at, work_ended_at
             FROM day WHERE logical_date = ?1",
        )?;
        let mut rows = stmt.query([date.to_string()])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        Ok(Some(StoredDay {
            day_type: day_type_from_text(row.get(0)?)?,
            priority: priority_from_text(row.get(1)?)?,
            started_at: row.get(2)?,
            work_ended_at: row.get(3)?,
        }))
    }

    /// Every workday that has not been ended yet, oldest first, and when it was started.
    pub fn open_workdays(&self) -> Result<Vec<(NaiveDate, i64)>, StorageError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT logical_date, started_at FROM day
             WHERE day_type = 'workday' AND work_ended_at IS NULL
             ORDER BY logical_date",
        )?;
        let mut rows = stmt.query([])?;
        let mut open = Vec::new();
        while let Some(row) = rows.next()? {
            open.push((date_from_text(row.get(0)?)?, row.get(1)?));
        }
        Ok(open)
    }

    /// Ends the workday with this logical date at `at`, unless it already has an end.
    pub fn end_workday(&mut self, date: NaiveDate, at: i64) -> Result<(), StorageError> {
        self.conn.execute(
            "UPDATE day SET work_ended_at = ?2
             WHERE logical_date = ?1 AND day_type = 'workday' AND work_ended_at IS NULL",
            params![date.to_string(), at],
        )?;
        Ok(())
    }
}

/// Saves `day` under this logical date, replacing what was stored for it.
pub(crate) fn save_day(
    conn: &Connection,
    date: NaiveDate,
    day: &StoredDay,
) -> Result<(), StorageError> {
    conn.execute(
        "INSERT INTO day (logical_date, day_type, priority, started_at, work_ended_at)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (logical_date) DO UPDATE SET
             day_type = excluded.day_type,
             priority = excluded.priority,
             started_at = excluded.started_at,
             work_ended_at = excluded.work_ended_at",
        params![
            date.to_string(),
            day_type_to_text(day.day_type),
            day.priority.as_ref().map(|names| json!(names).to_string()),
            day.started_at,
            day.work_ended_at,
        ],
    )?;
    Ok(())
}

fn date_from_text(text: String) -> Result<NaiveDate, StorageError> {
    text.parse().map_err(|_| StorageError::UnreadableValue {
        column: "logical_date",
        value: text,
    })
}

fn priority_from_text(text: Option<String>) -> Result<Option<Vec<String>>, StorageError> {
    let Some(text) = text else {
        return Ok(None);
    };
    match serde_json::from_str(&text) {
        Ok(names) => Ok(Some(names)),
        Err(_) => Err(StorageError::UnreadableValue {
            column: "priority",
            value: text,
        }),
    }
}

pub(crate) fn day_type_to_text(day_type: DayType) -> &'static str {
    match day_type {
        DayType::Workday => "workday",
        DayType::Weekend => "weekend",
        DayType::DayOff => "day_off",
    }
}

pub(crate) fn day_type_from_text(text: String) -> Result<DayType, StorageError> {
    match text.as_str() {
        "workday" => Ok(DayType::Workday),
        "weekend" => Ok(DayType::Weekend),
        "day_off" => Ok(DayType::DayOff),
        _ => Err(StorageError::UnreadableValue {
            column: "day_type",
            value: text,
        }),
    }
}
