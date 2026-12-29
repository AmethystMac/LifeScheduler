//! The Today page: the state of the day, its timeline, its plan and the time per category so far.

use std::path::PathBuf;

use anyhow::Context as _;
use chrono::{NaiveDate, TimeZone};
use eframe::egui;
use lifescheduler_core::day::DayType;
use lifescheduler_core::time::{ClockTime, local_clock_time, logical_date};
use lifescheduler_storage::{Db, StoredDay, StoredPlan};
use tracing::warn;

use super::plan_list::{self, CategoryColors};
use super::time_list::TimeSoFar;
use super::timeline::Timeline;
use super::{SECTION_GAP, opened};

/// What the database knows about one logical day.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Today {
    date: NaiveDate,
    /// When this was read.
    now: i64,
    /// `None` until the user starts the day.
    day: Option<StoredDay>,
    /// The newest one, or `None` until there is one.
    plan: Option<StoredPlan>,
    timeline: Timeline,
    time: TimeSoFar,
}

impl Today {
    /// Reads the logical day that `now` belongs to.
    fn read<Tz: TimeZone>(db: &Db, now: i64, tz: &Tz, boundary: ClockTime) -> anyhow::Result<Self> {
        let date = logical_date(now, tz, boundary).context("the PC's clock is out of range")?;
        Ok(Self {
            date,
            now,
            day: db.day_on(date).context("reading the day")?,
            plan: db.latest_plan(date).context("reading the plan")?,
            timeline: Timeline::read(db, date, tz, boundary)?,
            time: TimeSoFar::read(db, date)?,
        })
    }

    /// Draws the day with local times. `whole_day` is the switch of the timeline.
    fn draw<Tz: TimeZone>(
        &self,
        ui: &mut egui::Ui,
        tz: &Tz,
        colors: &CategoryColors,
        whole_day: &mut bool,
    ) {
        ui.label(self.date.format("%A, %-d %B %Y").to_string());
        ui.label(match &self.day {
            None => "Day not started".to_owned(),
            Some(day) => day_text(day, tz),
        });
        let plan = self.plan.as_ref();
        self.timeline
            .draw(ui, plan, self.now, tz, colors, whole_day);
        ui.add_space(SECTION_GAP);
        if self.day.is_some() {
            ui.strong("Plan");
            match plan {
                Some(plan) => plan_list::draw(ui, plan, self.now, tz, colors),
                None => {
                    ui.label("No plan yet");
                }
            }
            ui.add_space(SECTION_GAP);
            ui.strong("Time so far");
        }
        self.time.draw(ui);
    }
}

/// What the user calls this kind of day.
pub fn day_type_name(day_type: DayType) -> &'static str {
    match day_type {
        DayType::Workday => "Workday",
        DayType::Weekend => "Weekend",
        DayType::DayOff => "Day off",
    }
}

fn day_text<Tz: TimeZone>(day: &StoredDay, tz: &Tz) -> String {
    let day_type = day_type_name(day.day_type);
    let mut text = format!("{day_type}, started {}", time_text(day.started_at, tz));
    if let Some(ended_at) = day.work_ended_at {
        text += &if ended_at > day.started_at {
            format!(", workday ended {}", time_text(ended_at, tz))
        } else {
            " after work".to_owned()
        };
    }
    text
}

pub fn time_text<Tz: TimeZone>(at: i64, tz: &Tz) -> String {
    local_clock_time(at, tz).map_or("at an unknown time".to_owned(), |time| time.to_string())
}

pub fn duration_text(seconds: i64) -> String {
    let minutes = seconds / 60;
    match (minutes / 60, minutes % 60) {
        (0, 0) => "under 1 min".to_owned(),
        (0, minutes) => format!("{minutes} min"),
        (hours, minutes) => format!("{hours} h {minutes:02} min"),
    }
}

/// The content of the window, read from the database again and again.
pub struct TodayView<Tz> {
    db_file: PathBuf,
    /// `None` until the database could be opened.
    db: Option<Db>,
    tz: Tz,
    boundary: ClockTime,
    colors: CategoryColors,
    /// The day to show (`None` until the first read), or why there is none.
    content: Result<Option<Today>, String>,
}

impl<Tz: TimeZone> TodayView<Tz> {
    /// Shows the days in `db_file`, which change at `boundary` local time.
    pub fn new(db_file: PathBuf, tz: Tz, boundary: ClockTime, colors: CategoryColors) -> Self {
        Self {
            db_file,
            db: None,
            tz,
            boundary,
            colors,
            content: Ok(None),
        }
    }

    /// Reads everything again. A problem is shown in the window until a later read works.
    pub fn refresh(&mut self, now: i64) {
        let content = self.read(now).map(Some).map_err(|e| format!("{e:#}"));
        if let Err(problem) = &content
            && self.content != content
        {
            // Once per problem: this runs every few seconds.
            warn!("could not read today: {problem}");
        }
        self.content = content;
    }

    fn read(&mut self, now: i64) -> anyhow::Result<Today> {
        let db = opened(&mut self.db, &self.db_file)?;
        Today::read(db, now, &self.tz, self.boundary)
    }

    /// Draws what the last refresh found. A click on the switch of the timeline changes
    /// `whole_day`.
    pub fn draw(&self, ui: &mut egui::Ui, whole_day: &mut bool) {
        match &self.content {
            Ok(None) => {}
            Ok(Some(today)) => {
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .show(ui, |ui| today.draw(ui, &self.tz, &self.colors, whole_day));
            }
            Err(problem) => {
                ui.label("Can't show today");
                ui.label(problem);
            }
        }
    }
}

#[cfg(test)]
#[path = "tests/today.rs"]
mod tests;
