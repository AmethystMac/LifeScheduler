//! The page that starts the day: what kind of day it is and the order of the categories.

use std::path::PathBuf;

use anyhow::Context as _;
use chrono::{NaiveDate, TimeZone};
use eframe::egui;
use lifescheduler_core::day::{DayType, suggest_day_type};
use lifescheduler_core::time::{ClockTime, local_clock_time, logical_date};
use lifescheduler_storage::{Command, CommandOutcome, Db, send_command};
use tracing::{error, info, warn};

use super::today::day_type_name;

const DAY_TYPES: [DayType; 4] = [
    DayType::Wfh,
    DayType::Evening,
    DayType::Weekend,
    DayType::DayOff,
];
/// The tray app answers within about a second. After this many, it is probably not running.
const SLOW_AFTER: u64 = 5;
/// Space between the parts of the page, in points.
const SECTION_GAP: f32 = 12.0;
const ARROW_BUTTON: egui::Vec2 = egui::vec2(22.0, 16.0);
const ARROW: egui::Vec2 = egui::vec2(9.0, 6.0);

/// A start that was sent to the tray app and not answered yet.
#[derive(Debug, Clone, Copy)]
struct Sent {
    id: i64,
    at: i64,
    slow: bool,
}

/// The content of the page and what the user has chosen on it.
pub struct StartDayView<Tz> {
    db_file: PathBuf,
    /// `None` until the database could be opened.
    db: Option<Db>,
    tz: Tz,
    boundary: ClockTime,
    /// The day the choices are for.
    date: Option<NaiveDate>,
    started: bool,
    suggested: Option<DayType>,
    /// What the user chose instead of leaving it to the suggestion.
    picked: Option<DayType>,
    config_order: Vec<String>,
    order: Vec<String>,
    sent: Option<Sent>,
    /// Why the last start didn't work.
    problem: Option<String>,
    /// Why the day can't be read.
    read_problem: Option<String>,
}

impl<Tz: TimeZone> StartDayView<Tz> {
    /// Starts the days in `db_file`, which change at `boundary` local time. `config_order` lists
    /// the categories to put in order, highest priority first.
    pub fn new(db_file: PathBuf, tz: Tz, boundary: ClockTime, config_order: Vec<String>) -> Self {
        Self {
            db_file,
            db: None,
            tz,
            boundary,
            date: None,
            started: false,
            suggested: None,
            picked: None,
            order: config_order.clone(),
            config_order,
            sent: None,
            problem: None,
            read_problem: None,
        }
    }

    /// Whether today has already been started.
    pub fn is_started(&self) -> bool {
        self.started
    }

    /// Whether the tray app should answer any moment, so that it is worth refreshing often.
    pub fn is_answer_due(&self) -> bool {
        self.sent.is_some_and(|sent| !sent.slow)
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
            self.order.clone_from(&self.config_order);
            self.problem = None;
        }
        self.suggested = Some(suggest_day_type(date, local_time, self.boundary));

        let db = match &mut self.db {
            Some(db) => db,
            closed => {
                let db = Db::open_read_only(&self.db_file)
                    .with_context(|| format!("opening {}", self.db_file.display()))?;
                closed.insert(db)
            }
        };
        if let Some(sent) = &mut self.sent {
            let outcome = db.command_outcome(sent.id).context("reading the answer")?;
            match outcome {
                CommandOutcome::Pending => sent.slow = now.abs_diff(sent.at) >= SLOW_AFTER,
                CommandOutcome::Done => self.sent = None,
                CommandOutcome::Failed(reason) => {
                    self.sent = None;
                    self.problem = Some(format!("The day was not started: {reason}"));
                }
            }
        }
        self.started = db.day_on(date).context("reading the day")?.is_some();
        Ok(())
    }

    /// Asks the tray app to start the day as chosen.
    fn start(&mut self, day_type: DayType, now: i64) {
        let command = Command::StartDay {
            day_type,
            // An unchanged order is left to the config, so that later changes there still count.
            priority: (self.order != self.config_order).then(|| self.order.clone()),
        };
        self.problem = None;
        let sent = send_command(&self.db_file, now, &command)
            .with_context(|| format!("writing to {}", self.db_file.display()));
        match sent {
            Ok(id) => {
                info!(?command, "asked the tray app to start the day");
                self.sent = Some(Sent {
                    id,
                    at: now,
                    slow: false,
                });
            }
            Err(e) => {
                error!("could not send the start of the day: {e:#}");
                self.problem = Some(format!("The day was not started: {e:#}"));
            }
        }
    }

    /// What the user should know right now, if anything.
    fn message(&self) -> Option<&str> {
        match self.sent {
            Some(Sent { slow: false, .. }) => Some("Starting…"),
            Some(Sent { slow: true, .. }) => Some(
                "LifeScheduler isn't running in the tray. Your day starts as soon as you open it.",
            ),
            None => self.problem.as_deref().or(self.read_problem.as_deref()),
        }
    }

    /// Draws the page. `now` is the time of a click on it.
    pub fn draw(&mut self, ui: &mut egui::Ui, now: i64) {
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                // What was sent can't be changed any more.
                ui.add_enabled_ui(self.sent.is_none(), |ui| {
                    self.draw_day_types(ui);
                    if !self.order.is_empty() {
                        ui.add_space(SECTION_GAP);
                        self.draw_order(ui);
                    }
                    ui.add_space(SECTION_GAP);
                    let day_type = self.picked.or(self.suggested);
                    let button = egui::Button::new("Start day");
                    if ui.add_enabled(day_type.is_some(), button).clicked()
                        && let Some(day_type) = day_type
                    {
                        self.start(day_type, now);
                    }
                });
                if let Some(message) = self.message() {
                    ui.label(message);
                }
            });
    }

    fn draw_day_types(&mut self, ui: &mut egui::Ui) {
        ui.strong("What kind of day is it?");
        let selected = self.picked.or(self.suggested);
        for day_type in DAY_TYPES {
            if ui
                .radio(selected == Some(day_type), day_type_name(day_type))
                .clicked()
            {
                self.picked = Some(day_type);
            }
        }
    }

    fn draw_order(&mut self, ui: &mut egui::Ui) {
        ui.strong("What comes first today?");
        let last = self.order.len() - 1;
        let mut swap = None;
        for (row, category) in self.order.iter().enumerate() {
            ui.horizontal(|ui| {
                if arrow_button(ui, row > 0, Direction::Up) {
                    swap = Some((row, row - 1));
                }
                if arrow_button(ui, row < last, Direction::Down) {
                    swap = Some((row, row + 1));
                }
                ui.label(category);
            });
        }
        if let Some((a, b)) = swap {
            self.order.swap(a, b);
        }
        let changed = self.order != self.config_order;
        if ui
            .add_enabled(changed, egui::Button::new("Reset order"))
            .clicked()
        {
            self.order.clone_from(&self.config_order);
        }
    }
}

