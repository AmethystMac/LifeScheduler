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
#[path = "tests/timeline.rs"]
mod tests;
