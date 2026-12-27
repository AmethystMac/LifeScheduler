//! Turns the weekly targets into targets for one day: what is left of the week is spread over
//! today and the days to come, in proportion to the time each of them has for tasks.

use std::collections::HashMap;

use chrono::{Datelike, Days, NaiveDate};

use crate::config::{Config, Weekday};
use crate::day::{DayType, suggest_day_type};
use crate::time::ClockTime;

const DAYS_PER_WEEK: u32 = 7;

/// When a day is expected to start, for templates that begin with "from the start of the day".
/// Not the real start: a late start should not make the day's targets smaller.
const WORKDAY_EVENING_START: &str = "18:30";
const FREE_DAY_START: &str = "09:00";

/// What one category needs. Times are in seconds, like the tracked totals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DailyTarget {
    pub category: String,
    /// For the whole day: time already spent on the category today is not taken off.
    pub today_seconds: i64,
    /// What was left of the weekly target when the day began.
    pub left_this_week_seconds: i64,
}

/// The first day of the week that `date` is in.
pub fn week_start(date: NaiveDate, starts_on: Weekday) -> NaiveDate {
    // Both count from Monday = 0.
    let first = starts_on as u32;
    let days_in = (date.weekday().num_days_from_monday() + DAYS_PER_WEEK - first) % DAYS_PER_WEEK;
    date.checked_sub_days(Days::new(days_in.into()))
        .unwrap_or(date)
}

/// How many minutes a usual day of this type has for tasks: the slots of its template, without
/// the fixed blocks (meals) that overlap them. On a workday only the evening counts.
pub fn capacity_minutes(config: &Config, day_type: DayType) -> u32 {
    let (template, usual_start) = match day_type {
        DayType::Workday => (&config.templates.evening, WORKDAY_EVENING_START),
        DayType::Weekend => (&config.templates.weekend, FREE_DAY_START),
        DayType::DayOff => (&config.templates.day_off, FREE_DAY_START),
    };
    let usual_start = ClockTime::parse(usual_start).expect("the constants are valid HH:MM");
    let into_day = |time: ClockTime| time.minutes_into_day(config.settings.day_boundary);
    let is_fixed = |minute: u16| {
        config
            .fixed
            .values()
            .any(|block| (into_day(block.start)..into_day(block.end)).contains(&minute))
    };

    template
        .iter()
        .map(|entry| entry.get_ref())
        .filter(|entry| entry.slot.is_some())
        .flat_map(|slot| {
            let from = slot.from.as_ref().map_or(usual_start, |t| *t.get_ref());
            let until = slot
                .until
                .as_ref()
                .map_or(config.settings.bedtime, |t| *t.get_ref());
            into_day(from)..into_day(until)
        })
        // Minute by minute, so that fixed blocks that overlap each other count once.
        .filter(|&minute| !is_fixed(minute))
        .map(|_| 1)
        .sum()
}

/// What each planned category needs on `date`, highest priority first.
///
/// `day_type` is what the user chose for that day; the rest of the week is expected to be made of
/// usual days. `done_before_today` holds the seconds per category from the start of the week (see
/// [`week_start`]) up to, but not including, `date`.
pub fn daily_targets(
    config: &Config,
    date: NaiveDate,
    day_type: DayType,
    done_before_today: &HashMap<String, i64>,
) -> Vec<DailyTarget> {
    let today = capacity_minutes(config, day_type);
    let first_day = week_start(date, config.settings.week_starts_on);
    let days_to_come: u32 = first_day
        .iter_days()
        .take(DAYS_PER_WEEK as usize)
        .filter(|&day| day > date)
        .map(|day| capacity_minutes(config, suggest_day_type(day)))
        .sum();

    config
        .planning_order()
        .into_iter()
        .map(|category| {
            let done = done_before_today.get(category).copied().unwrap_or(0);
            let left = weekly_target_seconds(config, category)
                .saturating_sub(done)
                .max(0);
            DailyTarget {
                category: category.to_string(),
                today_seconds: share(left, today, today + days_to_come),
                left_this_week_seconds: left,
            }
        })
        .collect()
}

/// A category without a target, or with a negative one, needs nothing.
fn weekly_target_seconds(config: &Config, category: &str) -> i64 {
    let hours = config
        .categories
        .iter()
        .find(|c| c.name.get_ref() == category)
        .and_then(|c| c.weekly_target_hours)
        .unwrap_or(0.0);
    ((hours * 3600.0).round() as i64).max(0)
}

/// `part / whole` of `seconds`, rounded. Zero if the week has no time for tasks at all.
fn share(seconds: i64, part: u32, whole: u32) -> i64 {
    if whole == 0 {
        return 0;
    }
    (seconds as f64 * f64::from(part) / f64::from(whole)).round() as i64
}
