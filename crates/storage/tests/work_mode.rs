#![allow(clippy::unwrap_used, reason = "test helpers fail loudly on purpose")]

use lifescheduler_storage::Db;

fn db() -> Db {
    Db::open_in_memory().unwrap()
}

/// `(start_at, end_at)` of every session, oldest first.
fn sessions(db: &Db) -> Vec<(i64, Option<i64>)> {
    let mut stmt = db
        .connection()
        .prepare("SELECT start_at, end_at FROM work_mode_session ORDER BY id")
        .unwrap();
    stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[test]
fn work_mode_is_off_until_it_is_started() {
    assert_eq!(db().work_mode_since().unwrap(), None);
}

#[test]
fn a_started_session_is_open_until_it_is_ended() {
    let mut db = db();
    db.start_work_mode(100).unwrap();
    assert_eq!(db.work_mode_since().unwrap(), Some(100));
    assert_eq!(sessions(&db), [(100, None)]);
    db.end_work_mode(160).unwrap();
    assert_eq!(db.work_mode_since().unwrap(), None);
    assert_eq!(sessions(&db), [(100, Some(160))]);
}

#[test]
fn every_session_is_kept() {
    let mut db = db();
    db.start_work_mode(100).unwrap();
    db.end_work_mode(160).unwrap();
    db.start_work_mode(200).unwrap();
    assert_eq!(db.work_mode_since().unwrap(), Some(200));
    db.end_work_mode(300).unwrap();
    assert_eq!(sessions(&db), [(100, Some(160)), (200, Some(300))]);
}

#[test]
fn a_session_never_ends_before_it_starts() {
    let mut db = db();
    db.start_work_mode(100).unwrap();
    db.end_work_mode(40).unwrap();
    assert_eq!(sessions(&db), [(100, Some(100))]);
}

#[test]
fn ending_without_an_open_session_changes_nothing() {
    let mut db = db();
    db.end_work_mode(50).unwrap();
    assert_eq!(sessions(&db), []);
    db.start_work_mode(100).unwrap();
    db.end_work_mode(160).unwrap();
    db.end_work_mode(200).unwrap();
    assert_eq!(sessions(&db), [(100, Some(160))]);
}

#[test]
fn starting_again_closes_the_session_that_was_left_open() {
    let mut db = db();
    db.start_work_mode(100).unwrap();
    db.start_work_mode(200).unwrap();
    assert_eq!(db.work_mode_since().unwrap(), Some(200));
    assert_eq!(sessions(&db), [(100, Some(200)), (200, None)]);
}

#[test]
fn an_open_session_is_still_there_after_opening_the_file_again() {
    let dir = std::env::temp_dir().join(format!("lifescheduler-work-mode-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("data.db");
    Db::open(&file).unwrap().start_work_mode(100).unwrap();
    let since = Db::open(&file).unwrap().work_mode_since().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(since, Some(100));
}
