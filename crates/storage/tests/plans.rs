#![allow(clippy::unwrap_used, reason = "test helpers fail loudly on purpose")]

use chrono::NaiveDate;
use lifescheduler_core::planner::{AnytimeBlock, BlockKind, PlanReason};
use lifescheduler_storage::{Db, StorageError, StoredBlock, StoredPlan};

fn db() -> Db {
    Db::open_in_memory().unwrap()
}

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, day).unwrap()
}

fn block(start_at: i64, end_at: i64, kind: BlockKind) -> StoredBlock {
    StoredBlock {
        start_at,
        end_at,
        kind,
        notified_at: None,
    }
}

fn task(start_at: i64, category: &str) -> StoredBlock {
    block(
        start_at,
        start_at + 900,
        BlockKind::Task(category.to_owned()),
    )
}

fn an_hour_of(category: &str) -> AnytimeBlock {
    AnytimeBlock {
        category: category.to_owned(),
        minutes: 60,
    }
}

/// Saves the next version of the plan for the 21st.
fn save(db: &mut Db, blocks: &[StoredBlock]) -> u32 {
    db.save_plan(date(21), 90, PlanReason::Manual, blocks, &[])
        .unwrap()
}

/// When each block of the newest plan for the 21st was announced.
fn notified(db: &Db) -> Vec<Option<i64>> {
    let plan = db.latest_plan(date(21)).unwrap().unwrap();
    plan.blocks.iter().map(|block| block.notified_at).collect()
}

