use chrono::{FixedOffset, MappedLocalTime, NaiveDateTime, Utc};
use eframe::egui::{Color32, Rangef};
use lifescheduler_core::activity::{AWAY, WORK};
use lifescheduler_core::config::Config;
use lifescheduler_core::spans::DEVICE_OFF;

use super::*;

const MINUTE: i64 = 60;

/// UTC+1.
fn tz() -> FixedOffset {
    FixedOffset::east_opt(3600).unwrap()
}

fn boundary() -> ClockTime {
    ClockTime::parse("04:00").unwrap()
}

/// Local time on a day in December 2026.
fn at(day: u32, hour: u32, minute: u32) -> i64 {
    tz().with_ymd_and_hms(2026, 12, day, hour, minute, 0)
        .unwrap()
        .timestamp()
}

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, day).unwrap()
}

fn range(from: i64, until: i64) -> Range {
    Range { from, until }
}

/// Monday the 21st.
fn day() -> Range {
    range(at(21, 4, 0), at(22, 4, 0))
}

fn piece(from: i64, until: i64, name: &str, kind: Kind) -> Piece {
    Piece {
        range: range(from, until),
        name: name.to_owned(),
        kind,
    }
}

fn category(from: i64, until: i64, name: &str) -> Piece {
    piece(from, until, name, Kind::Category)
}

fn device_off(from: i64, until: i64) -> Piece {
    piece(from, until, DEVICE_OFF, Kind::DeviceOff)
}

fn span(from: i64, until: i64, state: ActivityState, category: &str) -> Span {
    Span {
        logical_date: date(21),
        start_at: from,
        end_at: until,
        state,
        category: category.to_owned(),
        exe: None,
        title: None,
        rule: None,
    }
}

fn active(from: i64, until: i64, category: &str) -> Span {
    span(from, until, ActivityState::Active, category)
}

