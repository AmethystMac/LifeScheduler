#![allow(clippy::unwrap_used, reason = "test helpers fail loudly on purpose")]

use lifescheduler_storage::{Db, StorageError, SystemEvent};

#[test]
fn every_kind_of_event_comes_back_with_its_time() {
    let events = [
        (100, SystemEvent::AppStart),
        (110, SystemEvent::Logon),
        (120, SystemEvent::Lock),
        (130, SystemEvent::Unlock),
        (140, SystemEvent::Suspend),
        (150, SystemEvent::Resume),
        (160, SystemEvent::ConfigReload),
        (170, SystemEvent::Logoff),
        (180, SystemEvent::AppStop),
    ];
    let mut db = Db::open_in_memory().unwrap();
    for (at, event) in events {
        db.record_event(at, event).unwrap();
    }
    assert_eq!(db.events_since(0).unwrap(), events);
}

#[test]
fn events_since_leaves_out_earlier_ones() {
    let mut db = Db::open_in_memory().unwrap();
    db.record_event(100, SystemEvent::Lock).unwrap();
    db.record_event(200, SystemEvent::Unlock).unwrap();
    assert_eq!(db.events_since(200).unwrap(), [(200, SystemEvent::Unlock)]);
}

#[test]
fn two_events_in_the_same_second_are_both_kept_in_order() {
    let mut db = Db::open_in_memory().unwrap();
    db.record_event(100, SystemEvent::Resume).unwrap();
    db.record_event(100, SystemEvent::Lock).unwrap();
    assert_eq!(
        db.events_since(0).unwrap(),
        [(100, SystemEvent::Resume), (100, SystemEvent::Lock)]
    );
}

#[test]
fn unreadable_event_is_an_error_not_a_panic() {
    let db = Db::open_in_memory().unwrap();
    db.connection()
        .execute_batch(
            "PRAGMA ignore_check_constraints = ON;
             INSERT INTO system_event (at, kind) VALUES (1, 'nonsense');",
        )
        .unwrap();
    assert!(matches!(
        db.events_since(0),
        Err(StorageError::UnreadableValue { column: "kind", .. })
    ));
}
