#![allow(clippy::unwrap_used, reason = "test helpers fail loudly on purpose")]

use chrono::{Days, NaiveDate};
use lifescheduler_core::activity::ActivityState;
use lifescheduler_core::spans::Span;
use lifescheduler_storage::{CleanedUp, Command, Db};

const DAY: i64 = 24 * 60 * 60;
/// Any moment will do: spans go by their date, only commands go by the time.
const NOW: i64 = 1_800_000_000;
const NOTHING: CleanedUp = CleanedUp {
    spans: 0,
    commands: 0,
};

/// `(date, category, exe, seconds)`, where the exe is empty if there was none.
type Total = (String, String, String, i64);

fn today() -> NaiveDate {
    NaiveDate::from_ymd_opt(2027, 1, 15).unwrap()
}

fn days_ago(days: u64) -> NaiveDate {
    today().checked_sub_days(Days::new(days)).unwrap()
}

/// `seconds` of activity, `days` days ago. Every span needs a `start_at` of its own.
fn span(days: u64, start_at: i64, seconds: i64, category: &str, exe: Option<&str>) -> Span {
    Span {
        logical_date: days_ago(days),
        start_at,
        end_at: start_at + seconds,
        state: ActivityState::Active,
        category: category.to_owned(),
        exe: exe.map(str::to_owned),
        title: exe.map(|exe| format!("{exe} at {start_at}")),
        rule: None,
    }
}

fn db_with(spans: &[Span]) -> Db {
    let mut db = Db::open_in_memory().unwrap();
    db.save_spans(spans).unwrap();
    db
}

fn clean_up(db: &mut Db) -> CleanedUp {
    db.clean_up(today(), NOW).unwrap()
}

fn totals(db: &Db, sql: &str) -> Vec<Total> {
    let mut stmt = db.connection().prepare(sql).unwrap();
    stmt.query_map([], |row| {
        Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
    })
    .unwrap()
    .collect::<Result<_, _>>()
    .unwrap()
}

/// What is stored as daily totals.
fn summary(db: &Db) -> Vec<Total> {
    totals(
        db,
        "SELECT logical_date, category, exe, seconds FROM daily_summary
         ORDER BY logical_date, category, exe",
    )
}

fn total(days: u64, category: &str, exe: &str, seconds: i64) -> Total {
    let date = days_ago(days).to_string();
    (date, category.to_owned(), exe.to_owned(), seconds)
}

fn span_count(db: &Db) -> i64 {
    db.connection()
        .query_row("SELECT COUNT(*) FROM span", [], |row| row.get(0))
        .unwrap()
}

