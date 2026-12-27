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
mod tests {
    use chrono::FixedOffset;
    use lifescheduler_core::activity::ActivityState;
    use lifescheduler_core::spans::Span;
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
        view: EndWorkdayView<FixedOffset>,
    }

    impl Page {
        /// The page on Monday the 21st, a workday since 10:00 with this order.
        fn new(test: &str, priority: Option<&[&str]>) -> Self {
            let name = format!("lifescheduler-end-workday-{test}-{}", std::process::id());
            let dir = std::env::temp_dir().join(name);
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let file = dir.join("data.db");
            let order = names(&["Projects", "LeetCode", "English"]);
            let boundary = ClockTime::parse("04:00").unwrap();
            let mut page = Self {
                dir,
                daemon: Some(Db::open(&file).unwrap()),
                view: EndWorkdayView::new(file, tz(), boundary, order),
            };
            page.store(21, DayType::Workday, priority, None);
            page
        }

        fn daemon(&mut self) -> &mut Db {
            self.daemon.as_mut().unwrap()
        }

        /// Stores a day that was started at 10:00.
        fn store(
            &mut self,
            day: u32,
            day_type: DayType,
            priority: Option<&[&str]>,
            work_ended_at: Option<i64>,
        ) {
            let id = self.daemon().add_command(0, &Command::Replan).unwrap();
            let stored = StoredDay {
                day_type,
                priority: priority.map(names),
                started_at: at(day, 10, 0),
                work_ended_at,
            };
            self.daemon()
                .complete_command(id, 0, date(day), &stored)
                .unwrap();
        }

        /// Stores `minutes` of `category` from `start` on.
        fn track(&mut self, start: i64, minutes: i64, category: &str) {
            let span = Span {
                logical_date: logical_date(start, &tz(), ClockTime::parse("04:00").unwrap())
                    .unwrap(),
                start_at: start,
                end_at: start + minutes * 60,
                state: ActivityState::Active,
                category: category.to_owned(),
                exe: None,
                title: None,
                rule: None,
            };
            self.daemon().save_spans(&[span]).unwrap();
        }

        fn texts(&mut self) -> Vec<String> {
            drawing::texts(|ui| self.view.draw(ui, 0))
        }

        fn shows(&mut self, part: &str) -> bool {
            self.texts().iter().any(|text| text.contains(part))
        }

        fn click(&mut self, label: &str, nth: usize, now: i64) {
            drawing::click(label, nth, |ui| self.view.draw(ui, now));
        }

        fn end(&mut self, now: i64) {
            self.click("End workday", 0, now);
        }

        /// The categories in the order they are listed.
        fn listed(&mut self) -> Vec<String> {
            let categories = ["Projects", "LeetCode", "English"];
            let mut texts = self.texts();
            texts.retain(|text| categories.contains(&text.as_str()));
            texts
        }

        /// When the end was asked for and with which order, if exactly one command was sent.
        fn sent(&mut self) -> Option<(i64, Option<Vec<String>>)> {
            let pending = self.daemon().pending_commands().unwrap();
            assert!(pending.len() <= 1, "{pending:?}");
            let pending = pending.into_iter().next()?;
            match pending.command.unwrap() {
                Command::EndWorkday { priority } => Some((pending.created_at, priority)),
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

    #[test]
    fn what_was_done_today_is_listed_longest_first_without_what_is_never_planned() {
        let mut page = Page::new("done-today", None);
        page.view.refresh(at(21, 18, 0));
        assert!(page.shows("Nothing yet"));
        page.track(at(20, 15, 0), 90, "English");
        page.track(at(21, 9, 0), 20, "Projects");
        page.track(at(21, 11, 0), 120, "Work");
        page.track(at(21, 14, 0), 45, "LeetCode");
        page.track(at(21, 15, 0), 30, "Games");
        page.track(at(21, 16, 0), 50, "Projects");
        page.view.refresh(at(21, 18, 0));
        let texts = page.texts();
        let times: Vec<_> = texts.iter().filter(|text| text.contains(": ")).collect();
        assert_eq!(times, ["Projects: 1 h 10 min", "LeetCode: 45 min"]);
        assert!(!page.shows("Nothing yet"));
    }

    #[test]
    fn the_font_has_every_character_on_the_page() {
        let mut page = Page::new("font", None);
        page.view.refresh(at(21, 18, 0));
        let mut texts = page.texts();
        assert!(texts.len() > 5, "{texts:?}");
        texts.push(WORDS.waiting.to_owned());
        // These are drawn, not written.
        texts.retain(|text| text != drawing::ARROW_UP && text != drawing::ARROW_DOWN);
        for text in texts {
            assert!(drawing::can_show(&text), "{text:?}");
        }
    }

    #[test]
    fn the_order_starts_as_the_one_of_the_day_and_stays_if_it_is_not_changed() {
        let now = at(21, 18, 5);
        for (test, priority, expected) in [
            ("config", None, ["Projects", "LeetCode", "English"]),
            (
                "day",
                Some(&["English", "Projects", "LeetCode"][..]),
                ["English", "Projects", "LeetCode"],
            ),
            // The config has changed since the morning.
            (
                "changed",
                Some(&["LeetCode", "Gone"]),
                ["LeetCode", "Projects", "English"],
            ),
        ] {
            let mut page = Page::new(test, priority);
            page.view.refresh(now);
            assert_eq!(page.listed(), expected, "{test}");
            page.end(now);
            assert_eq!(page.sent(), Some((now, None)), "{test}");
        }
    }

    #[test]
    fn a_new_order_for_the_evening_is_sent_and_survives_reading_again() {
        let mut page = Page::new("new-order", Some(&["English", "Projects", "LeetCode"]));
        page.view.refresh(at(21, 18, 5));
        page.click(drawing::ARROW_DOWN, 0, 0);
        page.view.refresh(at(21, 18, 7));
        let order = names(&["Projects", "English", "LeetCode"]);
        assert_eq!(page.listed(), order);
        page.end(at(21, 18, 8));
        assert_eq!(page.sent(), Some((at(21, 18, 8), Some(order))));
    }

    #[test]
    fn the_end_is_sent_once_and_the_page_knows_when_it_is_done() {
        let mut page = Page::new("done", None);
        let now = at(21, 18, 10);
        page.view.refresh(now);
        assert!(page.view.is_workday_running());
        page.end(now);
        page.end(now);
        assert!(page.view.is_answer_due());
        assert!(page.shows("Ending"));

        // `sent` also checks that the second click sent nothing.
        assert!(page.sent().is_some());
        let id = page.daemon().pending_commands().unwrap()[0].id;
        let ended = StoredDay {
            day_type: DayType::Workday,
            priority: None,
            started_at: at(21, 10, 0),
            work_ended_at: Some(now),
        };
        page.daemon()
            .complete_command(id, now + 1, date(21), &ended)
            .unwrap();
        page.view.refresh(now + 1);
        assert!(!page.view.is_workday_running());
        assert!(!page.view.is_answer_due());
    }

    #[test]
    fn a_refused_end_says_why_and_can_be_tried_again() {
        let mut page = Page::new("refused", None);
        let now = at(21, 18, 10);
        page.view.refresh(now);
        page.end(now);
        let id = page.daemon().pending_commands().unwrap()[0].id;
        page.daemon()
            .fail_command(id, now + 1, "the disk is full")
            .unwrap();
        page.view.refresh(now + 1);
        assert!(page.shows("the disk is full"));
        page.end(now + 2);
        assert_eq!(page.sent(), Some((now + 2, None)));
        assert!(!page.shows("the disk is full"));
    }

    #[test]
    fn a_tray_app_that_does_not_answer_is_mentioned() {
        let mut page = Page::new("silent", None);
        let now = at(21, 18, 10);
        page.view.refresh(now);
        page.end(now);
        page.view.refresh(now + SLOW_AFTER as i64 - 1);
        assert!(!page.shows("isn't running"));
        page.view.refresh(now + SLOW_AFTER as i64);
        assert!(page.shows("isn't running"));
        assert!(!page.view.is_answer_due());
    }

    #[test]
    fn only_a_workday_that_is_going_on_can_be_ended() {
        let now = at(21, 18, 10);
        for (test, day_type, ended_at, expected) in [
            ("running", DayType::Workday, None, true),
            ("ended", DayType::Workday, Some(at(21, 18, 0)), false),
            ("weekend", DayType::Weekend, None, false),
            ("day-off", DayType::DayOff, None, false),
        ] {
            let mut page = Page::new(test, None);
            page.store(21, day_type, None, ended_at);
            page.view.refresh(now);
            assert_eq!(page.view.is_workday_running(), expected, "{test}");
        }
    }

    #[test]
    fn the_next_day_begins_afresh() {
        let mut page = Page::new("next-day", None);
        page.view.refresh(at(21, 18, 10));
        page.click(drawing::ARROW_DOWN, 0, 0);
        page.view.refresh(at(22, 4, 0));
        assert!(!page.view.is_workday_running());
        page.store(22, DayType::Workday, None, None);
        page.view.refresh(at(22, 10, 0));
        assert!(page.view.is_workday_running());
        assert_eq!(page.listed(), ["Projects", "LeetCode", "English"]);
    }

    #[test]
    fn a_database_that_cannot_be_read_offers_nothing_to_end() {
        let mut page = Page::new("unreadable", None);
        let now = at(21, 18, 10);
        page.view.refresh(now);
        assert!(page.view.is_workday_running());
        page.daemon()
            .connection()
            .execute_batch("UPDATE day SET priority = 'unreadable'")
            .unwrap();
        page.view.refresh(now + 2);
        assert!(!page.view.is_workday_running());
    }
}
