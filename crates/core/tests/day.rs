use std::time::Duration;

use chrono::{FixedOffset, NaiveDate, NaiveDateTime, TimeZone};
use lifescheduler_core::activity::{AWAY, ActivityState, Sample, WORK, evaluate};
use lifescheduler_core::config::{Config, DEFAULT_CONFIG_TOML};
use lifescheduler_core::day::{DayError, DayState, DayType, Phase, suggest_day_type};
use lifescheduler_core::time::{ClockTime, local_clock_time, logical_date};

/// When the test days are started and their workdays ended; only the values matter.
const STARTED: i64 = 1_800_000_000;
const ENDED: i64 = STARTED + 8 * 3600;

const ALL_TYPES: [DayType; 4] = [
    DayType::Wfh,
    DayType::Evening,
    DayType::Weekend,
    DayType::DayOff,
];

fn time(text: &str) -> ClockTime {
    ClockTime::parse(text).expect("a valid HH:MM in the test")
}

/// December 2026: the 21st is a Monday.
fn december(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, day).expect("a valid day")
}

/// UTC+1.
fn tz() -> FixedOffset {
    FixedOffset::east_opt(3600).expect("a valid offset")
}

/// The moment the local clock shows `text`, written as `2026-12-21 10:00`.
fn at(text: &str) -> i64 {
    let local = NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").expect("a valid local time");
    tz().from_local_datetime(&local)
        .single()
        .expect("a fixed offset has every local time once")
        .timestamp()
}

fn date_at(moment: i64) -> NaiveDate {
    logical_date(moment, &tz(), time("04:00")).expect("a moment in range")
}

/// What is suggested when the day is started at `moment`.
fn suggested_at(moment: i64) -> DayType {
    let local_time = local_clock_time(moment, &tz()).expect("a moment in range");
    suggest_day_type(date_at(moment), local_time, time("04:00"))
}

fn started(day_type: DayType) -> DayState {
    let mut day = DayState::new(december(21));
    day.start(day_type, STARTED)
        .expect("a new day can be started");
    day
}

fn work_ended() -> DayState {
    let mut day = started(DayType::Wfh);
    day.end_workday(ENDED)
        .expect("a started WFH day can be ended");
    day
}

// --- Which day it is ----------------------------------------------------------------------

#[test]
fn early_tuesday_still_belongs_to_monday() {
    assert_eq!(date_at(at("2026-12-22 03:30")), december(21));
    assert_eq!(date_at(at("2026-12-22 04:00")), december(22));
}

// --- Suggested day type -------------------------------------------------------------------

#[test]
fn saturday_and_sunday_suggest_weekend() {
    for moment in [
        "2026-12-26 04:00",
        "2026-12-26 10:00",
        "2026-12-26 18:30",
        "2026-12-27 10:00",
        "2026-12-27 23:00",
    ] {
        assert_eq!(suggested_at(at(moment)), DayType::Weekend, "{moment}");
    }
}

#[test]
fn a_weekday_before_18_00_suggests_wfh() {
    for moment in ["2026-12-21 04:00", "2026-12-21 10:00", "2026-12-25 17:59"] {
        assert_eq!(suggested_at(at(moment)), DayType::Wfh, "{moment}");
    }
}

#[test]
fn a_weekday_from_18_00_suggests_evening() {
    for moment in ["2026-12-21 18:00", "2026-12-21 18:30", "2026-12-25 23:59"] {
        assert_eq!(suggested_at(at(moment)), DayType::Evening, "{moment}");
    }
}

#[test]
fn the_hours_after_midnight_suggest_for_the_day_before() {
    // Tuesday night is still Monday, Saturday night still Friday, Monday night still Sunday.
    assert_eq!(suggested_at(at("2026-12-22 03:30")), DayType::Evening);
    assert_eq!(suggested_at(at("2026-12-26 02:00")), DayType::Evening);
    assert_eq!(suggested_at(at("2026-12-28 02:00")), DayType::Weekend);
}

#[test]
fn day_off_is_never_suggested() {
    let monday = at("2026-12-21 04:00");
    for half_hour in 0..7 * 48 {
        let moment = monday + half_hour * 30 * 60;
        assert_ne!(suggested_at(moment), DayType::DayOff, "at {moment}");
    }
}

// --- Starting the day ---------------------------------------------------------------------

#[test]
fn a_new_day_needs_a_start() {
    let day = DayState::new(december(21));
    assert!(day.needs_start());
    assert_eq!(day.phase(), Phase::NotStarted);
    assert_eq!(day.date(), december(21));
}

#[test]
fn every_day_type_can_be_started_including_day_off() {
    for day_type in ALL_TYPES {
        let day = started(day_type);
        assert!(!day.needs_start(), "{day_type:?}");
        assert_eq!(
            day.phase(),
            Phase::Started {
                day_type,
                at: STARTED
            }
        );
    }
}

#[test]
fn a_resume_after_the_start_does_not_ask_again() {
    for mut day in [started(DayType::Evening), work_ended()] {
        let before = day.clone();
        // Half past midnight is still the same logical day.
        for resume in ["2026-12-21 21:00", "2026-12-22 00:30"] {
            day.move_to(date_at(at(resume)));
            assert!(!day.needs_start(), "{resume}");
            assert_eq!(day, before, "{resume}");
        }
    }
}

