#![allow(clippy::unwrap_used, reason = "test helpers fail loudly on purpose")]

use chrono::NaiveDate;
use lifescheduler_core::activity::ActivityState;
use lifescheduler_core::spans::Span;
use lifescheduler_storage::{Db, StorageError};

const FIREFOX: Option<&str> = Some("firefox.exe");
const CODE: Option<&str> = Some("Code.exe");

fn day(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, day).unwrap()
}

/// An active span on 17 December.
fn active(
    start_at: i64,
    end_at: i64,
    category: &str,
    exe: Option<&str>,
    title: Option<&str>,
) -> Span {
    Span {
        logical_date: day(17),
        start_at,
        end_at,
        state: ActivityState::Active,
        category: category.to_string(),
        exe: exe.map(str::to_string),
        title: title.map(str::to_string),
        rule: None,
    }
}

fn away(start_at: i64, end_at: i64) -> Span {
    Span {
        state: ActivityState::Away,
        ..active(start_at, end_at, "Away", None, None)
    }
}

fn db_with(spans: &[Span]) -> Db {
    let mut db = Db::open_in_memory().unwrap();
    db.save_spans(spans).unwrap();
    db
}

fn category_totals(db: &Db, date: NaiveDate) -> Vec<(String, i64)> {
    db.category_totals(date)
        .unwrap()
        .into_iter()
        .map(|t| (t.category, t.seconds))
        .collect()
}

#[test]
fn saved_spans_come_back_unchanged_for_every_state() {
    let states = [
        ActivityState::Active,
        ActivityState::IdleCounted,
        ActivityState::Away,
        ActivityState::WorkMode,
        ActivityState::DeviceOff,
    ];
    let mut spans = Vec::new();
    for (start, state) in (0i64..).step_by(100).zip(states) {
        spans.push(Span {
            state,
            ..active(start, start + 50, "Bare", None, None)
        });
        spans.push(Span {
            state,
            rule: Some("rule 3".to_string()),
            ..active(
                start + 50,
                start + 100,
                "Projects",
                CODE,
                Some("L'été — \"main.rs\" 日本"),
            )
        });
    }
    assert_eq!(db_with(&spans).spans_on(day(17)).unwrap(), spans);
}

#[test]
fn saving_the_same_start_again_replaces_every_other_column() {
    let mut db = db_with(&[Span {
        rule: Some("rule 1".to_string()),
        ..active(100, 160, "Projects", CODE, Some("main.rs"))
    }]);

    let longer = Span {
        logical_date: day(18),
        start_at: 100,
        end_at: 220,
        state: ActivityState::IdleCounted,
        category: "Entertainment".to_string(),
        exe: Some("firefox.exe".to_string()),
        title: Some("A film".to_string()),
        rule: Some("rule 2".to_string()),
    };
    db.save_spans(std::slice::from_ref(&longer)).unwrap();
    assert!(db.spans_on(day(17)).unwrap().is_empty());
    assert_eq!(db.spans_on(day(18)).unwrap(), [longer]);

    let cleared = away(100, 300);
    db.save_spans(std::slice::from_ref(&cleared)).unwrap();
    assert!(db.spans_on(day(18)).unwrap().is_empty());
    assert_eq!(db.spans_on(day(17)).unwrap(), [cleared]);
}

#[test]
fn late_idle_time_shortens_the_open_span_and_adds_away_after_it() {
    let mut db = db_with(&[active(100, 700, "Projects", CODE, None)]);
    let changed = [active(100, 400, "Projects", CODE, None), away(400, 702)];
    db.save_spans(&changed).unwrap();
    assert_eq!(db.spans_on(day(17)).unwrap(), changed);
}

#[test]
fn if_one_span_fails_none_are_saved() {
    let before = [active(100, 200, "Projects", CODE, None)];
    let mut db = db_with(&before);
    db.connection()
        .execute_batch(
            "CREATE TRIGGER refuse BEFORE INSERT ON span WHEN NEW.category = 'Refused' \
             BEGIN SELECT RAISE(ABORT, 'refused'); END",
        )
        .unwrap();

    let result = db.save_spans(&[
        active(100, 250, "Projects", CODE, None),
        active(250, 300, "Refused", None, None),
    ]);
    assert!(result.is_err());
    assert_eq!(db.spans_on(day(17)).unwrap(), before);
}

#[test]
fn spans_on_returns_only_that_date_in_time_order() {
    let first = active(100, 200, "Projects", CODE, None);
    let second = away(200, 300);
    let next_day = Span {
        logical_date: day(18),
        ..away(300, 400)
    };
    let db = db_with(&[second.clone(), next_day.clone(), first.clone()]);
    assert_eq!(db.spans_on(day(17)).unwrap(), [first, second]);
    assert_eq!(db.spans_on(day(18)).unwrap(), [next_day]);
}

#[test]
fn a_date_without_spans_gives_empty_results() {
    let db = db_with(&[active(100, 200, "Uncategorized", FIREFOX, Some("x"))]);
    assert!(db.spans_on(day(1)).unwrap().is_empty());
    assert!(db.category_totals(day(1)).unwrap().is_empty());
    assert!(db.app_totals(day(1)).unwrap().is_empty());
    assert!(db.uncategorized_titles(day(1)).unwrap().is_empty());
}

#[test]
fn category_totals_add_up_one_date_longest_first() {
    let db = db_with(&[
        active(0, 100, "Projects", CODE, Some("a")),
        active(100, 400, "LeetCode", FIREFOX, None),
        active(400, 650, "Projects", FIREFOX, Some("b")),
        away(650, 700),
        Span {
            logical_date: day(18),
            ..active(700, 9_000, "Projects", CODE, None)
        },
    ]);
    let expected = [("Projects", 350), ("LeetCode", 300), ("Away", 50)];
    assert_eq!(
        category_totals(&db, day(17)),
        expected.map(|(category, seconds)| (category.to_string(), seconds))
    );
}

