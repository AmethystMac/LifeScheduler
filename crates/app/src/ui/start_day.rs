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
mod tests {
    use chrono::FixedOffset;
    use lifescheduler_storage::StoredDay;

    use super::super::drawing;
    use super::super::request::SLOW_AFTER;
    use super::*;

    /// UTC+1.
    fn tz() -> FixedOffset {
        FixedOffset::east_opt(3600).unwrap()
    }

    /// Local time on a day in December 2026. The 21st is a Monday.
    fn at(day: u32, hour: u32, minute: u32) -> i64 {
        tz().with_ymd_and_hms(2026, 12, day, hour, minute, 0)
            .unwrap()
            .timestamp()
    }

    fn date(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, day).unwrap()
    }

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|&name| name.to_owned()).collect()
    }

    /// A database file in a folder of its own, removed again afterwards, and the page on it.
    struct Page {
        dir: PathBuf,
        daemon: Option<Db>,
        view: StartDayView<FixedOffset>,
    }

    impl Page {
        fn new(test: &str) -> Self {
            let mut page = Self::without_database(test);
            page.daemon = Some(Db::open(&page.dir.join("data.db")).unwrap());
            page
        }

        fn without_database(test: &str) -> Self {
            let name = format!("lifescheduler-start-day-{test}-{}", std::process::id());
            let dir = std::env::temp_dir().join(name);
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let order = names(&["Projects", "LeetCode", "English"]);
            let boundary = ClockTime::parse("04:00").unwrap();
            let latest = ClockTime::parse("21:00").unwrap();
            let view = StartDayView::new(dir.join("data.db"), tz(), boundary, latest, order);
            Self {
                dir,
                daemon: None,
                view,
            }
        }

        fn daemon(&mut self) -> &mut Db {
            self.daemon.as_mut().unwrap()
        }

        fn texts(&mut self) -> Vec<String> {
            drawing::texts(|ui| self.view.draw(ui, 0))
        }

        fn shows(&mut self, part: &str) -> bool {
            self.texts().iter().any(|text| text.contains(part))
        }

        /// Clicks the `nth` (from 0) `label` at `now`.
        fn click(&mut self, label: &str, nth: usize, now: i64) {
            drawing::click(label, nth, |ui| self.view.draw(ui, now));
        }

        fn start(&mut self, now: i64) {
            self.click("Start day", 0, now);
        }

        /// The categories in the order they are listed.
        fn listed(&mut self) -> Vec<String> {
            let categories = ["Projects", "LeetCode", "English"];
            let mut texts = self.texts();
            texts.retain(|text| categories.contains(&text.as_str()));
            texts
        }

        /// The choice and order that were sent, if exactly one command was.
        fn sent(&mut self) -> Option<(i64, Choice, Option<Vec<String>>)> {
            let pending = self.daemon().pending_commands().unwrap();
            assert!(pending.len() <= 1, "{pending:?}");
            let pending = pending.into_iter().next()?;
            match pending.command.unwrap() {
                Command::StartDay {
                    day_type,
                    priority,
                    work_done,
                } => {
                    let choice = Choice {
                        day_type,
                        work_done,
                    };
                    Some((pending.created_at, choice, priority))
                }
                other => panic!("{other:?}"),
            }
        }
    }

    impl Drop for Page {
        fn drop(&mut self) {
            self.view.db = None;
            self.daemon = None;
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    const WORKDAY: Choice = Choice::new(DayType::Workday);
    const WORK_DONE: Choice = Choice::WORK_DONE;
    const WEEKEND: Choice = Choice::new(DayType::Weekend);
    const DAY_OFF: Choice = Choice::new(DayType::DayOff);

    fn day(day_type: DayType, started_at: i64) -> StoredDay {
        StoredDay {
            day_type,
            priority: None,
            started_at,
            work_ended_at: None,
        }
    }

    #[test]
    fn every_day_type_and_category_is_offered() {
        let mut page = Page::new("offered");
        page.view.refresh(at(21, 9, 0));
        let texts = page.texts();
        for expected in [
            "Workday",
            "Weekend",
            "Day off",
            "Projects",
            "LeetCode",
            "English",
            "Start day",
        ] {
            assert!(texts.iter().any(|text| text == expected), "{expected}");
        }
        assert!(!page.view.is_started());
    }

    #[test]
    fn the_font_has_every_character_on_the_page() {
        let mut page = Page::new("font");
        page.view.refresh(at(21, 9, 0));
        let mut texts = page.texts();
        // These are drawn, not written.
        texts.retain(|text| text != drawing::ARROW_UP && text != drawing::ARROW_DOWN);
        for text in texts {
            assert!(drawing::can_show(&text), "{text:?}");
        }
    }

    #[test]
    fn without_a_choice_the_day_starts_as_suggested_and_follows_the_config() {
        for (test, now, expected) in [
            ("morning", at(21, 10, 0), WORKDAY),
            ("evening", at(21, 18, 30), WORK_DONE),
            ("night", at(22, 2, 0), WORK_DONE),
            ("late", at(21, 21, 30), WORK_DONE),
            ("saturday", at(26, 10, 0), WEEKEND),
        ] {
            let mut page = Page::new(test);
            page.view.refresh(now);
            page.start(now);
            assert_eq!(page.sent(), Some((now, expected, None)), "{test}");
        }
    }

    #[test]
    fn from_18_00_until_the_latest_end_of_work_a_workday_may_still_be_going_on() {
        const PLAIN: [&str; 3] = ["Workday", "Weekend", "Day off"];
        const EVENING: [&str; 4] = [
            "Workday, work is done",
            "Workday, still working",
            "Weekend",
            "Day off",
        ];
        const LATE: [&str; 3] = ["Workday, work is done", "Weekend", "Day off"];
        let mut page = Page::new("choices");
        for (now, expected) in [
            (at(21, 9, 0), &PLAIN[..]),
            (at(21, 17, 59), &PLAIN),
            (at(21, 18, 0), &EVENING),
            (at(21, 20, 59), &EVENING),
            (at(21, 21, 0), &LATE),
            (at(22, 1, 0), &LATE),
            (at(22, 4, 0), &PLAIN),
            (at(26, 19, 0), &EVENING),
        ] {
            page.view.refresh(now);
            let mut texts = page.texts();
            texts.retain(|text| EVENING.contains(&text.as_str()) || text == "Workday");
            assert_eq!(texts, expected, "{now}");
        }
    }

    #[test]
    fn a_workday_in_the_evening_can_still_be_going_on() {
        let mut page = Page::new("still-working");
        let now = at(21, 18, 30);
        page.view.refresh(now);
        page.click("Workday, still working", 0, now);
        page.start(now);
        assert_eq!(page.sent(), Some((now, WORKDAY, None)));
    }

    #[test]
    fn a_workday_chosen_before_18_00_is_still_going_on_after_it_but_not_forever() {
        let mut page = Page::new("chosen-early");
        page.view.refresh(at(21, 17, 59));
        page.click("Workday", 0, at(21, 17, 59));
        page.view.refresh(at(21, 18, 0));
        assert_eq!(page.view.selected(), Some(WORKDAY));
        page.view.refresh(at(21, 21, 0));
        assert_eq!(page.view.selected(), Some(WORK_DONE));
    }

    #[test]
    fn the_suggestion_follows_the_clock_until_the_user_chooses() {
        let mut page = Page::new("follows");
        page.view.refresh(at(21, 17, 59));
        page.view.refresh(at(21, 18, 0));
        page.start(at(21, 18, 0));
        assert_eq!(page.sent().unwrap().1, WORK_DONE);

        let mut page = Page::new("chosen");
        page.view.refresh(at(21, 17, 59));
        page.click("Day off", 0, at(21, 17, 59));
        page.view.refresh(at(21, 18, 0));
        page.start(at(21, 18, 0));
        assert_eq!(page.sent().unwrap().1, DAY_OFF);
    }

    #[test]
    fn the_arrows_move_a_category_and_the_ends_stay_where_they_are() {
        let mut page = Page::new("arrows");
        let now = at(21, 9, 0);
        page.view.refresh(now);
        for (arrow, row, expected) in [
            (drawing::ARROW_DOWN, 0, ["LeetCode", "Projects", "English"]),
            (drawing::ARROW_UP, 2, ["LeetCode", "English", "Projects"]),
            (drawing::ARROW_UP, 0, ["LeetCode", "English", "Projects"]),
            (drawing::ARROW_DOWN, 2, ["LeetCode", "English", "Projects"]),
        ] {
            page.click(arrow, row, now);
            assert_eq!(page.listed(), expected, "{arrow} in row {row}");
        }
        page.start(now);
        let order = names(&["LeetCode", "English", "Projects"]);
        assert_eq!(page.sent(), Some((now, WORKDAY, Some(order))));
    }

    #[test]
    fn an_order_that_is_the_configs_again_is_left_to_the_config() {
        let now = at(21, 9, 0);
        for (test, undo) in [
            ("back", (drawing::ARROW_UP, 1)),
            ("reset", ("Reset order", 0)),
        ] {
            let mut page = Page::new(test);
            page.view.refresh(now);
            page.click(drawing::ARROW_DOWN, 0, now);
            page.click(undo.0, undo.1, now);
            assert_eq!(page.listed(), ["Projects", "LeetCode", "English"]);
            page.start(now);
            assert_eq!(page.sent().unwrap().2, None, "{test}");
        }
    }

    #[test]
    fn the_start_is_sent_once_and_the_page_knows_when_it_is_done() {
        let mut page = Page::new("done");
        let now = at(26, 9, 0);
        page.view.refresh(now);
        assert!(!page.view.is_answer_due());
        page.start(now);
        page.start(now);
        assert!(page.view.is_answer_due());
        assert!(page.shows("Starting"));
        assert!(!page.view.is_started());

        // `sent` also checks that the second click sent nothing.
        assert!(page.sent().is_some());
        let id = page.daemon().pending_commands().unwrap()[0].id;
        page.daemon()
            .complete_command(id, now + 1, date(26), &day(DayType::Weekend, now))
            .unwrap();
        page.view.refresh(now + 1);
        assert!(page.view.is_started());
        assert!(!page.view.is_answer_due());
        assert!(!page.shows("Starting"));
    }

    #[test]
    fn a_refused_start_says_why_and_can_be_tried_again() {
        let mut page = Page::new("refused");
        let now = at(26, 9, 0);
        page.view.refresh(now);
        page.start(now);
        let id = page.daemon().pending_commands().unwrap()[0].id;
        page.daemon()
            .fail_command(id, now + 1, "the disk is full")
            .unwrap();
        page.view.refresh(now + 1);
        assert!(page.shows("the disk is full"));
        page.start(now + 2);
        assert_eq!(page.sent(), Some((now + 2, WEEKEND, None)));
        assert!(!page.shows("the disk is full"));
    }

    #[test]
    fn a_tray_app_that_does_not_answer_is_mentioned() {
        let mut page = Page::new("silent");
        let now = at(26, 9, 0);
        page.view.refresh(now);
        page.start(now);
        page.view.refresh(now + SLOW_AFTER as i64 - 1);
        assert!(!page.shows("isn't running"));
        page.view.refresh(now + SLOW_AFTER as i64);
        assert!(page.shows("isn't running"));
        // It may take hours, so there is no point in asking many times a second.
        assert!(!page.view.is_answer_due());
    }

    #[test]
    fn a_day_started_elsewhere_is_noticed_and_the_next_day_begins_afresh() {
        let mut page = Page::new("next-day");
        let now = at(26, 9, 0);
        page.view.refresh(now);
        page.click("Day off", 0, now);
        page.click(drawing::ARROW_DOWN, 0, now);
        page.daemon()
            .connection()
            .execute(
                "INSERT INTO day (logical_date, day_type, started_at)
                 VALUES ('2026-12-26', 'weekend', ?1)",
                [now],
            )
            .unwrap();
        page.view.refresh(now + 2);
        assert!(page.view.is_started());

        let next = at(27, 4, 0);
        page.view.refresh(next);
        assert!(!page.view.is_started());
        page.start(next);
        assert_eq!(page.sent(), Some((next, WEEKEND, None)));
    }

    #[test]
    fn a_missing_database_is_explained_and_not_created() {
        let mut page = Page::without_database("missing");
        let now = at(26, 9, 0);
        page.view.refresh(now);
        assert!(page.shows("data.db"));
        page.start(now);
        assert!(page.shows("data.db"));
        assert!(!page.view.is_answer_due());
        assert!(!page.dir.join("data.db").exists());
    }

    #[test]
    fn without_categories_only_the_day_type_is_asked_for() {
        let mut page = Page::new("no-categories");
        page.view.order = CategoryOrder::new(Vec::new());
        let now = at(26, 9, 0);
        page.view.refresh(now);
        assert!(!page.shows("Reset order"));
        page.start(now);
        assert_eq!(page.sent(), Some((now, WEEKEND, None)));
    }
}
