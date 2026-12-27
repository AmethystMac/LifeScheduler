//! Records when Work Mode was on. Sessions can cross days; the one without an end is still on.

use rusqlite::{Connection, OptionalExtension};

use crate::{Db, StorageError};

impl Db {
    /// When Work Mode was turned on (UTC Unix seconds), or `None` while it is off.
    pub fn work_mode_since(&self) -> Result<Option<i64>, StorageError> {
        Ok(self
            .conn
            .query_row(
                "SELECT start_at FROM work_mode_session WHERE end_at IS NULL
                 ORDER BY id DESC LIMIT 1",
                [],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// Saves that Work Mode was turned on at `at`. A session that was left open ends there, so
    /// that at most one is open.
    pub fn start_work_mode(&mut self, at: i64) -> Result<(), StorageError> {
        let tx = self.conn.transaction()?;
        end_open_session(&tx, at)?;
        tx.execute("INSERT INTO work_mode_session (start_at) VALUES (?1)", [at])?;
        tx.commit()?;
        Ok(())
    }

    /// Saves that Work Mode was turned off at `at`. Does nothing if it is off.
    pub fn end_work_mode(&mut self, at: i64) -> Result<(), StorageError> {
        end_open_session(&self.conn, at)
    }
}

/// Never ends a session before its start, even if the clock was set back in between.
fn end_open_session(conn: &Connection, at: i64) -> Result<(), StorageError> {
    conn.execute(
        "UPDATE work_mode_session SET end_at = MAX(start_at, ?1) WHERE end_at IS NULL",
        [at],
    )?;
    Ok(())
}