#[test]
fn equal_totals_are_ordered_by_name() {
    let db = db_with(&[
        active(0, 100, "Projects", CODE, None),
        active(100, 200, "Hindi", FIREFOX, None),
    ]);
    let expected = [("Hindi", 100), ("Projects", 100)];
    assert_eq!(
        category_totals(&db, day(17)),
        expected.map(|(category, seconds)| (category.to_string(), seconds))
    );
}

#[test]
fn app_totals_split_a_category_by_app_and_keep_time_without_one() {
    let db = db_with(&[
        active(0, 100, "Projects", CODE, Some("a")),
        active(100, 250, "Projects", FIREFOX, None),
        active(250, 350, "Projects", CODE, Some("b")),
        active(350, 380, "Projects", None, Some("no exe")),
        active(380, 450, "LeetCode", FIREFOX, None),
        away(450, 500),
        Span {
            logical_date: day(18),
            ..active(500, 9_000, "Projects", CODE, None)
        },
    ]);
    let totals: Vec<_> = db
        .app_totals(day(17))
        .unwrap()
        .into_iter()
        .map(|t| (t.category, t.exe, t.seconds))
        .collect();
    let expected = [
        ("Projects", CODE, 200),
        ("Projects", FIREFOX, 150),
        ("LeetCode", FIREFOX, 70),
        ("Away", None, 50),
        ("Projects", None, 30),
    ];
    assert_eq!(
        totals,
        expected.map(|(category, exe, seconds)| (
            category.to_string(),
            exe.map(str::to_string),
            seconds
        ))
    );
}

#[test]
fn uncategorized_titles_add_up_repeats_and_leave_out_other_categories() {
    let db = db_with(&[
        active(0, 40, "Uncategorized", FIREFOX, Some("News")),
        active(40, 140, "Projects", CODE, Some("main.rs")),
        active(140, 200, "Uncategorized", CODE, Some("News")),
        active(200, 250, "Uncategorized", FIREFOX, Some("News")),
        active(250, 260, "Uncategorized", None, None),
        Span {
            logical_date: day(18),
            ..active(260, 9_000, "Uncategorized", FIREFOX, Some("News"))
        },
    ]);
    let totals: Vec<_> = db
        .uncategorized_titles(day(17))
        .unwrap()
        .into_iter()
        .map(|t| (t.exe, t.title, t.seconds))
        .collect();
    let expected = [
        (FIREFOX, Some("News"), 90),
        (CODE, Some("News"), 60),
        (None, None, 10),
    ];
    assert_eq!(
        totals,
        expected.map(|(exe, title, seconds)| (
            exe.map(str::to_string),
            title.map(str::to_string),
            seconds
        ))
    );
}

/// A day with every built-in category, and time with and without an app and a title.
fn mixed_day() -> Db {
    let work = |start_at, end_at, state, exe| Span {
        state,
        ..active(start_at, end_at, "Work", exe, None)
    };
    db_with(&[
        active(0, 100, "Projects", CODE, Some("a")),
        active(100, 170, "Projects", FIREFOX, Some("b")),
        work(170, 400, ActivityState::WorkMode, None),
        work(400, 411, ActivityState::IdleCounted, CODE),
        away(411, 500),
        Span {
            state: ActivityState::DeviceOff,
            ..active(500, 900, "Device off", None, None)
        },
        active(900, 923, "Uncategorized", FIREFOX, Some("News")),
        active(923, 930, "Uncategorized", CODE, None),
        active(930, 931, "Uncategorized", None, None),
        away(931, 960),
        active(960, 999, "Uncategorized", FIREFOX, Some("Weather")),
    ])
}

#[test]
fn the_apps_of_every_category_add_up_to_its_time() {
    let db = mixed_day();
    let apps = db.app_totals(day(17)).unwrap();
    let added_up: Vec<_> = category_totals(&db, day(17))
        .into_iter()
        .map(|(category, seconds)| {
            let own = apps.iter().filter(|app| app.category == category);
            let own_seconds: i64 = own.map(|app| app.seconds).sum();
            (category, seconds, own_seconds)
        })
        .collect();
    let expected = [
        ("Device off", 400),
        ("Work", 241),
        ("Projects", 170),
        ("Away", 118),
        ("Uncategorized", 70),
    ];
    assert_eq!(
        added_up,
        expected.map(|(category, seconds)| (category.to_string(), seconds, seconds))
    );
}

#[test]
fn the_uncategorized_titles_add_up_to_the_time_without_a_category() {
    let titles = mixed_day().uncategorized_titles(day(17)).unwrap();
    assert_eq!(titles.iter().map(|title| title.seconds).sum::<i64>(), 70);
}

#[test]
fn unreadable_state_is_an_error_not_a_panic() {
    let db = db_with(&[away(100, 200)]);
    db.connection()
        .execute_batch("PRAGMA ignore_check_constraints = ON; UPDATE span SET state = 'nonsense';")
        .unwrap();
    assert!(matches!(
        db.spans_on(day(17)),
        Err(StorageError::UnreadableValue {
            column: "state",
            ..
        })
    ));
}

#[test]
fn last_span_end_is_none_until_something_is_stored() {
    assert_eq!(db_with(&[]).last_span_end().unwrap(), None);
}

#[test]
fn last_span_end_is_the_latest_end_on_any_date() {
    let next_day = Span {
        logical_date: day(18),
        ..away(200, 350)
    };
    let db = db_with(&[next_day, away(100, 200)]);
    assert_eq!(db.last_span_end().unwrap(), Some(350));
}
