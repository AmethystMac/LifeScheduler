//! Reads and saves the days the user has started.

use chrono::NaiveDate;
use lifescheduler_core::day::DayType;
use rusqlite::{Connection, params};

use crate::{Db, StorageError};

/// A day the user has started. Times are UTC Unix seconds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredDay {
    pub day_type: DayType,
    /// The category the user put first for this day, if any.
    pub focus_category: Option<String>,
    pub started_at: i64,
    /// WFH days only: when the user ended the workday.
    pub work_ended_at: Option<i64>,
}

impl Db {
    /// The day with this logical date, or `None` if the user hasn't started it.
    pub fn day_on(&self, date: NaiveDate) -> Result<Option<StoredDay>, StorageError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT day_type, focus_category, started_at, work_ended_at
             FROM day WHERE logical_date = ?1",
        )?;
        let mut rows = stmt.query([date.to_string()])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        Ok(Some(StoredDay {
            day_type: day_type_from_text(row.get(0)?)?,
            focus_category: row.get(1)?,
            started_at: row.get(2)?,
            work_ended_at: row.get(3)?,
        }))
    }
}

/// Saves `day` under this logical date, replacing what was stored for it.
pub(crate) fn save_day(
    conn: &Connection,
    date: NaiveDate,
    day: &StoredDay,
) -> Result<(), StorageError> {
    conn.execute(
        "INSERT INTO day (logical_date, day_type, focus_category, started_at, work_ended_at)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (logical_date) DO UPDATE SET
             day_type = excluded.day_type,
             focus_category = excluded.focus_category,
             started_at = excluded.started_at,
             work_ended_at = excluded.work_ended_at",
        params![
            date.to_string(),
            day_type_to_text(day.day_type),
            day.focus_category,
            day.started_at,
            day.work_ended_at,
        ],
    )?;
    Ok(())
}

pub(crate) fn day_type_to_text(day_type: DayType) -> &'static str {
    match day_type {
        DayType::Wfh => "wfh",
        DayType::Evening => "evening",
        DayType::Weekend => "weekend",
        DayType::DayOff => "day_off",
    }
}

pub(crate) fn day_type_from_text(text: String) -> Result<DayType, StorageError> {
    match text.as_str() {
        "wfh" => Ok(DayType::Wfh),
        "evening" => Ok(DayType::Evening),
        "weekend" => Ok(DayType::Weekend),
        "day_off" => Ok(DayType::DayOff),
        _ => Err(StorageError::UnreadableValue {
            column: "day_type",
            value: text,
        }),
    }
}