fn count(db: &Db, table: &str) -> i64 {
    db.connection()
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

#[test]
fn a_day_without_a_plan_has_none() {
    let mut db = db();
    db.save_plan(
        date(21),
        100,
        PlanReason::DayStart,
        &[task(100, "Projects")],
        &[],
    )
    .unwrap();
    assert_eq!(db.latest_plan(date(22)).unwrap(), None);
}

#[test]
fn every_kind_of_block_is_read_back() {
    let mut db = db();
    let blocks = vec![
        StoredBlock {
            notified_at: Some(101),
            ..block(100, 200, BlockKind::Free)
        },
        block(200, 300, BlockKind::Work),
        block(300, 400, BlockKind::Fixed("dinner".to_owned())),
        block(400, 500, BlockKind::Allowance("Games".to_owned())),
        block(500, 600, BlockKind::Task("Job prep".to_owned())),
    ];
    let anytime = vec![an_hour_of("Projects"), an_hour_of("LeetCode")];
    let version = db
        .save_plan(date(21), 90, PlanReason::DayStart, &blocks, &anytime)
        .unwrap();
    assert_eq!(
        db.latest_plan(date(21)).unwrap(),
        Some(StoredPlan {
            version,
            created_at: 90,
            reason: PlanReason::DayStart,
            blocks,
            anytime,
        })
    );
}

#[test]
fn blocks_are_read_back_in_the_order_of_the_day() {
    let mut db = db();
    let (early, late) = (task(100, "Projects"), task(1000, "LeetCode"));
    let blocks = [late.clone(), early.clone()];
    db.save_plan(date(21), 90, PlanReason::DayStart, &blocks, &[])
        .unwrap();
    let plan = db.latest_plan(date(21)).unwrap().unwrap();
    assert_eq!(plan.blocks, [early, late]);
}

#[test]
fn a_new_plan_is_the_next_version_and_the_old_ones_are_kept() {
    let mut db = db();
    let reasons = [
        PlanReason::DayStart,
        PlanReason::WorkModeOff,
        PlanReason::WorkEnd,
        PlanReason::ConfigReload,
        PlanReason::Manual,
    ];
    for (reason, version) in reasons.into_iter().zip(1..) {
        let at = i64::from(version) * 1000;
        let blocks = [task(at, "Projects")];
        let saved = db.save_plan(date(21), at, reason, &blocks, &[]).unwrap();
        assert_eq!(saved, version);
        let plan = db.latest_plan(date(21)).unwrap().unwrap();
        assert_eq!(
            (plan.version, plan.reason, plan.blocks),
            (version, reason, blocks.to_vec())
        );
    }
    assert_eq!(count(&db, "plan"), 5);
    assert_eq!(count(&db, "plan_block"), 5);
    // Every day counts from the beginning.
    let other_day = db.save_plan(date(22), 9000, PlanReason::DayStart, &[], &[]);
    assert_eq!(other_day.unwrap(), 1);
}

#[test]
fn an_empty_plan_is_a_plan_too() {
    let mut db = db();
    db.save_plan(date(21), 100, PlanReason::DayStart, &[], &[])
        .unwrap();
    let plan = db.latest_plan(date(21)).unwrap().unwrap();
    assert!(plan.blocks.is_empty() && plan.anytime.is_empty());
}

#[test]
fn a_plan_that_cannot_be_saved_completely_is_not_saved_at_all() {
    let mut db = db();
    db.connection()
        .execute_batch(
            "CREATE TRIGGER no_leetcode BEFORE INSERT ON plan_block
             WHEN NEW.category = 'LeetCode' BEGIN SELECT RAISE(ABORT, 'no'); END;",
        )
        .unwrap();
    let blocks = [task(100, "Projects"), task(1000, "LeetCode")];
    assert!(
        db.save_plan(date(21), 90, PlanReason::DayStart, &blocks, &[])
            .is_err()
    );
    assert_eq!(count(&db, "plan"), 0);
    assert_eq!(count(&db, "plan_block"), 0);
}

#[test]
fn an_unreadable_reason_is_an_error_not_a_panic() {
    let db = db();
    db.connection()
        .execute_batch(
            "INSERT INTO plan (logical_date, version, created_at, reason)
             VALUES ('2026-12-21', 1, 100, 'boredom')",
        )
        .unwrap();
    assert!(matches!(
        db.latest_plan(date(21)),
        Err(StorageError::UnreadableValue {
            column: "reason",
            ..
        })
    ));
}

#[test]
fn only_the_marked_block_is_notified() {
    let mut db = db();
    let version = save(&mut db, &[task(100, "Projects"), task(1000, "LeetCode")]);
    assert_eq!(notified(&db), [None, None]);
    assert!(
        db.mark_block_notified(date(21), version, 1000, 1002)
            .unwrap()
    );
    assert_eq!(notified(&db), [None, Some(1002)]);
}

#[test]
fn a_block_is_marked_as_notified_only_once() {
    let mut db = db();
    let version = save(&mut db, &[task(100, "Projects")]);
    assert!(db.mark_block_notified(date(21), version, 100, 101).unwrap());
    assert!(!db.mark_block_notified(date(21), version, 100, 500).unwrap());
    assert_eq!(notified(&db), [Some(101)]);
}

#[test]
fn a_block_that_does_not_exist_cannot_be_marked() {
    let mut db = db();
    let version = save(&mut db, &[task(100, "Projects")]);
    for (date, version, start_at) in [
        (date(21), version, 101),
        (date(21), version + 1, 100),
        (date(22), version, 100),
    ] {
        assert!(
            !db.mark_block_notified(date, version, start_at, 200)
                .unwrap()
        );
    }
    assert_eq!(notified(&db), [None]);
}

#[test]
fn a_block_that_goes_on_in_a_new_plan_stays_notified() {
    let mut db = db();
    let projects = || BlockKind::Task("Projects".to_owned());
    let first = save(&mut db, &[block(100, 1000, projects())]);
    db.mark_block_notified(date(21), first, 100, 101).unwrap();
    // Shorter, then longer, with a new block after it.
    for end_at in [500, 2000] {
        save(
            &mut db,
            &[block(100, end_at, projects()), task(end_at, "LeetCode")],
        );
        assert_eq!(notified(&db), [Some(101), None]);
    }
}

#[test]
fn a_different_block_in_a_new_plan_is_not_notified_yet() {
    let mut db = db();
    let first = save(&mut db, &[task(100, "Projects")]);
    db.mark_block_notified(date(21), first, 100, 101).unwrap();
    for other in [
        task(100, "LeetCode"),
        block(100, 1000, BlockKind::Allowance("Projects".to_owned())),
        task(400, "Projects"),
    ] {
        save(&mut db, &[other]);
        assert_eq!(notified(&db), [None]);
    }
    // Coming back to the first one is no news.
    save(&mut db, &[task(100, "Projects")]);
    assert_eq!(notified(&db), [Some(101)]);
}

#[test]
fn marking_a_block_leaves_older_versions_as_they_were() {
    let mut db = db();
    save(&mut db, &[task(100, "Projects")]);
    let second = save(&mut db, &[task(100, "Projects")]);
    assert!(db.mark_block_notified(date(21), second, 100, 101).unwrap());
    let marked: Vec<u32> = db
        .connection()
        .prepare("SELECT version FROM plan_block WHERE notified_at IS NOT NULL")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(marked, [second]);
}
