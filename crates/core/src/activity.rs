//! Decides what one sample counts as: active use, idle time that still counts, Away or Work.
//!
//! The checks run in this order:
//! 1. Work Mode on → Work, whatever the PC shows (even a locked screen during a meeting held on
//!    another machine).
//! 2. Locked → Away, or Work during WFH working hours.
//! 3. Idle past the threshold → the window's rule when something is full-screen or a video is
//!    playing (controller play and watching don't register as input); Work during WFH working
//!    hours; otherwise Away.
//! 4. Otherwise → the window's rule.

use std::time::Duration;

use crate::classify::{Classification, UNCATEGORIZED};
use crate::config::Config;
use crate::day::DayType;
use crate::time::ClockTime;

/// Built-in category for Work Mode and WFH working hours.
pub const WORK: &str = "Work";
/// Built-in category for time away from the PC.
pub const AWAY: &str = "Away";
/// Where an idle video goes when no rule claims its window, if the config has this category.
const VIDEO_FALLBACK: &str = "Entertainment";

/// One reading of the PC's state, taken every few seconds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sample {
    /// When it was taken, in UTC Unix seconds.
    pub at: i64,
    /// Program file name, e.g. `firefox.exe`; `None` when it couldn't be read.
    pub exe: Option<String>,
    /// Foreground window title; `None` when there's no window.
    pub title: Option<String>,
    /// Time since the last keyboard or mouse input.
    pub idle_for: Duration,
    /// The foreground window fills its monitor.
    pub fullscreen: bool,
    /// Something asks Windows to keep the display on, e.g. a playing video.
    pub video_playing: bool,
    /// The session is locked.
    pub locked: bool,
}

/// What the rest of the app knows at the time of the sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Context {
    pub work_mode: bool,
    /// `None` until the user starts the day.
    pub day_type: Option<DayType>,
    /// Local wall-clock time of the sample.
    pub local_time: ClockTime,
    /// On a WFH day: the user has confirmed the workday is over.
    pub work_ended: bool,
}

/// How a sample's time is counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ActivityState {
    /// Someone is using the PC.
    Active,
    /// No input, but the time still counts (full-screen, video, WFH working hours).
    IdleCounted,
    Away,
    WorkMode,
    /// No samples at all: the PC was off, asleep, or the app wasn't running.
    DeviceOff,
}

/// The verdict for one sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Activity<'c> {
    pub state: ActivityState,
    pub category: &'c str,
    /// The rule that picked the category, when one did.
    pub rule: Option<&'c str>,
    /// For idle and locked verdicts: the last input, in UTC Unix seconds. The verdict applies
    /// from then on, since the time until the idle threshold was reached already passed as
    /// active.
    pub since: Option<i64>,
}

/// Applies the rules in the module docs to one sample.
pub fn evaluate<'c>(sample: &Sample, context: &Context, config: &'c Config) -> Activity<'c> {
    if context.work_mode {
        return Activity {
            state: ActivityState::WorkMode,
            category: WORK,
            rule: None,
            since: None,
        };
    }

    let since = Some(last_input(sample));
    let work_hours = in_wfh_work_hours(context, config);
    let idle_activity = |state, category| Activity {
        state,
        category,
        rule: None,
        since,
    };

    if sample.locked {
        return if work_hours {
            idle_activity(ActivityState::IdleCounted, WORK)
        } else {
            idle_activity(ActivityState::Away, AWAY)
        };
    }

    let window = config
        .classifier()
        .classify(sample.exe.as_deref(), sample.title.as_deref());

    let threshold = Duration::from_secs(u64::from(config.settings.idle_threshold_minutes) * 60);
    if sample.idle_for < threshold {
        return from_window(ActivityState::Active, window, None);
    }

    if sample.video_playing && window.rule.is_none() {
        return idle_activity(ActivityState::IdleCounted, video_fallback(config));
    }
    if sample.fullscreen || sample.video_playing {
        return from_window(ActivityState::IdleCounted, window, since);
    }
    if work_hours {
        return idle_activity(ActivityState::IdleCounted, WORK);
    }
    idle_activity(ActivityState::Away, AWAY)
}

fn from_window(
    state: ActivityState,
    window: Classification<'_>,
    since: Option<i64>,
) -> Activity<'_> {
    Activity {
        state,
        category: window.category,
        rule: window.rule,
        since,
    }
}

fn last_input(sample: &Sample) -> i64 {
    let idle = i64::try_from(sample.idle_for.as_secs()).unwrap_or(i64::MAX);
    sample.at.saturating_sub(idle)
}

/// WFH days count idle time as work from the work start until the user ends the workday, even
/// past midnight: the logical day only ends at the day boundary.
fn in_wfh_work_hours(context: &Context, config: &Config) -> bool {
    let boundary = config.settings.day_boundary;
    context.day_type == Some(DayType::Wfh)
        && !context.work_ended
        && context.local_time.minutes_into_day(boundary)
            >= config.wfh.work_start.minutes_into_day(boundary)
}

fn video_fallback(config: &Config) -> &str {
    config
        .categories
        .iter()
        .map(|c| c.name.get_ref().as_str())
        .find(|&name| name == VIDEO_FALLBACK)
        .unwrap_or(UNCATEGORIZED)
}
