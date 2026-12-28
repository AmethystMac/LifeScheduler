#![allow(clippy::unwrap_used, reason = "test helpers fail loudly on purpose")]

use std::path::PathBuf;

use chrono::NaiveDate;
use lifescheduler_core::day::DayType;
use lifescheduler_storage::{Db, StoredDay};

const TABLES: [&str; 10] = [
    "bedtime_nudge",
    "command",
    "daily_summary",
    "day",
    "plan",
    "plan_anytime",
    "plan_block",
    "span",
    "system_event",
    "work_mode_session",
];

const INSERT_SPAN: &str = "INSERT INTO span (logical_date, start_at, end_at, state, category) \
     VALUES ('2026-12-17', 100, 200, 'away', 'Away')";

fn table_names(db: &Db) -> Vec<String> {
    let mut stmt = db
        .connection()
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
        .unwrap();
    stmt.query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// A fresh, empty folder under the system temp dir for one test.
fn temp_dir(test: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "lifescheduler-storage-{test}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn migration_creates_every_table_and_sets_the_version() {
    let db = Db::open_in_memory().unwrap();
    assert_eq!(table_names(&db), TABLES);
    assert_eq!(db.schema_version().unwrap(), 6);
}

#[test]
fn migrating_twice_changes_nothing() {
    let mut db = Db::open_in_memory().unwrap();
    db.connection()
        .execute(
            "INSERT INTO system_event (at, kind) VALUES (1, 'app_start')",
            [],
        )
        .unwrap();
    db.migrate().unwrap();
    assert_eq!(table_names(&db), TABLES);
    assert_eq!(db.schema_version().unwrap(), 6);
    let rows: i64 = db
        .connection()
        .query_row("SELECT COUNT(*) FROM system_event", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 1);
}

#[test]
fn version_1_database_is_upgraded_and_keeps_its_rows() {
    let dir = temp_dir("upgrade");
    let path = dir.join("data.db");
    {
        let raw = rusqlite::Connection::open(&path).unwrap();
        raw.execute_batch(include_str!("../src/sql/0001_init.sql"))
            .unwrap();
        raw.pragma_update(None, "user_version", 1).unwrap();
        raw.execute(INSERT_SPAN, []).unwrap();
    }
    let db = Db::open(&path).unwrap();
    assert_eq!(db.schema_version().unwrap(), 6);
    let rows: i64 = db
        .connection()
        .query_row("SELECT COUNT(*) FROM span", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 1);
    drop(db);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn version_5_database_gets_the_bedtime_reminders_and_keeps_its_rows() {
    let dir = temp_dir("nudges");
    let path = dir.join("data.db");
    {
        let raw = rusqlite::Connection::open(&path).unwrap();
        for sql in [
            include_str!("../src/sql/0001_init.sql"),
            include_str!("../src/sql/0002_span_start_unique.sql"),
            include_str!("../src/sql/0003_day_priority.sql"),
            include_str!("../src/sql/0004_workday.sql"),
            include_str!("../src/sql/0005_plan_anytime.sql"),
            INSERT_SPAN,
        ] {
            raw.execute_batch(sql).unwrap();
        }
        raw.pragma_update(None, "user_version", 5).unwrap();
    }
    let mut db = Db::open(&path).unwrap();
    assert_eq!(table_names(&db), TABLES);
    let date = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
    assert_eq!(db.spans_on(date).unwrap().len(), 1);
    db.record_bedtime_nudge(100).unwrap();
    assert_eq!(db.last_bedtime_nudge().unwrap(), Some(100));
    drop(db);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_focus_from_version_2_becomes_the_first_of_the_priority() {
    let dir = temp_dir("priority");
    let path = dir.join("data.db");
    {
        let raw = rusqlite::Connection::open(&path).unwrap();
        for sql in [
            include_str!("../src/sql/0001_init.sql"),
            include_str!("../src/sql/0002_span_start_unique.sql"),
            "INSERT INTO day (logical_date, day_type, focus_category, started_at, work_ended_at)
             VALUES ('2026-12-21', 'wfh', 'Say \"hi\"', 100, 200),
                    ('2026-12-22', 'evening', NULL, 300, NULL);",
        ] {
            raw.execute_batch(sql).unwrap();
        }
        raw.pragma_update(None, "user_version", 2).unwrap();
    }
    let db = Db::open(&path).unwrap();
    let day = |day| {
        let date = NaiveDate::from_ymd_opt(2026, 12, day).unwrap();
        db.day_on(date).unwrap().unwrap()
    };
    assert_eq!(
        day(21),
        StoredDay {
            day_type: DayType::Workday,
            priority: Some(vec!["Say \"hi\"".to_owned()]),
            started_at: 100,
            work_ended_at: Some(200),
        }
    );
    assert_eq!(day(22).priority, None);
    drop(db);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn days_at_home_and_evenings_from_version_3_become_workdays() {
    let dir = temp_dir("workday");
    let path = dir.join("data.db");
    {
        let raw = rusqlite::Connection::open(&path).unwrap();
        for sql in [
            include_str!("../src/sql/0001_init.sql"),
            include_str!("../src/sql/0002_span_start_unique.sql"),
            include_str!("../src/sql/0003_day_priority.sql"),
            r#"INSERT INTO day (logical_date, day_type, priority, started_at, work_ended_at)
               VALUES ('2026-12-21', 'wfh', '["LeetCode"]', 100, NULL),
                      ('2026-12-22', 'wfh', NULL, 200, 250),
                      ('2026-12-23', 'evening', '["Hindi"]', 300, NULL),
                      ('2026-12-25', 'day_off', NULL, 400, NULL),
                      ('2026-12-26', 'weekend', '["English"]', 500, NULL);"#,
        ] {
            raw.execute_batch(sql).unwrap();
        }
        raw.pragma_update(None, "user_version", 3).unwrap();
    }
    let db = Db::open(&path).unwrap();
    for (day, day_type, first, started_at, work_ended_at) in [
        (21, DayType::Workday, Some("LeetCode"), 100, None),
        (22, DayType::Workday, None, 200, Some(250)),
        // The work of an evening was over before it began.
        (23, DayType::Workday, Some("Hindi"), 300, Some(300)),
        (25, DayType::DayOff, None, 400, None),
        (26, DayType::Weekend, Some("English"), 500, None),
    ] {
        let date = NaiveDate::from_ymd_opt(2026, 12, day).unwrap();
        assert_eq!(
            db.day_on(date).unwrap(),
            Some(StoredDay {
                day_type,
                priority: first.map(|name| vec![name.to_owned()]),
                started_at,
                work_ended_at,
            })
        );
    }
    let old_type = db.connection().execute(
        "INSERT INTO day (logical_date, day_type, started_at) VALUES ('2026-12-28', 'wfh', 1)",
        [],
    );
    assert!(old_type.is_err(), "CHECK constraint on day.day_type");
    drop(db);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn two_spans_cannot_start_at_the_same_time() {
    let db = Db::open_in_memory().unwrap();
    db.connection().execute(INSERT_SPAN, []).unwrap();
    assert!(db.connection().execute(INSERT_SPAN, []).is_err());
}

#[test]
fn schema_constraints_are_enforced() {
    let db = Db::open_in_memory().unwrap();
    let bad_kind = db.connection().execute(
        "INSERT INTO system_event (at, kind) VALUES (1, 'nonsense')",
        [],
    );
    assert!(bad_kind.is_err(), "CHECK constraint on system_event.kind");

    let orphan_block = db.connection().execute(
        "INSERT INTO plan_block (logical_date, version, start_at, end_at, category, kind) \
         VALUES ('2026-12-17', 1, 0, 900, 'Projects', 'task')",
        [],
    );
    assert!(orphan_block.is_err(), "foreign keys are on");
}

#[test]
fn file_database_uses_wal_and_survives_reopening() {
    let dir = temp_dir("wal");
    let path = dir.join("data.db");
    {
        let db = Db::open(&path).unwrap();
        let mode: String = db
            .connection()
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .unwrap();
        assert_eq!(mode.to_lowercase(), "wal");
    }
    let db = Db::open(&path).unwrap();
    assert_eq!(db.schema_version().unwrap(), 6);
    drop(db);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn newer_schema_than_supported_is_refused() {
    let dir = temp_dir("too-new");
    let path = dir.join("data.db");
    drop(Db::open(&path).unwrap());
    {
        let raw = rusqlite::Connection::open(&path).unwrap();
        raw.pragma_update(None, "user_version", 99).unwrap();
    }
    assert!(Db::open(&path).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}
