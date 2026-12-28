//! Keeps the database small and private: old details are added up per day and then deleted.

use chrono::{Days, NaiveDate};

use crate::{Db, StorageError};

/// How many days before today keep their spans, window titles included.
pub const RAW_RETENTION_DAYS: u32 = 90;

/// How many days a command is kept after it was handled.
pub const COMMAND_RETENTION_DAYS: u32 = 7;

const SECONDS_PER_DAY: i64 = 24 * 60 * 60;

/// How many rows a clean-up deleted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CleanedUp {
    pub spans: usize,
    pub commands: usize,
}

impl Db {
    /// Adds up the spans of the days that are more than [`RAW_RETENTION_DAYS`] before `today` and
    /// deletes them, together with commands handled more than [`COMMAND_RETENTION_DAYS`] before
    /// `now` (UTC Unix seconds). The totals are kept forever. All of it happens or none of it.
    pub fn clean_up(&mut self, today: NaiveDate, now: i64) -> Result<CleanedUp, StorageError> {
        // Before the first date there is, there is nothing to delete.
        let first_kept = today
            .checked_sub_days(Days::new(u64::from(RAW_RETENTION_DAYS)))
            .unwrap_or(NaiveDate::MIN)
            .to_string();
        let handled_before = now - i64::from(COMMAND_RETENTION_DAYS) * SECONDS_PER_DAY;

        // Dropping the transaction on an error undoes all of it.
        let tx = self.conn.transaction()?;
        // Added to a total that is already there: its spans are gone, and time off that ended just
        // now can still bring new ones for that day.
        tx.execute(
            "INSERT INTO daily_summary (logical_date, category, exe, seconds)
             SELECT logical_date, category, IFNULL(exe, ''), SUM(end_at - start_at)
             FROM span WHERE logical_date < ?1
             GROUP BY 1, 2, 3
             ON CONFLICT DO UPDATE SET seconds = seconds + excluded.seconds",
            [&first_kept],
        )?;
        let spans = tx.execute("DELETE FROM span WHERE logical_date < ?1", [&first_kept])?;
        let commands = tx.execute(
            "DELETE FROM command WHERE processed_at < ?1",
            [handled_before],
        )?;
        tx.commit()?;
        Ok(CleanedUp { spans, commands })
    }
}
