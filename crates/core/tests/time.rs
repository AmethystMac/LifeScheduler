use chrono::{FixedOffset, MappedLocalTime, NaiveDate, NaiveDateTime, TimeZone, Utc};
use lifescheduler_core::time::{
    ClockTime, local_clock_time, logical_date, logical_day_start, moment_in_day,
};

#[test]
fn parses_valid_hhmm() {
    assert_eq!(ClockTime::parse("00:00").unwrap().minutes(), 0);
    assert_eq!(ClockTime::parse("04:00").unwrap().minutes(), 240);
    assert_eq!(ClockTime::parse("23:59").unwrap().minutes(), 23 * 60 + 59);
}

#[test]
fn rejects_malformed_hhmm() {
    for bad in [
        "24:00", "12:60", "9:00", "09:5", "0900", "ab:cd", "", "09:00 ", "-1:00",
    ] {
        assert!(
            ClockTime::parse(bad).is_none(),
            "{bad:?} should be rejected"
        );
    }
}

#[test]
fn displays_as_hhmm() {
    assert_eq!(ClockTime::parse("07:05").unwrap().to_string(), "07:05");
}

#[test]
fn minutes_into_logical_day_counts_from_the_boundary() {
    let boundary = ClockTime::parse("04:00").unwrap();
    let at = |s: &str| ClockTime::parse(s).unwrap().minutes_into_day(boundary);
    assert_eq!(at("04:00"), 0);
    assert_eq!(at("18:30"), 14 * 60 + 30);
    // Times after midnight but before the boundary belong to the end of the same logical day.
    assert_eq!(at("00:00"), 20 * 60);
    assert_eq!(at("03:59"), 24 * 60 - 1);
}

fn boundary() -> ClockTime {
    ClockTime::parse("04:00").expect("a valid HH:MM")
}

/// UTC+1.
fn plus_one() -> FixedOffset {
    FixedOffset::east_opt(3600).expect("a valid offset")
}

fn date(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).expect("a valid date")
}