#[test]
fn the_next_day_needs_a_start_again() {
    for mut day in [started(DayType::Evening), work_ended()] {
        day.move_to(date_at(at("2026-12-22 04:00")));
        assert!(day.needs_start());
        assert_eq!(day.phase(), Phase::NotStarted);
        assert_eq!(day.date(), december(22));
    }
}

#[test]
fn a_second_start_is_refused_and_keeps_the_first() {
    for mut day in [started(DayType::Wfh), work_ended()] {
        let before = day.clone();
        assert_eq!(
            day.start(DayType::DayOff, STARTED + 60),
            Err(DayError::AlreadyStarted)
        );
        assert_eq!(day, before);
    }
}

// --- Ending the workday -------------------------------------------------------------------

#[test]
fn a_wfh_workday_can_be_ended() {
    let day = work_ended();
    assert_eq!(
        day.phase(),
        Phase::WorkEnded {
            started_at: STARTED,
            ended_at: ENDED
        }
    );
    assert!(!day.needs_start());
}

#[test]
fn a_day_that_has_not_started_has_no_workday_to_end() {
    let mut day = DayState::new(december(21));
    assert_eq!(day.end_workday(ENDED), Err(DayError::NotStarted));
    assert_eq!(day, DayState::new(december(21)));
}

#[test]
fn only_wfh_days_have_a_workday_to_end() {
    for day_type in [DayType::Evening, DayType::Weekend, DayType::DayOff] {
        let mut day = started(day_type);
        assert_eq!(day.end_workday(ENDED), Err(DayError::NotWfh));
        assert_eq!(day, started(day_type));
    }
}

#[test]
fn ending_the_workday_twice_keeps_the_first_end() {
    let mut day = work_ended();
    assert_eq!(day.end_workday(ENDED + 60), Err(DayError::WorkAlreadyEnded));
    assert_eq!(day, work_ended());
}

// --- Work Mode ----------------------------------------------------------------------------

#[test]
fn work_mode_switches_on_and_off_in_every_phase() {
    for mut day in [
        DayState::new(december(21)),
        started(DayType::Weekend),
        work_ended(),
    ] {
        let before = day.clone();
        assert!(!day.context(time("20:00")).work_mode);
        day.set_work_mode(true);
        assert!(day.context(time("20:00")).work_mode);
        assert_eq!(day.phase(), before.phase());
        day.set_work_mode(false);
        assert_eq!(day, before);
    }
}

#[test]
fn work_mode_stays_on_into_the_next_day() {
    let mut day = started(DayType::Evening);
    day.set_work_mode(true);
    day.move_to(december(22));
    assert!(day.context(time("04:00")).work_mode);
    assert!(day.needs_start());
}

#[test]
fn starting_and_ending_the_workday_leave_work_mode_on() {
    let mut day = DayState::new(december(21));
    day.set_work_mode(true);
    day.start(DayType::Wfh, STARTED).unwrap();
    day.end_workday(ENDED).unwrap();
    assert!(day.context(time("19:00")).work_mode);
}

// --- What idle time counts as -------------------------------------------------------------

/// What ten idle minutes in an editor count as at `local_time`.
fn idle_at(day: &DayState, local_time: &str) -> (ActivityState, String) {
    let config = Config::from_toml_str(DEFAULT_CONFIG_TOML).expect("the default config is valid");
    let sample = Sample {
        at: STARTED,
        exe: Some("Code.exe".to_string()),
        title: Some("main.rs - Visual Studio Code".to_string()),
        idle_for: Duration::from_secs(10 * 60),
        fullscreen: false,
        video_playing: false,
        locked: false,
    };
    let activity = evaluate(&sample, &day.context(time(local_time)), &config);
    (activity.state, activity.category.to_string())
}

fn away() -> (ActivityState, String) {
    (ActivityState::Away, AWAY.to_string())
}

fn idle_work() -> (ActivityState, String) {
    (ActivityState::IdleCounted, WORK.to_string())
}

#[test]
fn idle_is_away_before_the_day_starts_and_on_days_without_work() {
    for day in [
        DayState::new(december(21)),
        started(DayType::Evening),
        started(DayType::Weekend),
        started(DayType::DayOff),
    ] {
        assert_eq!(idle_at(&day, "14:00"), away(), "{day:?}");
    }
}

#[test]
fn idle_on_a_wfh_day_is_work_from_11_00_until_the_workday_ends() {
    let day = started(DayType::Wfh);
    assert_eq!(idle_at(&day, "10:59"), away());
    assert_eq!(idle_at(&day, "11:00"), idle_work());
    assert_eq!(idle_at(&day, "18:30"), idle_work());
    assert_eq!(idle_at(&work_ended(), "18:30"), away());
}

#[test]
fn idle_is_away_again_once_a_wfh_day_is_over() {
    let mut day = started(DayType::Wfh);
    day.move_to(december(22));
    assert_eq!(idle_at(&day, "14:00"), away());
}

#[test]
fn idle_in_work_mode_is_work_in_every_phase() {
    let mut days = vec![DayState::new(december(21)), work_ended()];
    days.extend(ALL_TYPES.map(started));
    for mut day in days {
        day.set_work_mode(true);
        assert_eq!(
            idle_at(&day, "21:00"),
            (ActivityState::WorkMode, WORK.to_string()),
            "{day:?}"
        );
    }
}