/// The ids of the stored commands.
fn command_ids(db: &Db) -> Vec<i64> {
    let mut stmt = db
        .connection()
        .prepare("SELECT id FROM command ORDER BY id")
        .unwrap();
    stmt.query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[test]
fn old_spans_become_totals_per_day_category_and_app() {
    let idle = Span {
        state: ActivityState::IdleCounted,
        ..span(100, 200, 30, "Projects", Some("Code.exe"))
    };
    let away = Span {
        state: ActivityState::Away,
        ..span(100, 400, 1000, "Away", None)
    };
    let mut db = db_with(&[
        span(100, 0, 60, "Projects", Some("Code.exe")),
        idle,
        span(100, 300, 5, "Projects", Some("firefox.exe")),
        away,
        span(100, 1400, 7, "Uncategorized", None),
        span(100, 1500, 8, "Uncategorized", None),
        span(99, 2000, 9, "Projects", Some("Code.exe")),
    ]);
    // What the raw spans add up to, before they are gone.
    let raw = totals(
        &db,
        "SELECT logical_date, category, IFNULL(exe, ''), SUM(end_at - start_at) FROM span
         GROUP BY 1, 2, 3 ORDER BY 1, 2, 3",
    );

    assert_eq!(clean_up(&mut db).spans, 7);

    assert_eq!(summary(&db), raw);
    assert_eq!(
        summary(&db),
        [
            total(100, "Away", "", 1000),
            total(100, "Projects", "Code.exe", 90),
            total(100, "Projects", "firefox.exe", 5),
            total(100, "Uncategorized", "", 15),
            total(99, "Projects", "Code.exe", 9),
        ]
    );
    assert_eq!(span_count(&db), 0);
}

#[test]
fn today_and_the_90_days_before_it_keep_their_spans() {
    let kept = [
        span(90, 1000, 10, "Projects", Some("Code.exe")),
        span(0, 2000, 10, "Projects", Some("Code.exe")),
    ];
    let mut db = db_with(&kept);
    db.save_spans(&[span(91, 0, 10, "Projects", Some("Code.exe"))])
        .unwrap();

    assert_eq!(clean_up(&mut db).spans, 1);

    assert_eq!(summary(&db), [total(91, "Projects", "Code.exe", 10)]);
    assert_eq!(db.spans_on(days_ago(91)).unwrap(), []);
    assert_eq!(db.spans_on(days_ago(90)).unwrap(), kept[..1]);
    assert_eq!(db.spans_on(today()).unwrap(), kept[1..]);
}

#[test]
fn cleaning_up_twice_changes_nothing() {
    let mut db = db_with(&[
        span(120, 0, 10, "Projects", Some("Code.exe")),
        span(120, 100, 20, "Away", None),
        span(5, 200, 30, "Projects", Some("Code.exe")),
    ]);
    assert_eq!(clean_up(&mut db).spans, 2);
    let after_once = summary(&db);

    assert_eq!(clean_up(&mut db), NOTHING);

    assert_eq!(after_once.len(), 2);
    assert_eq!(summary(&db), after_once);
    assert_eq!(span_count(&db), 1);
}

#[test]
fn spans_that_come_late_are_added_to_the_total_of_their_day() {
    let mut db = db_with(&[span(100, 0, 10, "Device off", None)]);
    clean_up(&mut db);
    db.save_spans(&[
        span(100, 10, 5, "Device off", None),
        span(100, 15, 3, "Projects", Some("Code.exe")),
    ])
    .unwrap();

    clean_up(&mut db);

    assert_eq!(
        summary(&db),
        [
            total(100, "Device off", "", 15),
            total(100, "Projects", "Code.exe", 3),
        ]
    );
}

#[test]
fn nothing_is_deleted_if_the_totals_cannot_be_saved() {
    let spans = [span(100, 0, 10, "Projects", Some("Code.exe"))];
    let mut db = db_with(&spans);
    db.connection()
        .execute_batch(
            "CREATE TRIGGER no_totals BEFORE INSERT ON daily_summary
             BEGIN SELECT RAISE(ABORT, 'no'); END",
        )
        .unwrap();

    assert!(db.clean_up(today(), NOW).is_err());

    assert_eq!(db.spans_on(days_ago(100)).unwrap(), spans);
}

#[test]
fn the_totals_are_undone_if_a_later_step_fails() {
    let spans = [span(100, 0, 10, "Projects", Some("Code.exe"))];
    let mut db = db_with(&spans);
    let id = db.add_command(0, &Command::Replan).unwrap();
    db.fail_command(id, 0, "too late").unwrap();
    db.connection()
        .execute_batch(
            "CREATE TRIGGER no_deleting BEFORE DELETE ON command
             BEGIN SELECT RAISE(ABORT, 'no'); END",
        )
        .unwrap();

    assert!(db.clean_up(today(), NOW).is_err());

    // Otherwise the next try would count the same time again.
    assert_eq!(summary(&db), []);
    assert_eq!(db.spans_on(days_ago(100)).unwrap(), spans);
}

#[test]
fn commands_handled_more_than_7_days_ago_are_deleted() {
    let mut db = Db::open_in_memory().unwrap();
    let asked = NOW - 30 * DAY;
    // It counts when a command was handled, not when it was sent.
    for handled in [NOW - 30 * DAY, NOW - 7 * DAY - 1, NOW - 7 * DAY, NOW] {
        let id = db.add_command(asked, &Command::Replan).unwrap();
        db.fail_command(id, handled, "too late").unwrap();
    }
    let waiting = db.add_command(asked, &Command::Replan).unwrap();

    assert_eq!(clean_up(&mut db).commands, 2);

    assert_eq!(command_ids(&db), [3, 4, waiting]);
    assert_eq!(db.pending_commands().unwrap().len(), 1);
    assert_eq!(clean_up(&mut db), NOTHING);
}

#[test]
fn an_empty_database_has_nothing_to_clean_up() {
    let mut db = Db::open_in_memory().unwrap();
    assert_eq!(clean_up(&mut db), NOTHING);
    assert_eq!(summary(&db), []);
}
