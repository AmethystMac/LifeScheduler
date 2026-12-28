//! Remembers when the user was reminded that it is bedtime.

use crate::{Db, StorageError};

impl Db {
    /// When the last bedtime reminder was shown (UTC Unix seconds), or `None` if there was none.
    pub fn last_bedtime_nudge(&self) -> Result<Option<i64>, StorageError> {
        Ok(self
            .conn
            .query_row("SELECT MAX(shown_at) FROM bedtime_nudge", [], |row| {
                row.get(0)
            })?)
    }

    /// Saves that a bedtime reminder was shown at `at`.
    pub fn record_bedtime_nudge(&mut self, at: i64) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT OR IGNORE INTO bedtime_nudge (shown_at) VALUES (?1)",
            [at],
        )?;
        Ok(())
    }
}
