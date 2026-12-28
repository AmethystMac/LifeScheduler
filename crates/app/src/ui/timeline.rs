//! The day as a coloured bar: what was planned above what really happened.

use anyhow::Context as _;
use chrono::{NaiveDate, TimeZone};
use eframe::egui;
use lifescheduler_core::activity::ActivityState;
use lifescheduler_core::classify::UNCATEGORIZED;
use lifescheduler_core::planner::BlockKind;
use lifescheduler_core::spans::Span;
use lifescheduler_core::time::{ClockTime, local_clock_time, logical_day_start};
use lifescheduler_storage::{Db, StoredBlock, StoredPlan};

use super::SECTION_GAP;
use super::plan_list::{CategoryColors, NO_COLOR};
use super::today::time_text;

const HOUR: i64 = 60 * 60;

/// The height of a row, in points.
const ROW: f32 = 18.0;
/// Space between the rows, and between them and what is written next to them, in points.
const GAP: f32 = 4.0;
/// Between two planned blocks, which may both be grey, in points.
const BLOCK_GAP: f32 = 1.0;
/// Between the lines of time with the PC off, in points.
const HATCH_STEP: f32 = 5.0;
/// Every how many hours one may be written under the bar.
const LABEL_STEPS: [u16; 6] = [1, 2, 3, 4, 6, 12];
/// Between two hours under the bar, in points.
const LABEL_GAP: f32 = 6.0;

const UNCATEGORIZED_COLOR: egui::Color32 = egui::Color32::LIGHT_GRAY;
/// How much of the grey is left for time away from the PC.
const AWAY_COLOR: f32 = 0.2;

/// From when up to, not including, when, in UTC Unix seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Range {
    from: i64,
    until: i64,
}

/// What a piece of the bar stands for, as far as that decides how it looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Has the colour of the category with its name.
    Category,
    /// Planned time without a category: Work, meals and Free.
    Plain,
    Uncategorized,
    Away,
    DeviceOff,
}

/// A stretch of the bar that looks the same all over.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Piece {
    range: Range,
    name: String,
    kind: Kind,
}

/// How a piece is painted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Look {
    Filled(egui::Color32),
    Hatched,
}

/// What really happened on one logical day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Timeline {
    /// The whole logical day.
    day: Range,
    actual: Vec<Piece>,
}

impl Timeline {
    /// Reads what was tracked on `date`.
    pub fn read<Tz: TimeZone>(
        db: &Db,
        date: NaiveDate,
        tz: &Tz,
        boundary: ClockTime,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            day: whole_day(date, tz, boundary).context("the PC's clock is out of range")?,
            actual: actual(&db.spans_on(date).context("reading today's timeline")?),
        })
    }

    /// Draws the bar as it looks at `now`, or nothing on a day without anything to show.
    /// `whole_day` is what the switch above the bar is set to.
    pub fn draw<Tz: TimeZone>(
        &self,
        ui: &mut egui::Ui,
        plan: Option<&StoredPlan>,
        now: i64,
        tz: &Tz,
        colors: &CategoryColors,
        whole_day: &mut bool,
    ) {
        let planned = plan.map_or(Vec::new(), |plan| planned(&plan.blocks));
        let Some(used) = used_part(self.day, &planned, &self.actual, now, tz) else {
            return;
        };
        ui.add_space(SECTION_GAP);
        ui.horizontal(|ui| {
            ui.strong("Timeline");
            ui.checkbox(whole_day, "Whole day");
        });
        let range = if *whole_day { self.day } else { used };
        draw_bar(ui, [&planned, &self.actual], range, now, tz, colors);
    }
}

/// The logical day `date`, which is an hour shorter or longer when the clocks change.
fn whole_day<Tz: TimeZone>(date: NaiveDate, tz: &Tz, boundary: ClockTime) -> Option<Range> {
    Some(Range {
        from: logical_day_start(date, tz, boundary)?,
        until: logical_day_start(date.succ_opt()?, tz, boundary)?,
    })
}

/// The part of `day` in which something is planned or was done, in full local hours. Goes on until
/// `now` at least. `None` if there is nothing.
fn used_part<Tz: TimeZone>(
    day: Range,
    planned: &[Piece],
    actual: &[Piece],
    now: i64,
    tz: &Tz,
) -> Option<Range> {
    let used = || {
        let pieces = planned.iter().chain(actual);
        pieces.filter(|piece| piece.kind != Kind::DeviceOff)
    };
    let from = used().map(|piece| piece.range.from).min()?;
    let until = used().map(|piece| piece.range.until).max()?.max(now);
    let from = full_hour_until(from, tz).max(day.from);
    // At least an hour, also in the first second.
    let until = full_hour_from(until.max(from + 1), tz).min(day.until);
    Some(Range { from, until })
}

