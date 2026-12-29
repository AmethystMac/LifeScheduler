//! The page that ends the workday: what the user has got done so far today and the order of the
//! categories for the evening.

use std::path::PathBuf;

use anyhow::Context as _;
use chrono::{NaiveDate, TimeZone};
use eframe::egui;
use lifescheduler_core::day::DayType;
use lifescheduler_core::time::{ClockTime, logical_date};
use lifescheduler_storage::{CategoryTotal, Command, Db};
use tracing::warn;

use super::category_order::CategoryOrder;
use super::request::{Request, Words};
use super::today::duration_text;
use super::{SECTION_GAP, opened};

const WORDS: Words = Words {
    waiting: "Ending your workday…",
    slow: "LifeScheduler isn't running in the tray. Your click counts as soon as you open it.",
    failed: "The workday was not ended",
};

/// The content of the page and what the user has chosen on it.
pub struct EndWorkdayView<Tz> {
    db_file: PathBuf,
    /// `None` until the database could be opened.
    db: Option<Db>,
    tz: Tz,
    boundary: ClockTime,
    /// The planned categories in the config's order.
    config_order: Vec<String>,
    /// The day that was read last.
    date: Option<NaiveDate>,
    running: bool,
    /// Time per planned category so far today, longest first.
    done: Vec<CategoryTotal>,
    order: CategoryOrder,
    request: Request,
    /// Why the day can't be read.
    read_problem: Option<String>,
}

impl<Tz: TimeZone> EndWorkdayView<Tz> {
    /// Ends the workdays in `db_file`, where the days change at `boundary` local time.
    /// `config_order` lists the categories that are planned, highest priority first.
    pub fn new(db_file: PathBuf, tz: Tz, boundary: ClockTime, config_order: Vec<String>) -> Self {
        Self {
            db_file,
            db: None,
            tz,
            boundary,
            order: CategoryOrder::new(config_order.clone()),
            config_order,
            date: None,
            running: false,
            done: Vec::new(),
            request: Request::new(WORDS),
            read_problem: None,
        }
    }

    /// Whether today is a workday that has been started and not ended.
    pub fn is_workday_running(&self) -> bool {
        self.running
    }

    /// Whether the tray app should answer any moment, so that it is worth refreshing often.
    pub fn is_answer_due(&self) -> bool {
        self.request.is_answer_due()
    }

    /// Reads the day again and what has become of an end that was sent. A new day forgets what the
    /// user has changed on the old one.
    pub fn refresh(&mut self, now: i64) {
        let result = self.read(now).map_err(|e| format!("{e:#}"));
        // Nobody knows whether there is anything to end.
        self.running &= result.is_ok();
        let problem = result.err();
        if let Some(problem) = &problem
            && self.read_problem.as_ref() != Some(problem)
        {
            // Once per problem: this runs every few seconds.
            warn!("could not read whether a workday is going on: {problem}");
        }
        self.read_problem = problem;
    }

    fn read(&mut self, now: i64) -> anyhow::Result<()> {
        let date =
            logical_date(now, &self.tz, self.boundary).context("the PC's clock is out of range")?;
        if self.date != Some(date) {
            self.date = Some(date);
            self.order.reset();
            self.request.forget_problem();
        }
        let db = opened(&mut self.db, &self.db_file)?;
        self.request.refresh(db, now)?;
        let day = db.day_on(date).context("reading the day")?;
        self.running = day
            .as_ref()
            .is_some_and(|day| day.day_type == DayType::Workday && day.work_ended_at.is_none());
        let priority = day.and_then(|day| day.priority).unwrap_or_default();
        self.order
            .use_default(order_today(&priority, &self.config_order));
        self.done = db.category_totals(date).context("reading today's time")?;
        self.done
            .retain(|total| self.config_order.contains(&total.category));
        Ok(())
    }

    /// Draws the page. `now` is the time of a click on it.
    pub fn draw(&mut self, ui: &mut egui::Ui, now: i64) {
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                ui.strong("What you have done today");
                if self.done.is_empty() {
                    ui.label("Nothing yet");
                }
                for total in &self.done {
                    let time = duration_text(total.seconds);
                    ui.label(format!("{}: {time}", total.category));
                }
                // What was sent can't be changed any more.
                ui.add_enabled_ui(!self.request.is_waiting(), |ui| {
                    if !self.order.is_empty() {
                        ui.add_space(SECTION_GAP);
                        self.order.draw(ui, "What comes first this evening?");
                    }
                    ui.add_space(SECTION_GAP);
                    if ui.button("End workday").clicked() {
                        let command = Command::EndWorkday {
                            priority: self.order.changed(),
                        };
                        self.request.send(&self.db_file, now, &command);
                    }
                });
                if let Some(message) = self.request.message() {
                    ui.label(message);
                }
            });
    }
}

/// The planned categories in the order of the day: first the ones in `priority`, then the rest in
/// the config's order. The config may have changed since the day was started.
fn order_today(priority: &[String], config_order: &[String]) -> Vec<String> {
    let listed = priority.iter().filter(|name| config_order.contains(name));
    let rest = config_order.iter().filter(|name| !priority.contains(name));
    listed.chain(rest).cloned().collect()
}

#[cfg(test)]
#[path = "tests/end_workday.rs"]
mod tests;
