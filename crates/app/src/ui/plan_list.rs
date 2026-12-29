//! The list of planned blocks: when, what, and which one is going on.

use std::collections::HashMap;

use chrono::TimeZone;
use eframe::egui;
use lifescheduler_core::config::Category;
use lifescheduler_core::planner::BlockKind;
use lifescheduler_storage::{StoredBlock, StoredPlan};

use super::today::{duration_text, time_text};

/// The side of the square with the colour of a block, in points.
const SQUARE: f32 = 10.0;
/// How much of its colour the square of a past block keeps.
const PAST_COLOR: f32 = 0.4;
/// For everything that has no colour in the config.
pub const NO_COLOR: egui::Color32 = egui::Color32::GRAY;

/// The colours of the categories, by name.
pub struct CategoryColors(HashMap<String, egui::Color32>);

impl CategoryColors {
    /// The colours that the config gives to `categories`. Unreadable ones are left out.
    pub fn new(categories: &[Category]) -> Self {
        let color = |category: &Category| {
            let color = egui::Color32::from_hex(&category.color).ok()?;
            Some((category.name.get_ref().clone(), color))
        };
        Self(categories.iter().filter_map(color).collect())
    }

    /// The colour of the category `name`, or [`NO_COLOR`].
    pub fn of(&self, name: &str) -> egui::Color32 {
        self.0.get(name).copied().unwrap_or(NO_COLOR)
    }
}

/// Where a block is, seen from the current time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum When {
    Past,
    Now,
    Later,
}

/// One block as the user sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Row {
    /// From when until when, in local time.
    time: String,
    name: String,
    /// `None` if the name says it all.
    kind: Option<&'static str>,
    color: egui::Color32,
    when: When,
}

fn rows<Tz: TimeZone>(plan: &StoredPlan, now: i64, tz: &Tz, colors: &CategoryColors) -> Vec<Row> {
    let row = |block: &StoredBlock| {
        let (kind, color) = match &block.kind {
            BlockKind::Task(name) => (Some("task"), colors.of(name)),
            BlockKind::Allowance(name) => (Some("allowance"), colors.of(name)),
            BlockKind::Fixed(_) => (Some("fixed"), NO_COLOR),
            BlockKind::Work | BlockKind::Free => (None, NO_COLOR),
        };
        let (from, until) = (time_text(block.start_at, tz), time_text(block.end_at, tz));
        Row {
            time: format!("{from}–{until}"),
            name: block.kind.label(),
            kind,
            color,
            when: if block.end_at <= now {
                When::Past
            } else if block.start_at <= now {
                When::Now
            } else {
                When::Later
            },
        }
    };
    plan.blocks.iter().map(row).collect()
}

/// Draws the plan as it looks at `now`.
pub fn draw<Tz: TimeZone>(
    ui: &mut egui::Ui,
    plan: &StoredPlan,
    now: i64,
    tz: &Tz,
    colors: &CategoryColors,
) {
    let rows = rows(plan, now, tz, colors);
    if rows.is_empty() && plan.anytime.is_empty() {
        ui.label("Nothing planned");
    }
    let current = rows.iter().position(|row| row.when == When::Now);
    egui::Grid::new("plan")
        .with_row_color(move |row, style| {
            (Some(row) == current).then_some(style.visuals.selection.bg_fill)
        })
        .show(ui, |ui| {
            for row in &rows {
                draw_row(ui, row);
                ui.end_row();
            }
        });
    for task in &plan.anytime {
        let time = duration_text(i64::from(task.minutes) * 60);
        ui.label(format!("Any time: {}, {time}", task.category));
    }
}

fn draw_row(ui: &mut egui::Ui, row: &Row) {
    let text = |text: &str| {
        let text = egui::RichText::new(text);
        match row.when {
            When::Past => text.weak(),
            When::Now => text.strong(),
            When::Later => text,
        }
    };
    ui.label(text(&row.time));
    ui.horizontal(|ui| {
        let (area, _) = ui.allocate_exact_size(egui::Vec2::splat(SQUARE), egui::Sense::hover());
        let color = match row.when {
            When::Past => row.color.gamma_multiply(PAST_COLOR),
            When::Now | When::Later => row.color,
        };
        ui.painter().rect_filled(area, 2.0, color);
        ui.label(text(&row.name));
    });
    ui.label(text(row.kind.unwrap_or_default()));
    if row.when == When::Now {
        ui.label(text("now"));
    }
}

#[cfg(test)]
#[path = "tests/plan_list.rs"]
mod tests;
