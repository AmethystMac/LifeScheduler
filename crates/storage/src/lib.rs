//! SQLite storage for LifeScheduler.
#![forbid(unsafe_code)]

mod commands;
mod days;
mod events;
mod migrations;
mod nudges;
mod plans;
mod retention;
mod spans;
mod work_mode;

use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};

pub use commands::{Command, CommandError, CommandOutcome, PendingCommand, send_command};
pub use days::StoredDay;
pub use events::SystemEvent;
pub use migrations::SCHEMA_VERSION;
pub use plans::{StoredBlock, StoredPlan};
pub use retention::{COMMAND_RETENTION_DAYS, CleanedUp, RAW_RETENTION_DAYS};
pub use spans::{AppTotal, CategoryTotal, TitleTotal};

/// How long a write waits for the other process (daemon or UI) to release the database.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error(
        "database schema version {found} is newer than this app supports ({supported}); \
         update LifeScheduler"
    )]
    SchemaTooNew { found: u32, supported: u32 },
    #[error(
        "database schema version {found} is older than this app needs ({needed}); \
         start LifeScheduler to update it"
    )]
    SchemaTooOld { found: u32, needed: u32 },
    #[error("could not switch the database to WAL mode (journal_mode is {0})")]
    WalUnavailable(String),
    #[error("the database has an unreadable {column}: {value:?}")]
    UnreadableValue { column: &'static str, value: String },
    #[error("command {0} is not waiting to be carried out")]
    CommandNotPending(i64),
}

/// An open, migrated database connection.
pub struct Db {
    conn: Connection,
}

impl Db {
    /// Opens (or creates) the database file in WAL mode and brings its schema up to date.
    pub fn open(path: &Path) -> Result<Self, StorageError> {
        let conn = Connection::open(path)?;
        let mode: String =
            conn.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0))?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Err(StorageError::WalUnavailable(mode));
        }
        Self::prepare(conn)
    }

    /// Opens an existing database only for reading. It is never created or migrated here, so it must
    /// already have the schema this build understands.
    pub fn open_read_only(path: &Path) -> Result<Self, StorageError> {
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = Connection::open_with_flags(path, flags)?;
        conn.busy_timeout(BUSY_TIMEOUT)?;
        migrations::check_up_to_date(&conn)?;
        Ok(Self { conn })
    }

    /// A private in-memory database with the full schema, for tests.
    pub fn open_in_memory() -> Result<Self, StorageError> {
        Self::prepare(Connection::open_in_memory()?)
    }

    fn prepare(conn: Connection) -> Result<Self, StorageError> {
        conn.pragma_update(None, "foreign_keys", true)?;
        conn.busy_timeout(BUSY_TIMEOUT)?;
        let mut db = Self { conn };
        db.migrate()?;
        Ok(db)
    }

    /// Applies any migrations the database doesn't have yet. Safe to call repeatedly.
    pub fn migrate(&mut self) -> Result<(), StorageError> {
        migrations::migrate(&mut self.conn)
    }

    /// The schema version stored in the database (`PRAGMA user_version`).
    pub fn schema_version(&self) -> Result<u32, StorageError> {
        migrations::current_version(&self.conn)
    }

    /// The underlying connection, for queries that don't have a typed method yet.
    pub fn connection(&self) -> &Connection {
        &self.conn
    }
}