#[derive(Clone, Copy)]
enum Direction {
    Up,
    Down,
}

/// A small button with an arrow. Returns whether it was clicked. The arrow is drawn, because the
/// fonts that come with the toolkit don't have one.
fn arrow_button(ui: &mut egui::Ui, enabled: bool, direction: Direction) -> bool {
    let (rotation, hint) = match direction {
        Direction::Up => (std::f32::consts::PI, "Move up"),
        Direction::Down => (0.0, "Move down"),
    };
    ui.add_enabled_ui(enabled, |ui| {
        let button = ui.add(egui::Button::new("").min_size(ARROW_BUTTON));
        let color = ui.style().interact(&button).text_color();
        let area = egui::Rect::from_center_size(button.rect.center(), ARROW);
        ui.painter()
            .add(egui::Shape::rotated_triangle(area, rotation, color));
        button.on_hover_text(hint).clicked()
    })
    .inner
}

#[cfg(test)]
mod tests {
    use chrono::FixedOffset;
    use lifescheduler_storage::StoredDay;

    use super::super::drawing;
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
            let view = StartDayView::new(dir.join("data.db"), tz(), boundary, order);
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

        /// The day type and order that were sent, if exactly one command was.
        fn sent(&mut self) -> Option<(i64, DayType, Option<Vec<String>>)> {
            let pending = self.daemon().pending_commands().unwrap();
            assert!(pending.len() <= 1, "{pending:?}");
            let pending = pending.into_iter().next()?;
            match pending.command.unwrap() {
                Command::StartDay { day_type, priority } => {
                    Some((pending.created_at, day_type, priority))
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
            "Working from home",
            "Evening",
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
            ("morning", at(21, 10, 0), DayType::Wfh),
            ("evening", at(21, 18, 30), DayType::Evening),
            ("night", at(22, 2, 0), DayType::Evening),
            ("saturday", at(26, 10, 0), DayType::Weekend),
        ] {
            let mut page = Page::new(test);
            page.view.refresh(now);
            page.start(now);
            assert_eq!(page.sent(), Some((now, expected, None)), "{test}");
        }
    }

    #[test]
    fn the_suggestion_follows_the_clock_until_the_user_chooses() {
        let mut page = Page::new("follows");
        page.view.refresh(at(21, 17, 59));
        page.view.refresh(at(21, 18, 0));
        page.start(at(21, 18, 0));
        assert_eq!(page.sent().unwrap().1, DayType::Evening);

        let mut page = Page::new("chosen");
        page.view.refresh(at(21, 17, 59));
        page.click("Day off", 0, at(21, 17, 59));
        page.view.refresh(at(21, 18, 0));
        page.start(at(21, 18, 0));
        assert_eq!(page.sent().unwrap().1, DayType::DayOff);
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
        assert_eq!(page.sent(), Some((now, DayType::Wfh, Some(order))));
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
        assert_eq!(page.sent(), Some((now + 2, DayType::Weekend, None)));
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
        assert_eq!(page.sent(), Some((next, DayType::Weekend, None)));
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
        page.view.order.clear();
        page.view.config_order.clear();
        let now = at(26, 9, 0);
        page.view.refresh(now);
        assert!(!page.shows("Reset order"));
        page.start(now);
        assert_eq!(page.sent(), Some((now, DayType::Weekend, None)));
    }
}
