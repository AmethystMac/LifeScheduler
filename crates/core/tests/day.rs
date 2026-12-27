use std::time::Duration;

use chrono::{FixedOffset, NaiveDate, NaiveDateTime, TimeZone};
use lifescheduler_core::activity::{AWAY, ActivityState, Sample, WORK, evaluate};
use lifescheduler_core::config::{Config, DEFAULT_CONFIG_TOML};
use lifescheduler_core::day::{DayError, DayState, DayType, Phase, is_evening, suggest_day_type};
use lifescheduler_core::time::{ClockTime, local_clock_time, logical_date};

/// When the test days are started and their workdays ended; only the values matter.
const STARTED: i64 = 1_800_000_000;
const ENDED: i64 = STARTED + 8 * 3600;

const ALL_TYPES: [DayType; 3] = [DayType::Workday, DayType::Weekend, DayType::DayOff];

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

fn is_evening_at(moment: &str) -> bool {
    let local_time = local_clock_time(at(moment), &tz()).expect("a moment in range");
    is_evening(local_time, time("04:00"))
}

fn started(day_type: DayType) -> DayState {
    let mut day = DayState::new(december(21));
    day.start(day_type, STARTED)
        .expect("a new day can be started");
    day
}

fn work_ended() -> DayState {
    let mut day = started(DayType::Workday);
    day.end_workday(ENDED)
        .expect("a started workday can be ended");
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
fn weekdays_suggest_a_workday_and_the_other_days_a_weekend() {
    for day in 21..=27 {
        let expected = if day <= 25 {
            DayType::Workday
        } else {
            DayType::Weekend
        };
        assert_eq!(suggest_day_type(december(day)), expected, "{day}");
    }
}

#[test]
fn work_is_probably_over_from_18_00_until_the_next_day_begins() {
    for (moment, expected) in [
        ("2026-12-21 04:00", false),
        ("2026-12-21 10:00", false),
        ("2026-12-21 17:59", false),
        ("2026-12-21 18:00", true),
        ("2026-12-21 23:59", true),
        ("2026-12-22 03:59", true),
        ("2026-12-22 04:00", false),
    ] {
        assert_eq!(is_evening_at(moment), expected, "{moment}");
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
    for mut day in [started(DayType::Weekend), work_ended()] {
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
    for mut day in [started(DayType::Weekend), work_ended()] {
        day.move_to(date_at(at("2026-12-22 04:00")));
        assert!(day.needs_start());
        assert_eq!(day.phase(), Phase::NotStarted);
        assert_eq!(day.date(), december(22));
    }
}

#[test]
fn a_second_start_is_refused_and_keeps_the_first() {
    for mut day in [started(DayType::Workday), work_ended()] {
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
fn a_workday_can_be_ended() {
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
fn other_days_have_no_workday_to_end() {
    for day_type in [DayType::Weekend, DayType::DayOff] {
        let mut day = started(day_type);
        assert_eq!(day.end_workday(ENDED), Err(DayError::NotWorkday));
        assert_eq!(day, started(day_type));
    }
}

#[test]
fn ending_the_workday_twice_keeps_the_first_end() {
    let mut day = work_ended();
    assert_eq!(day.end_workday(ENDED + 60), Err(DayError::WorkAlreadyEnded));
    assert_eq!(day, work_ended());
}

#[test]
fn a_workday_goes_on_from_its_start_until_it_is_ended() {
    assert_eq!(started(DayType::Workday).workday_since(), Some(STARTED));
    assert_eq!(work_ended().workday_since(), None);
    for day in [
        DayState::new(december(21)),
        started(DayType::Weekend),
        started(DayType::DayOff),
    ] {
        assert_eq!(day.workday_since(), None, "{day:?}");
    }
    let mut day = started(DayType::Workday);
    day.move_to(december(22));
    assert_eq!(day.workday_since(), None);
}

#[test]
fn work_can_be_over_the_moment_the_day_is_started() {
    let mut day = started(DayType::Workday);
    day.end_workday(STARTED).unwrap();
    assert_eq!(idle_at(&day, "18:30"), away());
    assert_eq!(day.workday_since(), None);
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
    let mut day = started(DayType::Weekend);
    day.set_work_mode(true);
    day.move_to(december(22));
    assert!(day.context(time("04:00")).work_mode);
    assert!(day.needs_start());
}

#[test]
fn starting_and_ending_the_workday_leave_work_mode_on() {
    let mut day = DayState::new(december(21));
    day.set_work_mode(true);
    day.start(DayType::Workday, STARTED).unwrap();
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
        started(DayType::Weekend),
        started(DayType::DayOff),
    ] {
        assert_eq!(idle_at(&day, "14:00"), away(), "{day:?}");
    }
}

#[test]
fn idle_on_a_workday_is_work_from_11_00_until_the_workday_ends() {
    let day = started(DayType::Workday);
    assert_eq!(idle_at(&day, "10:59"), away());
    assert_eq!(idle_at(&day, "11:00"), idle_work());
    assert_eq!(idle_at(&day, "18:30"), idle_work());
    assert_eq!(idle_at(&work_ended(), "18:30"), away());
}

#[test]
fn idle_is_away_again_once_a_workday_is_over() {
    let mut day = started(DayType::Workday);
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
