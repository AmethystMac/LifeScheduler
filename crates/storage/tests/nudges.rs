#![allow(clippy::unwrap_used, reason = "test helpers fail loudly on purpose")]

use lifescheduler_storage::Db;

#[test]
fn without_a_bedtime_reminder_there_is_no_last_one() {
    let db = Db::open_in_memory().unwrap();
    assert_eq!(db.last_bedtime_nudge().unwrap(), None);
}

#[test]
fn the_last_bedtime_reminder_comes_back() {
    let mut db = Db::open_in_memory().unwrap();
    db.record_bedtime_nudge(100).unwrap();
    assert_eq!(db.last_bedtime_nudge().unwrap(), Some(100));
    db.record_bedtime_nudge(300).unwrap();
    assert_eq!(db.last_bedtime_nudge().unwrap(), Some(300));
}

#[test]
fn the_latest_time_counts_even_if_the_clock_was_set_back() {
    let mut db = Db::open_in_memory().unwrap();
    db.record_bedtime_nudge(300).unwrap();
    db.record_bedtime_nudge(200).unwrap();
    assert_eq!(db.last_bedtime_nudge().unwrap(), Some(300));
}

#[test]
fn two_reminders_in_the_same_second_are_no_error() {
    let mut db = Db::open_in_memory().unwrap();
    db.record_bedtime_nudge(100).unwrap();
    db.record_bedtime_nudge(100).unwrap();
    assert_eq!(db.last_bedtime_nudge().unwrap(), Some(100));
}
