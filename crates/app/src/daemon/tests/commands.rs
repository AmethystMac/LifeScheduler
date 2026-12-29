use lifescheduler_core::day::DayType;

use super::*;

fn date() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, 21).unwrap()
}

fn start(day_type: DayType) -> Command {
    Command::StartDay {
        day_type,
        priority: Some(vec!["LeetCode".to_owned(), "Projects".to_owned()]),
        work_done: false,
    }
}

const END_WORKDAY: Command = Command::EndWorkday { priority: None };

fn day(day_type: DayType, work_ended_at: Option<i64>) -> StoredDay {
    StoredDay {
        day_type,
        priority: Some(vec!["LeetCode".to_owned(), "Projects".to_owned()]),
        started_at: 100,
        work_ended_at,
    }
}

fn error(command: &Command, stored: Option<StoredDay>) -> String {
    apply(command, 200, date(), stored).unwrap_err().to_string()
}

#[test]
fn starting_a_day_keeps_its_type_order_and_time() {
    for day_type in [DayType::Workday, DayType::Weekend, DayType::DayOff] {
        assert_eq!(
            apply(&start(day_type), 100, date(), None).unwrap(),
            day(day_type, None)
        );
    }
}

#[test]
fn a_started_day_cannot_be_started_again() {
    for stored in [
        day(DayType::Weekend, None),
        day(DayType::Workday, None),
        day(DayType::Workday, Some(150)),
    ] {
        assert_eq!(
            error(&start(DayType::Weekend), Some(stored)),
            "the day has already been started"
        );
    }
}

#[test]
fn ending_the_workday_adds_only_the_time_it_ended() {
    assert_eq!(
        apply(&END_WORKDAY, 200, date(), Some(day(DayType::Workday, None))).unwrap(),
        day(DayType::Workday, Some(200))
    );
}

#[test]
fn ending_the_workday_can_change_the_order_for_the_evening() {
    let order = vec!["Projects".to_owned(), "LeetCode".to_owned()];
    let command = Command::EndWorkday {
        priority: Some(order.clone()),
    };
    let ended = apply(&command, 200, date(), Some(day(DayType::Workday, None))).unwrap();
    assert_eq!(ended.priority, Some(order));
    assert_eq!(ended.work_ended_at, Some(200));
}

#[test]
fn a_workday_whose_work_is_done_begins_with_the_evening() {
    let start = |day_type| Command::StartDay {
        day_type,
        priority: None,
        work_done: true,
    };
    let started = apply(&start(DayType::Workday), 100, date(), None).unwrap();
    assert_eq!(started.work_ended_at, Some(100));
    assert_eq!(
        error(&start(DayType::Weekend), None),
        "this day is not a workday"
    );
}

#[test]
fn ending_a_workday_that_is_not_there_is_refused() {
    for (stored, expected) in [
        (None, "the day has not been started yet"),
        (
            Some(day(DayType::Weekend, None)),
            "this day is not a workday",
        ),
        (
            Some(day(DayType::Workday, Some(150))),
            "the workday has already been ended",
        ),
    ] {
        assert_eq!(error(&END_WORKDAY, stored), expected);
    }
}

#[test]
fn planning_again_leaves_a_started_day_as_it_is() {
    for stored in [day(DayType::Workday, Some(150)), day(DayType::DayOff, None)] {
        assert_eq!(
            apply(&Command::Replan, 200, date(), Some(stored.clone())).unwrap(),
            stored
        );
    }
    assert_eq!(
        error(&Command::Replan, None),
        "the day has not been started yet"
    );
}