/// The last full local hour that is not after `at`.
fn full_hour_until<Tz: TimeZone>(at: i64, tz: &Tz) -> i64 {
    let minutes = local_clock_time(at, tz).map_or(0, |time| i64::from(time.minutes() % 60));
    at - minutes * 60 - at.rem_euclid(60)
}

/// The first full local hour that is not before `at`.
fn full_hour_from<Tz: TimeZone>(at: i64, tz: &Tz) -> i64 {
    let hour = full_hour_until(at, tz);
    if hour < at { hour + HOUR } else { hour }
}

fn planned(blocks: &[StoredBlock]) -> Vec<Piece> {
    let piece = |block: &StoredBlock| Piece {
        range: Range {
            from: block.start_at,
            until: block.end_at,
        },
        name: block.kind.label(),
        kind: match block.kind {
            BlockKind::Task(_) | BlockKind::Allowance(_) => Kind::Category,
            BlockKind::Fixed(_) | BlockKind::Work | BlockKind::Free => Kind::Plain,
        },
    };
    blocks.iter().map(piece).collect()
}

/// Joins neighbours that look the same: a day has thousands of spans, one per window.
fn actual(spans: &[Span]) -> Vec<Piece> {
    let mut pieces: Vec<Piece> = Vec::new();
    for span in spans {
        let kind = match span.state {
            ActivityState::DeviceOff => Kind::DeviceOff,
            ActivityState::Away => Kind::Away,
            _ if span.category == UNCATEGORIZED => Kind::Uncategorized,
            _ => Kind::Category,
        };
        if let Some(last) = pieces.last_mut()
            && last.range.until == span.start_at
            && last.kind == kind
            && last.name == span.category
        {
            last.range.until = span.end_at;
            continue;
        }
        pieces.push(Piece {
            range: Range {
                from: span.start_at,
                until: span.end_at,
            },
            name: span.category.clone(),
            kind,
        });
    }
    pieces
}

fn look(piece: &Piece, colors: &CategoryColors) -> Look {
    match piece.kind {
        Kind::Category => Look::Filled(colors.of(&piece.name)),
        Kind::Plain => Look::Filled(NO_COLOR),
        Kind::Uncategorized => Look::Filled(UNCATEGORIZED_COLOR),
        Kind::Away => Look::Filled(NO_COLOR.gamma_multiply(AWAY_COLOR)),
        Kind::DeviceOff => Look::Hatched,
    }
}

/// Where `at` is on a bar that shows `range`; its nearest end if it is outside.
fn x_of(at: i64, range: Range, bar: egui::Rangef) -> f32 {
    let part = (at - range.from) as f32 / (range.until - range.from) as f32;
    bar.min + part.clamp(0.0, 1.0) * bar.span()
}

/// The moment at `x`: the inverse of [`x_of`].
fn moment_at(x: f32, range: Range, bar: egui::Rangef) -> i64 {
    let part = (x - bar.min) / bar.span();
    range.from + (part * (range.until - range.from) as f32) as i64
}

/// The local hours to write under a bar of `width`, when each needs `label_width`.
fn hour_labels<Tz: TimeZone>(
    range: Range,
    tz: &Tz,
    width: f32,
    label_width: f32,
) -> Vec<(i64, String)> {
    let bar = egui::Rangef::new(0.0, width);
    let distance = label_width + LABEL_GAP;
    let hour_width = width * HOUR as f32 / (range.until - range.from) as f32;
    let [.., widest] = LABEL_STEPS;
    let step = LABEL_STEPS
        .into_iter()
        .find(|&step| f32::from(step) * hour_width >= distance)
        .unwrap_or(widest);

    let mut labels: Vec<(i64, String)> = Vec::new();
    let mut at = full_hour_from(range.from, tz);
    while at <= range.until {
        // Clocks that are set back show an hour twice, and that is less than a step apart.
        let is_free = labels
            .last()
            .is_none_or(|(last, _)| x_of(at, range, bar) - x_of(*last, range, bar) >= distance);
        if let Some(time) = local_clock_time(at, tz)
            && (time.minutes() / 60).is_multiple_of(step)
            && is_free
        {
            labels.push((at, time.to_string()));
        }
        at += HOUR;
    }
    labels
}