fn colors() -> CategoryColors {
    CategoryColors::new(&Config::built_in().categories)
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
        // Only asked about 04:00, which exists once on both days.
        let utc = local.and_utc().timestamp() - i64::from(self.after.local_minus_utc());
        MappedLocalTime::Single(if utc < self.change {
            self.before
        } else {
            self.after
        })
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

fn clock_change(month: u32, day: u32, before: i32, after: i32) -> ClockChange {
    ClockChange {
        change: Utc
            .with_ymd_and_hms(2027, month, day, 1, 0, 0)
            .unwrap()
            .timestamp(),
        before: FixedOffset::east_opt(before * 3600).unwrap(),
        after: FixedOffset::east_opt(after * 3600).unwrap(),
    }
}

/// The clocks go from 02:00 to 03:00 in the night after 27 March 2027.
fn spring() -> ClockChange {
    clock_change(3, 28, 1, 2)
}

/// The clocks go from 03:00 back to 02:00 in the night after 30 October 2027.
fn autumn() -> ClockChange {
    clock_change(10, 31, 2, 1)
}

#[test]
fn the_whole_day_goes_from_boundary_to_boundary() {
    assert_eq!(whole_day(date(21), &tz(), boundary()), Some(day()));
}

#[test]
fn the_whole_day_is_shorter_or_longer_when_the_clocks_change() {
    for (tz, month, day, hours) in [(spring(), 3, 27, 23), (autumn(), 10, 30, 25)] {
        let date = NaiveDate::from_ymd_opt(2027, month, day).unwrap();
        let range = whole_day(date, &tz, boundary()).unwrap();
        assert_eq!(range.until - range.from, hours * HOUR);
    }
}

#[test]
fn the_used_part_is_in_full_hours_around_the_plan_and_what_was_done() {
    let plan = [category(at(21, 10, 20), at(21, 22, 10), "Projects")];
    let done = [category(at(21, 9, 5), at(21, 11, 0), "English")];
    let used = |planned, actual| used_part(day(), planned, actual, at(21, 11, 0), &tz());
    assert_eq!(used(&plan, &done), Some(range(at(21, 9, 0), at(21, 23, 0))));
    assert_eq!(used(&plan, &[]), Some(range(at(21, 10, 0), at(21, 23, 0))));
    assert_eq!(used(&[], &done), Some(range(at(21, 9, 0), at(21, 11, 0))));
}

#[test]
fn the_used_part_starts_after_the_night_with_the_pc_off() {
    let done = [
        device_off(at(21, 4, 0), at(21, 9, 30)),
        category(at(21, 9, 30), at(21, 10, 0), "English"),
        device_off(at(21, 10, 0), at(21, 12, 0)),
        category(at(21, 12, 0), at(21, 12, 30), "English"),
    ];
    assert_eq!(
        used_part(day(), &[], &done, at(21, 12, 30), &tz()),
        Some(range(at(21, 9, 0), at(21, 13, 0)))
    );
}

#[test]
fn the_used_part_goes_on_until_now() {
    let plan = [category(at(21, 20, 0), at(21, 23, 30), "Projects")];
    assert_eq!(
        used_part(day(), &plan, &[], at(22, 0, 40), &tz()),
        Some(range(at(21, 20, 0), at(22, 1, 0)))
    );
}

#[test]
fn the_used_part_never_leaves_the_day() {
    // A day that changes at half past.
    let day = range(at(21, 4, 30), at(22, 4, 30));
    let done = [category(at(21, 4, 40), at(22, 4, 20), "Games")];
    assert_eq!(used_part(day, &[], &done, at(22, 4, 20), &tz()), Some(day));
}

#[test]
fn the_first_second_of_a_day_already_has_a_used_part() {
    let done = [category(at(21, 10, 0), at(21, 10, 0), "Games")];
    assert_eq!(
        used_part(day(), &[], &done, at(21, 10, 0), &tz()),
        Some(range(at(21, 10, 0), at(21, 11, 0)))
    );
}

#[test]
fn a_day_without_anything_but_the_pc_off_has_no_used_part() {
    let off = [device_off(at(21, 4, 0), at(21, 9, 0))];
    for done in [&off[..], &[]] {
        assert_eq!(used_part(day(), &[], done, at(21, 9, 0), &tz()), None);
    }
}

#[test]
fn neighbours_of_the_same_category_become_one_piece() {
    let t0 = at(21, 9, 0);
    let spans = [
        active(t0, t0 + 10, "Projects"),
        span(t0 + 10, t0 + 30, ActivityState::IdleCounted, "Projects"),
        active(t0 + 30, t0 + 40, "Projects"),
        active(t0 + 40, t0 + 50, "English"),
        active(t0 + 50, t0 + 60, "Projects"),
        // After a gap.
        active(t0 + 70, t0 + 80, "Projects"),
    ];
    assert_eq!(
        actual(&spans),
        [
            category(t0, t0 + 40, "Projects"),
            category(t0 + 40, t0 + 50, "English"),
            category(t0 + 50, t0 + 60, "Projects"),
            category(t0 + 70, t0 + 80, "Projects"),
        ]
    );
}

#[test]
fn time_without_a_rule_away_or_with_the_pc_off_is_told_apart() {
    let t0 = at(21, 9, 0);
    let spans = [
        active(t0, t0 + 10, UNCATEGORIZED),
        span(t0 + 10, t0 + 20, ActivityState::Away, AWAY),
        span(t0 + 20, t0 + 30, ActivityState::DeviceOff, DEVICE_OFF),
        span(t0 + 30, t0 + 40, ActivityState::WorkMode, WORK),
    ];
    assert_eq!(
        actual(&spans),
        [
            piece(t0, t0 + 10, UNCATEGORIZED, Kind::Uncategorized),
            piece(t0 + 10, t0 + 20, AWAY, Kind::Away),
            device_off(t0 + 20, t0 + 30),
            category(t0 + 30, t0 + 40, WORK),
        ]
    );
}

#[test]
fn every_block_of_the_plan_is_a_piece_of_its_own() {
    let t0 = at(21, 11, 0);
    let kinds = [
        BlockKind::Work,
        BlockKind::Fixed("lunch".to_owned()),
        BlockKind::Task("Projects".to_owned()),
        BlockKind::Task("Projects".to_owned()),
        BlockKind::Allowance("Games".to_owned()),
        BlockKind::Free,
    ];
    let blocks: Vec<_> = (0i64..)
        .zip(kinds)
        .map(|(i, kind)| StoredBlock {
            start_at: t0 + i * HOUR,
            end_at: t0 + (i + 1) * HOUR,
            kind,
            notified_at: None,
        })
        .collect();
    let pieces = planned(&blocks);
    let seen: Vec<_> = pieces
        .iter()
        .map(|piece| (piece.name.as_str(), piece.kind))
        .collect();
    assert_eq!(
        seen,
        [
            ("Work", Kind::Plain),
            ("Lunch", Kind::Plain),
            ("Projects", Kind::Category),
            ("Projects", Kind::Category),
            ("Games", Kind::Category),
            ("Free", Kind::Plain),
        ]
    );
    assert_eq!(pieces[2].range, range(t0 + 2 * HOUR, t0 + 3 * HOUR));
}

#[test]
fn categories_have_the_colour_of_the_config_and_device_off_is_hatched() {
    let look = |name, kind| look(&piece(0, 1, name, kind), &colors());
    assert_eq!(
        look("Projects", Kind::Category),
        Look::Filled(Color32::from_rgb(0x4E, 0x79, 0xA7))
    );
    assert_eq!(look(WORK, Kind::Category), Look::Filled(NO_COLOR));
    // A meal that happens to have the name of a category.
    assert_eq!(look("Projects", Kind::Plain), Look::Filled(NO_COLOR));
    assert_eq!(look(DEVICE_OFF, Kind::DeviceOff), Look::Hatched);
}

#[test]
fn work_uncategorized_and_away_have_different_greys() {
    let work = look(&category(0, 1, WORK), &colors());
    let unknown = look(&piece(0, 1, UNCATEGORIZED, Kind::Uncategorized), &colors());
    let away = look(&piece(0, 1, AWAY, Kind::Away), &colors());
    assert_ne!(work, unknown);
    assert_ne!(work, away);
    assert_ne!(unknown, away);
}

#[test]
fn a_moment_has_its_place_on_the_bar() {
    let hours = range(at(21, 9, 0), at(21, 19, 0));
    let bar = Rangef::new(50.0, 250.0);
    for (at, x) in [
        (at(21, 9, 0), 50.0),
        (at(21, 14, 0), 150.0),
        (at(21, 19, 0), 250.0),
        // Outside.
        (at(21, 8, 0), 50.0),
        (at(21, 23, 0), 250.0),
    ] {
        assert_eq!(x_of(at, hours, bar), x);
    }
    assert_eq!(moment_at(50.0, hours, bar), at(21, 9, 0));
    assert_eq!(moment_at(150.0, hours, bar), at(21, 14, 0));
}

fn labels(range: Range, width: f32) -> Vec<String> {
    hour_labels(range, &tz(), width, 30.0)
        .into_iter()
        .map(|(_, text)| text)
        .collect()
}

#[test]
fn a_wide_bar_names_every_hour_and_a_narrow_one_fewer() {
    let hours = range(at(21, 21, 0), at(22, 1, 0));
    assert_eq!(
        labels(hours, 1000.0),
        ["21:00", "22:00", "23:00", "00:00", "01:00"]
    );
    assert_eq!(labels(hours, 100.0), ["22:00", "00:00"]);
    assert_eq!(
        labels(day(), 250.0),
        [
            "04:00", "08:00", "12:00", "16:00", "20:00", "00:00", "04:00"
        ]
    );
}

#[test]
fn hours_are_named_where_they_are_full() {
    let hours = range(at(21, 4, 30), at(21, 6, 30));
    assert_eq!(
        hour_labels(hours, &tz(), 1000.0, 30.0),
        [
            (at(21, 5, 0), "05:00".to_owned()),
            (at(21, 6, 0), "06:00".to_owned()),
        ]
    );
}

#[test]
fn hours_never_overlap_also_when_the_clocks_change() {
    for (tz, month, day) in [(spring(), 3, 27), (autumn(), 10, 30)] {
        let date = NaiveDate::from_ymd_opt(2027, month, day).unwrap();
        let range = whole_day(date, &tz, boundary()).unwrap();
        for width in [1.0, 40.0, 150.0, 300.0, 500.0, 900.0, 2000.0] {
            let bar = Rangef::new(0.0, width);
            let places: Vec<_> = hour_labels(range, &tz, width, 30.0)
                .into_iter()
                .map(|(at, _)| x_of(at, range, bar))
                .collect();
            assert!(!places.is_empty(), "{width}");
            assert!(
                places.windows(2).all(|two| two[1] - two[0] >= 30.0),
                "{width}: {places:?}"
            );
        }
    }
}

#[test]
fn the_piece_under_the_mouse_says_what_it_is_and_when() {
    let pieces = [
        category(at(21, 18, 15), at(21, 20, 0), "Projects"),
        device_off(at(21, 20, 0), at(21, 20, 30)),
    ];
    let text = |at| hover_text(&pieces, at, &tz());
    assert_eq!(text(at(21, 18, 15)).unwrap(), "Projects, 18:15–20:00");
    assert_eq!(text(at(21, 20, 0)).unwrap(), "Device off, 20:00–20:30");
    assert_eq!(text(at(21, 18, 15) - MINUTE), None);
    assert_eq!(text(at(21, 20, 30)), None);
}

#[test]
fn the_timeline_reads_only_its_own_day() {
    let mut db = Db::open_in_memory().unwrap();
    let mut next = active(at(22, 9, 0), at(22, 10, 0), "Games");
    next.logical_date = date(22);
    db.save_spans(&[active(at(21, 9, 0), at(21, 10, 0), "Projects"), next])
        .unwrap();
    assert_eq!(
        Timeline::read(&db, date(21), &tz(), boundary()).unwrap(),
        Timeline {
            day: day(),
            actual: vec![category(at(21, 9, 0), at(21, 10, 0), "Projects")],
        }
    );
}
