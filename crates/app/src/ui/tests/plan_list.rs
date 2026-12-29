use chrono::FixedOffset;
use eframe::egui::Color32;
use lifescheduler_core::config::Config;
use lifescheduler_core::planner::PlanReason;

use super::*;

/// UTC+1.
fn tz() -> FixedOffset {
    FixedOffset::east_opt(3600).unwrap()
}

/// Local time on a day in December 2026.
fn at(day: u32, hour: u32, minute: u32) -> i64 {
    tz().with_ymd_and_hms(2026, 12, day, hour, minute, 0)
        .unwrap()
        .timestamp()
}

fn block(start_at: i64, end_at: i64, kind: BlockKind) -> StoredBlock {
    StoredBlock {
        start_at,
        end_at,
        kind,
        notified_at: None,
    }
}

fn task(name: &str) -> BlockKind {
    BlockKind::Task(name.to_owned())
}

fn plan(blocks: Vec<StoredBlock>) -> StoredPlan {
    StoredPlan {
        version: 1,
        created_at: 0,
        reason: PlanReason::DayStart,
        blocks,
        anytime: Vec::new(),
    }
}

/// A Monday evening that goes on until midnight.
fn evening() -> StoredPlan {
    plan(vec![
        block(at(21, 17, 50), at(21, 18, 10), BlockKind::Work),
        block(at(21, 18, 10), at(21, 18, 15), BlockKind::Free),
        block(at(21, 18, 15), at(21, 20, 0), task("Projects")),
        block(
            at(21, 20, 0),
            at(21, 21, 0),
            BlockKind::Fixed("dinner".to_owned()),
        ),
        block(
            at(21, 21, 0),
            at(21, 22, 0),
            BlockKind::Allowance("Games".to_owned()),
        ),
        block(at(21, 22, 0), at(22, 0, 0), task("LeetCode")),
    ])
}

fn colors() -> CategoryColors {
    CategoryColors::new(&Config::built_in().categories)
}

fn rows_at(now: i64) -> Vec<Row> {
    rows(&evening(), now, &tz(), &colors())
}

fn whens(now: i64) -> Vec<When> {
    rows_at(now).iter().map(|row| row.when).collect()
}

#[test]
fn every_block_has_its_local_times_a_name_and_a_kind() {
    let rows = rows_at(at(21, 18, 0));
    let seen: Vec<_> = rows
        .iter()
        .map(|row| (row.time.as_str(), row.name.as_str(), row.kind))
        .collect();
    assert_eq!(
        seen,
        [
            ("17:50–18:10", "Work", None),
            ("18:10–18:15", "Free", None),
            ("18:15–20:00", "Projects", Some("task")),
            ("20:00–21:00", "Dinner", Some("fixed")),
            ("21:00–22:00", "Games", Some("allowance")),
            ("22:00–00:00", "LeetCode", Some("task")),
        ]
    );
}

#[test]
fn only_the_block_that_is_going_on_is_now() {
    use When::{Later, Now, Past};
    assert_eq!(whens(at(21, 19, 0)), [Past, Past, Now, Later, Later, Later]);
}

#[test]
fn the_next_block_is_now_from_the_second_the_last_one_ends() {
    use When::{Later, Now, Past};
    let dinner = at(21, 20, 0);
    assert_eq!(whens(dinner - 1)[2..4], [Now, Later]);
    assert_eq!(whens(dinner)[2..4], [Past, Now]);
}

#[test]
fn a_block_until_midnight_goes_on_until_then() {
    assert_eq!(whens(at(21, 23, 45))[5], When::Now);
    assert_eq!(whens(at(22, 0, 0))[5], When::Past);
}

#[test]
fn nothing_is_now_before_the_first_block_and_after_the_last_one() {
    assert_eq!(whens(at(21, 17, 0)), [When::Later; 6]);
    assert_eq!(whens(at(22, 0, 30)), [When::Past; 6]);
}

#[test]
fn categories_have_the_colour_of_the_config_and_the_rest_is_grey() {
    let seen: Vec<_> = rows_at(at(21, 18, 0)).iter().map(|row| row.color).collect();
    assert_eq!(
        seen,
        [
            Color32::GRAY,
            Color32::GRAY,
            Color32::from_rgb(0x4E, 0x79, 0xA7),
            Color32::GRAY,
            Color32::from_rgb(0xE1, 0x57, 0x59),
            Color32::from_rgb(0xF2, 0x8E, 0x2B),
        ]
    );
}

#[test]
fn an_unknown_category_or_an_unreadable_colour_is_grey() {
    let mut config = Config::built_in();
    config.categories[0].color = "blueish".to_owned();
    let colors = CategoryColors::new(&config.categories);
    assert_eq!(colors.of("Projects"), Color32::GRAY);
    assert_eq!(colors.of("Gardening"), Color32::GRAY);
    assert_eq!(colors.of("Games"), Color32::from_rgb(0xE1, 0x57, 0x59));
}
