#![allow(clippy::unwrap_used, reason = "test helpers fail loudly on purpose")]

use std::path::PathBuf;

use lifescheduler_storage::{Db, SCHEMA_VERSION, StorageError, SystemEvent};

/// A folder of its own for one test, removed again afterwards.
struct TestDir(PathBuf);

impl TestDir {
    fn new(test: &str) -> Self {
        let name = format!("lifescheduler-read-only-{test}-{}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn db_file(&self) -> PathBuf {
        self.0.join("data.db")
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_reader_sees_what_the_open_writer_has_saved_and_saves_later() {
    let dir = TestDir::new("both-open");
    let mut writer = Db::open(&dir.db_file()).unwrap();
    writer.record_event(100, SystemEvent::AppStart).unwrap();
    let reader = Db::open_read_only(&dir.db_file()).unwrap();
    assert_eq!(
        reader.events_since(0).unwrap(),
        [(100, SystemEvent::AppStart)]
    );
    writer.record_event(200, SystemEvent::Lock).unwrap();
    assert_eq!(
        reader.events_since(0).unwrap(),
        [(100, SystemEvent::AppStart), (200, SystemEvent::Lock)]
    );
}

#[test]
fn a_reader_works_when_nobody_else_has_the_database_open() {
    let dir = TestDir::new("alone");
    let mut writer = Db::open(&dir.db_file()).unwrap();
    writer.record_event(100, SystemEvent::AppStart).unwrap();
    drop(writer);
    let reader = Db::open_read_only(&dir.db_file()).unwrap();
    assert_eq!(reader.events_since(0).unwrap().len(), 1);
}

#[test]
fn a_reader_cannot_write_and_does_not_stop_the_writer() {
    let dir = TestDir::new("write");
    let mut writer = Db::open(&dir.db_file()).unwrap();
    let mut reader = Db::open_read_only(&dir.db_file()).unwrap();
    assert!(reader.record_event(100, SystemEvent::Lock).is_err());
    writer.record_event(200, SystemEvent::Unlock).unwrap();
    assert_eq!(
        reader.events_since(0).unwrap(),
        [(200, SystemEvent::Unlock)]
    );
}

#[test]
fn a_missing_database_is_an_error_and_is_not_created() {
    let dir = TestDir::new("missing");
    assert!(matches!(
        Db::open_read_only(&dir.db_file()),
        Err(StorageError::Sqlite(rusqlite::Error::SqliteFailure(..)))
    ));
    assert!(!dir.db_file().exists());
}

#[test]
fn an_older_database_is_refused_and_left_as_it_was() {
    let dir = TestDir::new("older");
    let raw = rusqlite::Connection::open(dir.db_file()).unwrap();
    raw.execute_batch(include_str!("../src/sql/0001_init.sql"))
        .unwrap();
    raw.pragma_update(None, "user_version", 1).unwrap();
    assert!(matches!(
        Db::open_read_only(&dir.db_file()),
        Err(StorageError::SchemaTooOld {
            found: 1,
            needed: SCHEMA_VERSION
        })
    ));
    let version: u32 = raw
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(version, 1);
}

#[test]
fn a_newer_database_is_refused() {
    let dir = TestDir::new("newer");
    let writer = Db::open(&dir.db_file()).unwrap();
    writer
        .connection()
        .pragma_update(None, "user_version", 99)
        .unwrap();
    assert!(matches!(
        Db::open_read_only(&dir.db_file()),
        Err(StorageError::SchemaTooNew { found: 99, .. })
    ));
}
