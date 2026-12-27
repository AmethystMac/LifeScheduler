#![allow(clippy::unwrap_used, reason = "test helpers fail loudly on purpose")]

use chrono::NaiveDate;
use lifescheduler_core::day::DayType;
use lifescheduler_storage::{Db, StorageError, StoredDay};

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, day).unwrap()
}

/// Adds rows given as SQL values: `(logical_date, day_type, priority, started_at,
/// work_ended_at)`.
fn db_with(values: &str) -> Db {
    let db = Db::open_in_memory().unwrap();
    db.connection()
        .execute_batch(&format!(
            "PRAGMA ignore_check_constraints = ON;
             INSERT INTO day (logical_date, day_type, priority, started_at, work_ended_at)
             VALUES {values};"
        ))
        .unwrap();
    db
}

#[test]
fn a_day_that_was_not_started_is_none() {
    let db = db_with("('2026-12-25', 'day_off', NULL, 100, NULL)");
    assert_eq!(db.day_on(date(26)).unwrap(), None);
}

#[test]
fn every_day_type_is_read_back() {
    let db = db_with(
        "('2026-12-21', 'workday', NULL, 1, NULL),
         ('2026-12-26', 'weekend', NULL, 3, NULL),
         ('2026-12-25', 'day_off', NULL, 4, NULL)",
    );
    for (day, day_type, started_at) in [
        (21, DayType::Workday, 1),
        (26, DayType::Weekend, 3),
        (25, DayType::DayOff, 4),
    ] {
        assert_eq!(
            db.day_on(date(day)).unwrap(),
            Some(StoredDay {
                day_type,
                priority: None,
                started_at,
                work_ended_at: None,
            })
        );
    }
}

#[test]
fn the_priority_and_the_end_of_the_workday_are_read_back() {
    let db = db_with(r#"('2026-12-21', 'workday', '["LeetCode","Projects"]', 100, 200)"#);
    let day = db.day_on(date(21)).unwrap().unwrap();
    assert_eq!(
        day.priority,
        Some(vec!["LeetCode".to_owned(), "Projects".to_owned()])
    );
    assert_eq!(day.work_ended_at, Some(200));
}

#[test]
fn an_unreadable_day_type_is_an_error_not_a_panic() {
    let db = db_with("('2026-12-21', 'nonsense', NULL, 100, NULL)");
    assert!(matches!(
        db.day_on(date(21)),
        Err(StorageError::UnreadableValue {
            column: "day_type",
            ..
        })
    ));
}

#[test]
fn an_unreadable_priority_is_an_error_not_a_panic() {
    for priority in ["LeetCode", "7", "[7]"] {
        let db = db_with(&format!(
            "('2026-12-21', 'workday', '{priority}', 100, NULL)"
        ));
        assert!(
            matches!(
                db.day_on(date(21)),
                Err(StorageError::UnreadableValue {
                    column: "priority",
                    ..
                })
            ),
            "{priority}"
        );
    }
}

#[test]
fn only_workdays_without_an_end_are_open() {
    let db = db_with(
        "('2026-12-24', 'workday', NULL, 4, NULL),
         ('2026-12-21', 'workday', 'unreadable', 1, NULL),
         ('2026-12-22', 'workday', NULL, 2, 200),
         ('2026-12-26', 'weekend', NULL, 6, NULL),
         ('2026-12-25', 'day_off', NULL, 5, NULL)",
    );
    assert_eq!(db.open_workdays().unwrap(), [(date(21), 1), (date(24), 4)]);
}

#[test]
fn ending_a_workday_changes_only_its_end_and_only_once() {
    let mut db = db_with(
        r#"('2026-12-21', 'workday', '["LeetCode"]', 100, NULL),
           ('2026-12-22', 'workday', NULL, 300, NULL),
           ('2026-12-26', 'weekend', NULL, 500, NULL)"#,
    );
    let other = db.day_on(date(22)).unwrap();
    for (day, at) in [(21, 200), (21, 250), (26, 600), (27, 700)] {
        db.end_workday(date(day), at).unwrap();
    }
    assert_eq!(
        db.day_on(date(21)).unwrap(),
        Some(StoredDay {
            day_type: DayType::Workday,
            priority: Some(vec!["LeetCode".to_owned()]),
            started_at: 100,
            work_ended_at: Some(200),
        })
    );
    assert_eq!(db.day_on(date(22)).unwrap(), other);
    assert_eq!(db.day_on(date(26)).unwrap().unwrap().work_ended_at, None);
    assert_eq!(db.day_on(date(27)).unwrap(), None);
}