/// What to say about the piece at a moment, if there is one.
fn hover_text<Tz: TimeZone>(pieces: &[Piece], at: i64, tz: &Tz) -> Option<String> {
    let piece = pieces
        .iter()
        .find(|piece| (piece.range.from..piece.range.until).contains(&at))?;
    let Range { from, until } = piece.range;
    let (from, until) = (time_text(from, tz), time_text(until, tz));
    Some(format!("{}, {from}–{until}", piece.name))
}

/// Draws the rows with what is planned and what was done, and the hours under them.
fn draw_bar<Tz: TimeZone>(
    ui: &mut egui::Ui,
    [planned, actual]: [&[Piece]; 2],
    range: Range,
    now: i64,
    tz: &Tz,
    colors: &CategoryColors,
) {
    let font = egui::TextStyle::Small.resolve(ui.style());
    let color = ui.visuals().text_color();
    let painter = ui.painter().clone();
    let text = |text: String| painter.layout_no_wrap(text, font.clone(), color);
    let names = ["Planned", "Actual"].map(|name| text(name.to_owned()));
    let hour_size = text("00:00".to_owned()).size();

    let size = egui::vec2(
        ui.available_width(),
        2.0 * (ROW + GAP) + hour_size.y.max(names[0].size().y),
    );
    let (area, response) = ui.allocate_exact_size(size, egui::Sense::hover());
    let left = area.left() + names[0].size().x.max(names[1].size().x) + GAP;
    // Leaves room for half of the last hour.
    let right = (area.right() - hour_size.x / 2.0).max(left + 1.0);
    let bar = egui::Rangef::new(left, right);
    let row = |nth: f32| {
        let top = area.top() + nth * (ROW + GAP);
        egui::Rect::from_x_y_ranges(bar, top..=top + ROW)
    };
    let rows = [(row(0.0), planned, BLOCK_GAP), (row(1.0), actual, 0.0)];

    for ((row, pieces, gap), name) in rows.into_iter().zip(names) {
        let middle = row.center().y - name.size().y / 2.0;
        painter.galley(egui::pos2(area.left(), middle), name, color);
        painter.rect_filled(row, 0.0, ui.visuals().extreme_bg_color);
        for piece in pieces {
            let mut place = row;
            place.min.x = x_of(piece.range.from, range, bar);
            place.max.x = x_of(piece.range.until, range, bar);
            if place.width() > 2.0 * gap {
                place.max.x -= gap;
            }
            if place.width() > 0.0 {
                draw_piece(&painter, place, look(piece, colors));
            }
        }
    }

    let bottom = rows[1].0.bottom();
    let stroke = egui::Stroke::new(1.5, ui.visuals().strong_text_color());
    painter.vline(x_of(now, range, bar), area.top()..=bottom, stroke);
    for (at, hour) in hour_labels(range, tz, bar.span(), hour_size.x) {
        let hour = text(hour);
        let x = x_of(at, range, bar) - hour.size().x / 2.0;
        painter.galley(egui::pos2(x, bottom + GAP), hour, color);
    }

    let hovered = response.hover_pos().and_then(|mouse| {
        let (_, pieces, _) = rows.into_iter().find(|(row, ..)| row.contains(mouse))?;
        hover_text(pieces, moment_at(mouse.x, range, bar), tz)
    });
    if let Some(text) = hovered {
        response.on_hover_text_at_pointer(text);
    }
}

fn draw_piece(painter: &egui::Painter, place: egui::Rect, look: Look) {
    match look {
        Look::Filled(color) => {
            painter.rect_filled(place, 0.0, color);
        }
        Look::Hatched => {
            let painter = painter.with_clip_rect(place.intersect(painter.clip_rect()));
            let stroke = egui::Stroke::new(1.0, NO_COLOR);
            let mut x = place.left() - place.height();
            while x < place.right() {
                let ends = [
                    egui::pos2(x, place.bottom()),
                    egui::pos2(x + place.height(), place.top()),
                ];
                painter.line_segment(ends, stroke);
                x += HATCH_STEP;
            }
        }
    }
}

#[cfg(test)]
mod tests {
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

        fn offset_from_local_datetime(
            &self,
            local: &NaiveDateTime,
        ) -> MappedLocalTime<FixedOffset> {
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
}
