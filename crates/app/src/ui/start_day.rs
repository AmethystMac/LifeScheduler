//! The page that starts the day: what kind of day it is and the order of the categories.

use std::path::PathBuf;

use anyhow::Context as _;
use chrono::{NaiveDate, TimeZone};
use eframe::egui;
use lifescheduler_core::day::{DayType, is_evening, suggest_day_type};
use lifescheduler_core::time::{ClockTime, local_clock_time, logical_date};
use lifescheduler_storage::{Command, Db};
use tracing::warn;

use super::category_order::CategoryOrder;
use super::request::{Request, Words};
use super::today::day_type_name;
use super::{SECTION_GAP, opened};

const WORDS: Words = Words {
    waiting: "Starting…",
    slow: "LifeScheduler isn't running in the tray. Your day starts as soon as you open it.",
    failed: "The day was not started",
};

/// A kind of day the user can start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Choice {
    day_type: DayType,
    /// For a workday: the evening begins right away.
    work_done: bool,
}

impl Choice {
    /// The evening of a workday, for example after a day at the office.
    const WORK_DONE: Self = Self {
        day_type: DayType::Workday,
        work_done: true,
    };

    const fn new(day_type: DayType) -> Self {
        Self {
            day_type,
            work_done: false,
        }
    }
}

/// The content of the page and what the user has chosen on it.
pub struct StartDayView<Tz> {
    db_file: PathBuf,
    /// `None` until the database could be opened.
    db: Option<Db>,
    tz: Tz,
    boundary: ClockTime,
    /// From this time on, nobody is still working.
    work_end_latest: ClockTime,
    /// The day the choices are for.
    date: Option<NaiveDate>,
    started: bool,
    /// What can be chosen at this time of the day.
    choices: Vec<Choice>,
    suggested: Option<Choice>,
    /// What the user chose instead of leaving it to the suggestion.
    picked: Option<Choice>,
    order: CategoryOrder,
    request: Request,
    /// Why the day can't be read.
    read_problem: Option<String>,
}

impl<Tz: TimeZone> StartDayView<Tz> {
    /// Starts the days in `db_file`, which change at `boundary` local time. Workdays end at
    /// `work_end_latest` at the latest. `config_order` lists the categories to put in order,
    /// highest priority first.
    pub fn new(
        db_file: PathBuf,
        tz: Tz,
        boundary: ClockTime,
        work_end_latest: ClockTime,
        config_order: Vec<String>,
    ) -> Self {
        Self {
            db_file,
            db: None,
            tz,
            boundary,
            work_end_latest,
            date: None,
            started: false,
            choices: Vec::new(),
            suggested: None,
            picked: None,
            order: CategoryOrder::new(config_order),
            request: Request::new(WORDS),
            read_problem: None,
        }
    }

    /// Whether today has already been started.
    pub fn is_started(&self) -> bool {
        self.started
    }

    /// Whether the tray app should answer any moment, so that it is worth refreshing often.
    pub fn is_answer_due(&self) -> bool {
        self.request.is_answer_due()
    }

    /// Reads the day again and what has become of a start that was sent. A new day forgets what the
    /// user has chosen for the old one.
    pub fn refresh(&mut self, now: i64) {
        let result = self.read(now).map_err(|e| format!("{e:#}"));
        let problem = result.err();
        if let Some(problem) = &problem
            && self.read_problem.as_ref() != Some(problem)
        {
            // Once per problem: this runs every few seconds.
            warn!("could not read whether the day is started: {problem}");
        }
        self.read_problem = problem;
    }

    fn read(&mut self, now: i64) -> anyhow::Result<()> {
        let out_of_range = "the PC's clock is out of range";
        let date = logical_date(now, &self.tz, self.boundary).context(out_of_range)?;
        let local_time = local_clock_time(now, &self.tz).context(out_of_range)?;
        if self.date != Some(date) {
            self.date = Some(date);
            self.started = false;
            self.picked = None;
            self.order.reset();
            self.request.forget_problem();
        }
        self.offer(date, local_time);

        let db = opened(&mut self.db, &self.db_file)?;
        self.request.refresh(db, now)?;
        self.started = db.day_on(date).context("reading the day")?.is_some();
        Ok(())
    }

    /// Finds out what can be chosen at `local_time` and what is the most likely.
    fn offer(&mut self, date: NaiveDate, local_time: ClockTime) {
        let is_evening = is_evening(local_time, self.boundary);
        let is_late = local_time.minutes_into_day(self.boundary)
            >= self.work_end_latest.minutes_into_day(self.boundary);
        let mut workdays = vec![Choice::new(DayType::Workday)];
        if is_evening {
            workdays.insert(0, Choice::WORK_DONE);
            workdays.truncate(if is_late { 1 } else { 2 });
        }
        let day_type = suggest_day_type(date);
        self.suggested = match day_type {
            DayType::Workday => workdays.first().copied(),
            _ => Some(Choice::new(day_type)),
        };
        self.choices = workdays;
        self.choices
            .extend([DayType::Weekend, DayType::DayOff].map(Choice::new));
    }

    /// What the user has chosen, or else what is suggested.
    fn selected(&self) -> Option<Choice> {
        self.picked
            .filter(|picked| self.choices.contains(picked))
            .or(self.suggested)
    }

    /// Asks the tray app to start the day as chosen.
    fn start(&mut self, choice: Choice, now: i64) {
        let command = Command::StartDay {
            day_type: choice.day_type,
            // An unchanged order is left to the config, so that later changes there still count.
            priority: self.order.changed(),
            work_done: choice.work_done,
        };
        self.request.send(&self.db_file, now, &command);
    }

    /// Draws the page. `now` is the time of a click on it.
    pub fn draw(&mut self, ui: &mut egui::Ui, now: i64) {
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                // What was sent can't be changed any more.
                ui.add_enabled_ui(!self.request.is_waiting(), |ui| {
                    self.draw_choices(ui);
                    if !self.order.is_empty() {
                        ui.add_space(SECTION_GAP);
                        self.order.draw(ui, "What comes first today?");
                    }
                    ui.add_space(SECTION_GAP);
                    let selected = self.selected();
                    let button = egui::Button::new("Start day");
                    if ui.add_enabled(selected.is_some(), button).clicked()
                        && let Some(choice) = selected
                    {
                        self.start(choice, now);
                    }
                });
                let message = self.request.message().or(self.read_problem.as_deref());
                if let Some(message) = message {
                    ui.label(message);
                }
            });
    }

    fn draw_choices(&mut self, ui: &mut egui::Ui) {
        ui.strong("What kind of day is it?");
        let selected = self.selected();
        for &choice in &self.choices {
            if ui
                .radio(selected == Some(choice), self.name(choice))
                .clicked()
            {
                self.picked = Some(choice);
            }
        }
    }

    fn name(&self, choice: Choice) -> &'static str {
        match choice.day_type {
            DayType::Workday if choice.work_done => "Workday, work is done",
            DayType::Workday if self.choices.contains(&Choice::WORK_DONE) => {
                "Workday, still working"
            }
            day_type => day_type_name(day_type),
        }
    }
}

#[cfg(test)]
#[path = "tests/start_day.rs"]
mod tests;
