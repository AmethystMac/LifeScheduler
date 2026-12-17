//! Clock-free time helpers.

use std::fmt;

use serde::{Deserialize, Deserializer, de};

const MINUTES_PER_DAY: u16 = 24 * 60;

/// A wall-clock time of day written as `HH:MM` (24-hour, two digits each).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ClockTime {
    minutes: u16,
}

impl ClockTime {
    /// Parses exactly `HH:MM` with `00 ≤ HH ≤ 23` and `00 ≤ MM ≤ 59`.
    pub fn parse(text: &str) -> Option<Self> {
        let (hh, mm) = text.split_once(':')?;
        let two_digits = |s: &str| s.len() == 2 && s.bytes().all(|b| b.is_ascii_digit());
        if !two_digits(hh) || !two_digits(mm) {
            return None;
        }
        let hours: u16 = hh.parse().ok()?;
        let minutes: u16 = mm.parse().ok()?;
        (hours < 24 && minutes < 60).then_some(Self {
            minutes: hours * 60 + minutes,
        })
    }

    /// Minutes since midnight.
    pub fn minutes(self) -> u16 {
        self.minutes
    }

    /// Minutes since the start of the logical day that begins at `boundary`. Times after
    /// midnight but before the boundary count as the end of the same logical day.
    pub fn minutes_into_day(self, boundary: ClockTime) -> u16 {
        (self.minutes + MINUTES_PER_DAY - boundary.minutes) % MINUTES_PER_DAY
    }

    /// The inverse of [`ClockTime::minutes_into_day`].
    pub fn from_minutes_into_day(minutes: u16, boundary: ClockTime) -> Self {
        Self {
            minutes: (minutes % MINUTES_PER_DAY + boundary.minutes) % MINUTES_PER_DAY,
        }
    }
}

impl fmt::Display for ClockTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:02}:{:02}", self.minutes / 60, self.minutes % 60)
    }
}

impl<'de> Deserialize<'de> for ClockTime {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text).ok_or_else(|| {
            de::Error::custom(format!(
                "invalid time {text:?}: expected HH:MM, e.g. \"09:30\""
            ))
        })
    }
}
