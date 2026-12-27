//! The day being tracked: what kind it is, whether the user has started it and, when working
//! from home, whether the workday is over.

use chrono::{Datelike, NaiveDate, Weekday};

use crate::activity::Context;
use crate::time::ClockTime;

/// From this time on, a weekday is suggested as an evening after the office instead of WFH.
const EVENING_FROM: &str = "18:00";

/// Chosen by the user when they start the day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DayType {
    /// Working from home: work from the configured start until the user ends the workday.
    Wfh,
    /// A weekday evening after a day at the office.
    Evening,
    Weekend,
    DayOff,
}

/// The day type to offer first when the user starts the logical day `date` at `local_time`.
/// Never `DayOff`: only the user can decide that.
pub fn suggest_day_type(date: NaiveDate, local_time: ClockTime, boundary: ClockTime) -> DayType {
    if matches!(date.weekday(), Weekday::Sat | Weekday::Sun) {
        return DayType::Weekend;
    }
    let evening_from = ClockTime::parse(EVENING_FROM).expect("the constant is a valid HH:MM");
    // Counted from the boundary, so that the hours after midnight are late, not early.
    if local_time.minutes_into_day(boundary) < evening_from.minutes_into_day(boundary) {
        DayType::Wfh
    } else {
        DayType::Evening
    }
}

/// How far the day has got. Times are UTC Unix seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    NotStarted,
    Started {
        day_type: DayType,
        at: i64,
    },
    /// WFH days only: the user has confirmed that the workday is over.
    WorkEnded {
        started_at: i64,
        ended_at: i64,
    },
}

/// Why a step was refused. The day stays as it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum DayError {
    #[error("the day has already been started")]
    AlreadyStarted,
    #[error("the day has not been started yet")]
    NotStarted,
    #[error("only a day working from home has a workday to end")]
    NotWfh,
    #[error("the workday has already been ended")]
    WorkAlreadyEnded,
}

/// The current logical day and Work Mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayState {
    date: NaiveDate,
    phase: Phase,
    /// Not part of the phase: it can be on at any time, even across days.
    work_mode: bool,
}

impl DayState {
    /// The logical day `date`, not started, with Work Mode off. To restore a stored day, repeat
    /// its steps with the stored times.
    pub fn new(date: NaiveDate) -> Self {
        Self {
            date,
            phase: Phase::NotStarted,
            work_mode: false,
        }
    }

    /// The logical date.
    pub fn date(&self) -> NaiveDate {
        self.date
    }

    /// How far the day has got.
    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// Says which logical day it is now. Another date begins a day that is not started; the same
    /// date changes nothing. Work Mode stays on, because only the user turns it off.
    pub fn move_to(&mut self, date: NaiveDate) {
        if date != self.date {
            self.date = date;
            self.phase = Phase::NotStarted;
        }
    }

    /// Whether the user still has to start this day.
    pub fn needs_start(&self) -> bool {
        self.phase == Phase::NotStarted
    }

    /// Starts the day at `at` as `day_type`.
    pub fn start(&mut self, day_type: DayType, at: i64) -> Result<(), DayError> {
        if !self.needs_start() {
            return Err(DayError::AlreadyStarted);
        }
        self.phase = Phase::Started { day_type, at };
        Ok(())
    }

    /// Ends the workday of a WFH day at `at`.
    pub fn end_workday(&mut self, at: i64) -> Result<(), DayError> {
        match self.phase {
            Phase::NotStarted => Err(DayError::NotStarted),
            Phase::WorkEnded { .. } => Err(DayError::WorkAlreadyEnded),
            Phase::Started {
                day_type: DayType::Wfh,
                at: started_at,
            } => {
                self.phase = Phase::WorkEnded {
                    started_at,
                    ended_at: at,
                };
                Ok(())
            }
            Phase::Started { .. } => Err(DayError::NotWfh),
        }
    }

    /// Whether Work Mode is on.
    pub fn work_mode(&self) -> bool {
        self.work_mode
    }

    /// Turns Work Mode on or off.
    pub fn set_work_mode(&mut self, on: bool) {
        self.work_mode = on;
    }

    /// What the activity rules need to know about the day for a sample taken at `local_time`.
    pub fn context(&self, local_time: ClockTime) -> Context {
        let (day_type, work_ended) = match self.phase {
            Phase::NotStarted => (None, false),
            Phase::Started { day_type, .. } => (Some(day_type), false),
            Phase::WorkEnded { .. } => (Some(DayType::Wfh), true),
        };
        Context {
            work_mode: self.work_mode,
            day_type,
            local_time,
            work_ended,
        }
    }
}