fn local(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> i64 {
    plus_one()
        .with_ymd_and_hms(y, mo, d, h, mi, s)
        .unwrap()
        .timestamp()
}

#[test]
fn logical_date_switches_at_the_boundary() {
    let on = |at| logical_date(at, &plus_one(), boundary());
    assert_eq!(on(local(2026, 12, 27, 3, 59, 59)), Some(date(2026, 12, 26)));
    assert_eq!(on(local(2026, 12, 27, 4, 0, 0)), Some(date(2026, 12, 27)));
    assert_eq!(
        on(local(2026, 12, 27, 23, 59, 59)),
        Some(date(2026, 12, 27))
    );
}

#[test]
fn logical_date_uses_local_time_not_utc() {
    // 03:30 UTC is 04:30 at UTC+1: a new day there, still the previous one in UTC.
    let at = Utc
        .with_ymd_and_hms(2026, 12, 27, 3, 30, 0)
        .unwrap()
        .timestamp();
    assert_eq!(
        logical_date(at, &plus_one(), boundary()),
        Some(date(2026, 12, 27))
    );
    assert_eq!(logical_date(at, &Utc, boundary()), Some(date(2026, 12, 26)));
}

#[test]
fn logical_date_handles_month_year_and_leap_day_ends() {
    let on = |at| logical_date(at, &plus_one(), boundary());
    assert_eq!(on(local(2027, 1, 1, 2, 0, 0)), Some(date(2026, 12, 31)));
    assert_eq!(on(local(2028, 3, 1, 3, 0, 0)), Some(date(2028, 2, 29)));
    assert_eq!(on(local(2027, 3, 1, 3, 0, 0)), Some(date(2027, 2, 28)));
}

#[test]
fn logical_day_start_is_the_boundary_in_local_time() {
    assert_eq!(
        logical_day_start(date(2026, 12, 27), &plus_one(), boundary()),
        Some(local(2026, 12, 27, 4, 0, 0))
    );
    let utc_start = Utc
        .with_ymd_and_hms(2026, 12, 27, 3, 0, 0)
        .unwrap()
        .timestamp();
    assert_eq!(
        logical_day_start(date(2026, 12, 27), &plus_one(), boundary()),
        Some(utc_start)
    );
}

#[test]
fn logical_day_start_round_trips_through_logical_date() {
    for d in [date(2026, 12, 26), date(2027, 1, 1), date(2028, 2, 29)] {
        let start = logical_day_start(d, &plus_one(), boundary()).unwrap();
        assert_eq!(logical_date(start, &plus_one(), boundary()), Some(d));
        assert_eq!(
            logical_date(start - 1, &plus_one(), boundary()),
            d.pred_opt()
        );
    }
}

#[test]
fn logical_date_of_an_impossible_timestamp_is_none() {
    assert_eq!(logical_date(i64::MAX, &plus_one(), boundary()), None);
    assert_eq!(logical_date(i64::MIN, &plus_one(), boundary()), None);
}

/// A time zone with a single clock change at `change` (UTC Unix seconds).
#[derive(Clone)]
struct ClockChange {
    change: i64,
    before: FixedOffset,
    after: FixedOffset,
}

impl TimeZone for ClockChange {
    type Offset = FixedOffset;

    fn from_offset(_: &FixedOffset) -> Self {
        unimplemented!("not needed by the tests")
    }

    fn offset_from_local_date(&self, _: &NaiveDate) -> MappedLocalTime<FixedOffset> {
        unimplemented!("not needed by the tests")
    }

    fn offset_from_local_datetime(&self, local: &NaiveDateTime) -> MappedLocalTime<FixedOffset> {
        let utc =
            |offset: FixedOffset| local.and_utc().timestamp() - i64::from(offset.local_minus_utc());
        match (
            utc(self.before) < self.change,
            utc(self.after) >= self.change,
        ) {
            (true, true) => MappedLocalTime::Ambiguous(self.before, self.after),
            (true, false) => MappedLocalTime::Single(self.before),
            (false, true) => MappedLocalTime::Single(self.after),
            (false, false) => MappedLocalTime::None,
        }
    }

    fn offset_from_utc_date(&self, _: &NaiveDate) -> FixedOffset {
        unimplemented!("not needed by the tests")
    }

    fn offset_from_utc_datetime(&self, utc: &NaiveDateTime) -> FixedOffset {
        if utc.and_utc().timestamp() < self.change {
            self.before
        } else {
            self.after
        }
    }
}

/// 28 March 2027 at 01:00 UTC: the clocks go from 02:00 (+1) to 03:00 (+2).
fn spring() -> ClockChange {
    ClockChange {
        change: Utc
            .with_ymd_and_hms(2027, 3, 28, 1, 0, 0)
            .unwrap()
            .timestamp(),
        before: plus_one(),
        after: FixedOffset::east_opt(2 * 3600).expect("a valid offset"),
    }
}

/// 31 October 2027 at 01:00 UTC: the clocks go from 03:00 (+2) back to 02:00 (+1).
fn autumn() -> ClockChange {
    ClockChange {
        change: Utc
            .with_ymd_and_hms(2027, 10, 31, 1, 0, 0)
            .unwrap()
            .timestamp(),
        before: FixedOffset::east_opt(2 * 3600).expect("a valid offset"),
        after: plus_one(),
    }
}

#[test]
fn a_clock_change_makes_the_logical_day_an_hour_shorter_or_longer() {
    let length = |tz: ClockChange, from, to| {
        logical_day_start(to, &tz, boundary()).unwrap()
            - logical_day_start(from, &tz, boundary()).unwrap()
    };
    assert_eq!(
        length(spring(), date(2027, 3, 27), date(2027, 3, 28)),
        23 * 3600
    );
    assert_eq!(
        length(autumn(), date(2027, 10, 30), date(2027, 10, 31)),
        25 * 3600
    );
}

#[test]
fn the_date_never_goes_back_when_the_clocks_change_at_the_boundary() {
    // 02:30 is skipped in spring and happens twice in autumn.
    let boundary = ClockTime::parse("02:30").unwrap();
    for (tz, day) in [
        (spring(), date(2027, 3, 28)),
        (autumn(), date(2027, 10, 31)),
    ] {
        let start = logical_day_start(day, &tz, boundary).unwrap();
        for minute in -180..180 {
            let expected = if minute < 0 {
                day.pred_opt()
            } else {
                Some(day)
            };
            assert_eq!(
                logical_date(start + minute * 60, &tz, boundary),
                expected,
                "{minute} min from the start of {day}"
            );
        }
    }
}

#[test]
fn local_clock_time_uses_the_time_zone_and_drops_seconds() {
    let at = local(2026, 12, 27, 0, 30, 59);
    assert_eq!(local_clock_time(at, &plus_one()), ClockTime::parse("00:30"));
    // The same moment is still the evening before in UTC.
    assert_eq!(local_clock_time(at, &Utc), ClockTime::parse("23:30"));
}

#[test]
fn local_clock_time_of_an_impossible_timestamp_is_none() {
    assert_eq!(local_clock_time(i64::MAX, &Utc), None);
}

#[test]
fn a_clock_time_is_found_in_its_logical_day_also_after_midnight() {
    let moment = |time: &str| {
        let time = ClockTime::parse(time).unwrap();
        moment_in_day(date(2026, 12, 31), time, &plus_one(), boundary())
    };
    assert_eq!(moment("04:00"), Some(local(2026, 12, 31, 4, 0, 0)));
    assert_eq!(moment("18:00"), Some(local(2026, 12, 31, 18, 0, 0)));
    assert_eq!(moment("00:00"), Some(local(2027, 1, 1, 0, 0, 0)));
    assert_eq!(moment("03:59"), Some(local(2027, 1, 1, 3, 59, 0)));
}
