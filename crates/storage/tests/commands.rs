#![allow(clippy::unwrap_used, reason = "test helpers fail loudly on purpose")]

use std::path::PathBuf;

use chrono::NaiveDate;
use lifescheduler_core::day::DayType;
use lifescheduler_storage::{
    Command, CommandError, CommandOutcome, Db, PendingCommand, SCHEMA_VERSION, StorageError,
    StoredDay, send_command,
};

/// A folder of its own for one test, removed again afterwards.
struct TestDir(PathBuf);

impl TestDir {
    fn new(test: &str) -> Self {
        let name = format!("lifescheduler-commands-{test}-{}", std::process::id());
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

fn db() -> Db {
    Db::open_in_memory().unwrap()
}

fn date() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, 26).unwrap()
}

fn weekend(started_at: i64) -> StoredDay {
    StoredDay {
        day_type: DayType::Weekend,
        priority: None,
        started_at,
        work_ended_at: None,
    }
}

fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(|&name| name.to_owned()).collect()
}

fn start(day_type: DayType, priority: Option<&[&str]>) -> Command {
    Command::StartDay {
        day_type,
        priority: priority.map(names),
        work_done: false,
    }
}

const END_WORKDAY: Command = Command::EndWorkday { priority: None };

/// Adds a command the way a broken or newer program might, with this kind and payload.
fn add_raw(db: &Db, kind: &str, payload: &str) {
    db.connection()
        .execute(
            "INSERT INTO command (created_at, kind, payload) VALUES (1, ?1, ?2)",
            [kind, payload],
        )
        .unwrap();
}

fn pending(db: &Db) -> Vec<PendingCommand> {
    db.pending_commands().unwrap()
}

