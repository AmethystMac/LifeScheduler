//! Schema migrations, tracked with `PRAGMA user_version`.
//!
//! Migration N (1-based) brings the schema from version N-1 to N. Each one runs in its own
//! transaction together with the version bump, so a failed migration leaves nothing behind.

use rusqlite::Connection;

use crate::StorageError;

/// Migrations in order. Never edit a released one; add a new file instead.
const MIGRATIONS: &[&str] = &[
    include_str!("sql/0001_init.sql"),
    include_str!("sql/0002_span_start_unique.sql"),
    include_str!("sql/0003_day_priority.sql"),
    include_str!("sql/0004_workday.sql"),
    include_str!("sql/0005_plan_anytime.sql"),
    include_str!("sql/0006_bedtime_nudge.sql"),
];

/// The schema version this build creates and understands.
pub const SCHEMA_VERSION: u32 = MIGRATIONS.len() as u32;

pub(crate) fn current_version(conn: &Connection) -> Result<u32, StorageError> {
    Ok(conn.pragma_query_value(None, "user_version", |row| row.get(0))?)
}

/// Fails unless the database has exactly the schema this build understands.
pub(crate) fn check_up_to_date(conn: &Connection) -> Result<(), StorageError> {
    let found = check_not_too_new(conn)?;
    if found < SCHEMA_VERSION {
        return Err(StorageError::SchemaTooOld {
            found,
            needed: SCHEMA_VERSION,
        });
    }
    Ok(())
}

/// Returns the current version, or an error if a newer build has already upgraded the database.
fn check_not_too_new(conn: &Connection) -> Result<u32, StorageError> {
    let found = current_version(conn)?;
    if found > SCHEMA_VERSION {
        return Err(StorageError::SchemaTooNew {
            found,
            supported: SCHEMA_VERSION,
        });
    }
    Ok(found)
}

/// Applies every migration newer than the database's current version.
pub(crate) fn migrate(conn: &mut Connection) -> Result<(), StorageError> {
    let found = check_not_too_new(conn)?;
    for (index, sql) in MIGRATIONS.iter().enumerate().skip(found as usize) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", index as u32 + 1)?;
        tx.commit()?;
    }
    Ok(())
}
