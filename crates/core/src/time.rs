//! Clock-free time helpers.

use std::fmt;

use chrono::{
    DateTime, FixedOffset, NaiveDate, NaiveDateTime, NaiveTime, Offset, TimeDelta, TimeZone,
    Timelike,
};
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

/// The local wall-clock time of a moment. `None` for a timestamp outside chrono's range.
pub fn local_clock_time<Tz: TimeZone>(at: i64, tz: &Tz) -> Option<ClockTime> {
    let utc = DateTime::from_timestamp(at, 0)?.naive_utc();
    let local = utc.checked_add_offset(tz.offset_from_utc_datetime(&utc).fix())?;
    let minutes = u16::try_from(local.hour() * 60 + local.minute()).ok()?;
    Some(ClockTime { minutes })
}

/// The logical date of a moment: its local date, where times before `boundary` (e.g. 04:00)
/// still belong to the day before. `None` for a timestamp outside chrono's range.
pub fn logical_date<Tz: TimeZone>(at: i64, tz: &Tz, boundary: ClockTime) -> Option<NaiveDate> {
    let utc = DateTime::from_timestamp(at, 0)?.naive_utc();
    let guess = utc
        .checked_add_offset(tz.offset_from_utc_datetime(&utc).fix())?
        .checked_sub_signed(boundary_offset(boundary))?
        .date();
    // A clock change around the boundary can put the wall clock on the wrong side of it, so the
    // start of the day has the last word.
    let has_started =
        |date: &NaiveDate| logical_day_start(*date, tz, boundary).is_some_and(|start| start <= at);
    guess
        .succ_opt()
        .filter(has_started)
        .or_else(|| Some(guess).filter(has_started))
        .or_else(|| guess.pred_opt())
}

/// When the logical day `date` begins, in UTC Unix seconds: `boundary` local time on that date.
/// If a clock change repeats that local time, the first one counts; if it skips it, the day
/// begins when the old clock would have shown it.
pub fn logical_day_start<Tz: TimeZone>(
    date: NaiveDate,
    tz: &Tz,
    boundary: ClockTime,
) -> Option<i64> {
    let local = date
        .and_time(NaiveTime::MIN)
        .checked_add_signed(boundary_offset(boundary))?;
    if let Some(offset) = tz.offset_from_local_datetime(&local).earliest() {
        return to_utc(local, offset.fix());
    }
    let day_before = local.checked_sub_signed(TimeDelta::days(1))?;
    to_utc(local, tz.offset_from_utc_datetime(&day_before).fix())
}

/// The moment the local clock shows `time` during the logical day `date`, in UTC Unix seconds.
/// Times before `boundary` are the ones after midnight. Around a clock change, the same holds as
/// for [`logical_day_start`].
pub fn moment_in_day<Tz: TimeZone>(
    date: NaiveDate,
    time: ClockTime,
    tz: &Tz,
    boundary: ClockTime,
) -> Option<i64> {
    let date = if time < boundary {
        date.succ_opt()?
    } else {
        date
    };
    logical_day_start(date, tz, time)
}

fn to_utc(local: NaiveDateTime, offset: FixedOffset) -> Option<i64> {
    Some(local.checked_sub_offset(offset)?.and_utc().timestamp())
}

fn boundary_offset(boundary: ClockTime) -> TimeDelta {
    TimeDelta::minutes(i64::from(boundary.minutes()))
}