/// `(processed_at, error)` of every command, oldest first.
fn outcomes(db: &Db) -> Vec<(Option<i64>, Option<String>)> {
    let mut stmt = db
        .connection()
        .prepare("SELECT processed_at, error FROM command ORDER BY id")
        .unwrap();
    stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[test]
fn a_new_database_has_no_pending_commands() {
    assert_eq!(pending(&db()), []);
}

#[test]
fn commands_are_read_back_as_they_were_sent_oldest_first() {
    let commands = [
        start(DayType::Workday, None),
        Command::StartDay {
            day_type: DayType::Workday,
            priority: Some(names(&["LeetCode", "Projects"])),
            work_done: true,
        },
        start(DayType::Weekend, Some(&["Say \"hi\", 日本語"])),
        start(DayType::DayOff, None),
        END_WORKDAY,
        Command::EndWorkday {
            priority: Some(names(&["Projects", "LeetCode"])),
        },
        Command::Replan,
    ];
    let mut db = db();
    // The clock may be set back in between; the order stays the order they were sent in.
    let times = [100, 110, 120, 60, 70, 75, 80];
    for (at, command) in times.into_iter().zip(&commands) {
        db.add_command(at, command).unwrap();
    }
    let pending = pending(&db);
    let read: Vec<_> = pending.iter().map(|p| p.command.clone().unwrap()).collect();
    assert_eq!(read, commands);
    let read_times: Vec<_> = pending.iter().map(|p| p.created_at).collect();
    assert_eq!(read_times, times);
}

#[test]
fn the_kind_and_payload_are_stored_as_text_and_json() {
    let mut db = db();
    db.add_command(1, &start(DayType::DayOff, Some(&["Hindi", "English"])))
        .unwrap();
    let evening = Command::EndWorkday {
        priority: Some(names(&["Hindi"])),
    };
    db.add_command(2, &evening).unwrap();
    db.add_command(3, &Command::Replan).unwrap();
    let row = |id: i64| -> (String, String) {
        db.connection()
            .query_row(
                "SELECT kind, payload FROM command WHERE id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap()
    };
    let (kind, payload) = row(1);
    assert_eq!(kind, "start_day");
    assert!(payload.contains(r#""day_type":"day_off""#), "{payload}");
    assert!(
        payload.contains(r#""priority":["Hindi","English"]"#),
        "{payload}"
    );
    assert!(payload.contains(r#""work_done":false"#), "{payload}");
    let end = r#"{"priority":["Hindi"]}"#;
    assert_eq!(row(2), ("end_workday".to_owned(), end.to_owned()));
    assert_eq!(row(3), ("replan".to_owned(), "{}".to_owned()));
}

#[test]
fn a_completed_command_saves_the_day_and_is_not_pending_any_more() {
    let mut db = db();
    db.add_command(100, &start(DayType::Weekend, None)).unwrap();
    db.add_command(101, &Command::Replan).unwrap();
    let id = pending(&db)[0].id;
    db.complete_command(id, 105, date(), &weekend(100)).unwrap();
    assert_eq!(db.day_on(date()).unwrap(), Some(weekend(100)));
    assert_eq!(outcomes(&db), [(Some(105), None), (None, None)]);
    let left = pending(&db);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].command, Ok(Command::Replan));
}

#[test]
fn completing_a_command_can_change_a_stored_day() {
    let mut db = db();
    for _ in 0..2 {
        db.add_command(100, &END_WORKDAY).unwrap();
    }
    let ids: Vec<_> = pending(&db).iter().map(|p| p.id).collect();
    let started = StoredDay {
        day_type: DayType::Workday,
        priority: Some(names(&["LeetCode", "Projects"])),
        started_at: 100,
        work_ended_at: None,
    };
    let ended = StoredDay {
        work_ended_at: Some(200),
        ..started.clone()
    };
    for (id, day) in ids.into_iter().zip([&started, &ended]) {
        db.complete_command(id, 201, date(), day).unwrap();
        assert_eq!(db.day_on(date()).unwrap().as_ref(), Some(day));
    }
}

#[test]
fn a_failed_command_keeps_its_error_and_is_not_pending_any_more() {
    let mut db = db();
    db.add_command(100, &Command::Replan).unwrap();
    let id = pending(&db)[0].id;
    db.fail_command(id, 105, "no planner").unwrap();
    assert_eq!(outcomes(&db), [(Some(105), Some("no planner".to_owned()))]);
    assert_eq!(pending(&db), []);
}

#[test]
fn a_command_cannot_be_finished_twice() {
    let mut db = db();
    db.add_command(100, &start(DayType::Weekend, None)).unwrap();
    let id = pending(&db)[0].id;
    db.complete_command(id, 105, date(), &weekend(100)).unwrap();
    assert!(matches!(
        db.complete_command(id, 106, date(), &weekend(999)),
        Err(StorageError::CommandNotPending(found)) if found == id
    ));
    assert!(matches!(
        db.fail_command(id, 106, "late"),
        Err(StorageError::CommandNotPending(found)) if found == id
    ));
    assert_eq!(db.day_on(date()).unwrap(), Some(weekend(100)));
    assert_eq!(outcomes(&db), [(Some(105), None)]);
}

#[test]
fn the_day_is_not_saved_when_the_command_cannot_be_marked_as_done() {
    let mut db = db();
    db.add_command(100, &start(DayType::Weekend, None)).unwrap();
    db.connection()
        .execute_batch(
            "CREATE TRIGGER no_marking BEFORE UPDATE ON command
             BEGIN SELECT RAISE(ABORT, 'the disk is full'); END;",
        )
        .unwrap();
    let id = pending(&db)[0].id;
    let result = db.complete_command(id, 105, date(), &weekend(100));
    assert!(matches!(result, Err(StorageError::Sqlite(_))));
    assert_eq!(db.day_on(date()).unwrap(), None);
    assert_eq!(pending(&db).len(), 1);
}

#[test]
fn an_unreadable_command_does_not_hide_the_others() {
    let mut db = db();
    add_raw(&db, "make_tea", "{}");
    for payload in [
        "not json",
        "[]",
        "{}",
        r#"{"day_type":"nonsense"}"#,
        r#"{"day_type":7}"#,
        r#"{"day_type":"workday","priority":7}"#,
        r#"{"day_type":"workday","priority":["Projects",7]}"#,
        r#"{"day_type":"workday","work_done":7}"#,
    ] {
        add_raw(&db, "start_day", payload);
    }
    db.add_command(100, &END_WORKDAY).unwrap();

    let pending = pending(&db);
    assert_eq!(pending.len(), 10);
    assert_eq!(
        pending[0].command,
        Err(CommandError::UnknownKind("make_tea".to_owned()))
    );
    for broken in &pending[1..9] {
        assert!(
            matches!(
                broken.command,
                Err(CommandError::BadPayload {
                    kind: "start_day",
                    ..
                })
            ),
            "{broken:?}"
        );
    }
    assert_eq!(pending[9].command, Ok(END_WORKDAY));
}

#[test]
fn an_end_of_the_workday_with_an_unreadable_order_is_an_error() {
    let db = db();
    for payload in ["not json", r#"{"priority":"Projects"}"#] {
        add_raw(&db, "end_workday", payload);
    }
    for broken in pending(&db) {
        assert!(
            matches!(
                broken.command,
                Err(CommandError::BadPayload {
                    kind: "end_workday",
                    ..
                })
            ),
            "{broken:?}"
        );
    }
}

#[test]
fn details_that_say_nothing_new_may_be_left_out() {
    let db = db();
    add_raw(&db, "end_workday", "{}");
    assert_eq!(pending(&db)[0].command, Ok(END_WORKDAY));
    add_raw(&db, "start_day", r#"{"day_type":"workday"}"#);
    assert_eq!(pending(&db)[1].command, Ok(start(DayType::Workday, None)));
}

#[test]
fn a_window_can_send_while_the_daemon_has_the_database_open() {
    let dir = TestDir::new("both-open");
    let daemon = Db::open(&dir.db_file()).unwrap();
    send_command(&dir.db_file(), 100, &END_WORKDAY).unwrap();
    let pending = pending(&daemon);
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].created_at, 100);
    assert_eq!(pending[0].command, Ok(END_WORKDAY));
}

#[test]
fn sending_to_a_missing_database_is_an_error_and_does_not_create_it() {
    let dir = TestDir::new("missing");
    assert!(matches!(
        send_command(&dir.db_file(), 100, &Command::Replan),
        Err(StorageError::Sqlite(_))
    ));
    assert!(!dir.db_file().exists());
}

#[test]
fn sending_to_an_older_database_is_refused_and_leaves_it_as_it_was() {
    let dir = TestDir::new("older");
    let raw = rusqlite::Connection::open(dir.db_file()).unwrap();
    raw.execute_batch(include_str!("../src/sql/0001_init.sql"))
        .unwrap();
    raw.pragma_update(None, "user_version", 1).unwrap();
    assert!(matches!(
        send_command(&dir.db_file(), 100, &Command::Replan),
        Err(StorageError::SchemaTooOld {
            found: 1,
            needed: SCHEMA_VERSION
        })
    ));
    let commands: i64 = raw
        .query_row("SELECT count(*) FROM command", [], |row| row.get(0))
        .unwrap();
    let version: u32 = raw
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!((commands, version), (0, 1));
}

#[test]
fn a_window_can_follow_what_becomes_of_its_command() {
    let dir = TestDir::new("outcome");
    let mut daemon = Db::open(&dir.db_file()).unwrap();
    let send = |command: &Command| send_command(&dir.db_file(), 100, command).unwrap();
    let started = send(&start(DayType::Weekend, None));
    let refused = send(&Command::Replan);
    let waiting = send(&END_WORKDAY);

    let window = Db::open_read_only(&dir.db_file()).unwrap();
    let outcome = |id| window.command_outcome(id).unwrap();
    assert_eq!(outcome(started), CommandOutcome::Pending);

    daemon
        .complete_command(started, 101, date(), &weekend(100))
        .unwrap();
    daemon.fail_command(refused, 101, "no planner").unwrap();
    assert_eq!(outcome(started), CommandOutcome::Done);
    assert_eq!(
        outcome(refused),
        CommandOutcome::Failed("no planner".to_owned())
    );
    assert_eq!(outcome(waiting), CommandOutcome::Pending);
}

#[test]
fn the_outcome_of_a_command_that_does_not_exist_is_an_error() {
    assert!(db().command_outcome(7).is_err());
}
