//! The Today page: the state of the day, its plan and the time per category so far.

use std::path::PathBuf;

use anyhow::Context as _;
use chrono::{NaiveDate, TimeZone};
use eframe::egui;
use lifescheduler_core::day::DayType;
use lifescheduler_core::time::{ClockTime, local_clock_time, logical_date};
use lifescheduler_storage::{CategoryTotal, Db, StoredDay, StoredPlan};
use tracing::warn;

use super::plan_list::{self, CategoryColors};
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
    totals: Vec<CategoryTotal>,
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
            totals: db.category_totals(date).context("reading today's time")?,
        })
    }

    /// Draws the day with local times.
    fn draw<Tz: TimeZone>(&self, ui: &mut egui::Ui, tz: &Tz, colors: &CategoryColors) {
        ui.label(self.date.format("%A, %-d %B %Y").to_string());
        match &self.day {
            None => {
                ui.label("Day not started");
            }
            Some(day) => {
                ui.label(day_text(day, tz));
                ui.add_space(SECTION_GAP);
                ui.strong("Plan");
                match &self.plan {
                    Some(plan) => plan_list::draw(ui, plan, self.now, tz, colors),
                    None => {
                        ui.label("No plan yet");
                    }
                }
                ui.add_space(SECTION_GAP);
                ui.strong("Time so far");
            }
        }
        if self.totals.is_empty() {
            ui.label("Nothing tracked yet");
        }
        for total in &self.totals {
            let time = duration_text(total.seconds);
            ui.label(format!("{}: {time}", total.category));
        }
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

    /// Draws what the last refresh found.
    pub fn draw(&self, ui: &mut egui::Ui) {
        match &self.content {
            Ok(None) => {}
            Ok(Some(today)) => {
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .show(ui, |ui| today.draw(ui, &self.tz, &self.colors));
            }
            Err(problem) => {
                ui.label("Can't show today");
                ui.label(problem);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use chrono::FixedOffset;
    use lifescheduler_core::activity::ActivityState;
    use lifescheduler_core::config::Config;
    use lifescheduler_core::planner::{AnytimeBlock, BlockKind, PlanReason};
    use lifescheduler_core::spans::Span;
    use lifescheduler_storage::StoredBlock;

    use super::super::drawing;
    use super::*;

    const MINUTE: i64 = 60;
    const HOUR: i64 = 60 * MINUTE;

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

    fn span(day: u32, start_at: i64, seconds: i64, category: &str) -> Span {
        Span {
            logical_date: date(day),
            start_at,
            end_at: start_at + seconds,
            state: ActivityState::Active,
            category: category.to_owned(),
            exe: None,
            title: None,
            rule: None,
        }
    }

    fn start_day(db: &Db, date: &str, day_type: &str, started: i64, work_ended: Option<i64>) {
        let work_ended = work_ended.map_or("NULL".to_owned(), |at| at.to_string());
        db.connection()
            .execute_batch(&format!(
                "INSERT INTO day (logical_date, day_type, started_at, work_ended_at)
                 VALUES ('{date}', '{day_type}', {started}, {work_ended});"
            ))
            .unwrap();
    }

    fn colors() -> CategoryColors {
        CategoryColors::new(&Config::built_in().categories)
    }

    /// What the page says about the day at `now`, from top to bottom.
    fn lines(db: &Db, now: i64) -> Vec<String> {
        let today = Today::read(db, now, &tz(), boundary()).unwrap();
        drawing::texts(|ui| today.draw(ui, &tz(), &colors()))
    }

    fn task(start_at: i64, end_at: i64, category: &str) -> StoredBlock {
        StoredBlock {
            start_at,
            end_at,
            kind: BlockKind::Task(category.to_owned()),
            notified_at: None,
        }
    }

    /// Saves a plan for the 21st as the daemon does.
    fn save_plan(db: &mut Db, blocks: &[StoredBlock], anytime: &[AnytimeBlock]) {
        db.save_plan(date(21), 0, PlanReason::DayStart, blocks, anytime)
            .unwrap();
    }

    /// Monday the 21st, started after work at 18:30, with two tasks before dinner.
    fn planned_evening(db: &mut Db) {
        let home = at(21, 18, 30);
        start_day(db, "2026-12-21", "workday", home, Some(home));
        save_plan(
            db,
            &[
                task(home, at(21, 19, 0), "English"),
                task(at(21, 19, 0), at(21, 20, 0), "LeetCode"),
            ],
            &[],
        );
    }

    #[test]
    fn a_day_without_anything_says_so() {
        let db = Db::open_in_memory().unwrap();
        assert_eq!(
            lines(&db, at(26, 9, 0)),
            [
                "Saturday, 26 December 2026",
                "Day not started",
                "Nothing tracked yet",
            ]
        );
    }

    #[test]
    fn a_started_day_shows_its_type_and_local_start_time() {
        for (day_type, text) in [
            ("workday", "Workday, started 09:05"),
            ("weekend", "Weekend, started 09:05"),
            ("day_off", "Day off, started 09:05"),
        ] {
            let db = Db::open_in_memory().unwrap();
            start_day(&db, "2026-12-26", day_type, at(26, 9, 5), None);
            assert_eq!(lines(&db, at(26, 10, 0))[1], text);
        }
    }

    #[test]
    fn an_ended_workday_shows_when_it_ended() {
        let db = Db::open_in_memory().unwrap();
        start_day(
            &db,
            "2026-12-21",
            "workday",
            at(21, 10, 58),
            Some(at(21, 18, 10)),
        );
        assert_eq!(
            lines(&db, at(21, 19, 0))[1],
            "Workday, started 10:58, workday ended 18:10"
        );
    }

    #[test]
    fn a_day_started_after_work_says_so() {
        let db = Db::open_in_memory().unwrap();
        let home = at(21, 18, 40);
        start_day(&db, "2026-12-21", "workday", home, Some(home));
        assert_eq!(
            lines(&db, at(21, 19, 0))[1],
            "Workday, started 18:40 after work"
        );
    }

    #[test]
    fn time_per_category_is_listed_longest_first() {
        let mut db = Db::open_in_memory().unwrap();
        let t0 = at(26, 9, 0);
        db.save_spans(&[
            span(26, t0, 59, "Games"),
            span(26, t0 + 100, 45 * MINUTE + 59, "LeetCode"),
            span(26, t0 + HOUR, 2 * HOUR + 5 * MINUTE, "Projects"),
            span(26, t0 + 4 * HOUR, HOUR, "Work"),
        ])
        .unwrap();
        assert_eq!(
            lines(&db, at(26, 20, 0))[2..],
            [
                "Projects: 2 h 05 min",
                "Work: 1 h 00 min",
                "LeetCode: 45 min",
                "Games: under 1 min",
            ]
        );
    }

    #[test]
    fn a_started_day_shows_its_plan_above_the_time_so_far() {
        let mut db = Db::open_in_memory().unwrap();
        planned_evening(&mut db);
        db.save_spans(&[span(21, at(21, 18, 30), 28 * MINUTE, "English")])
            .unwrap();
        assert_eq!(
            lines(&db, at(21, 19, 10)),
            [
                "Monday, 21 December 2026",
                "Workday, started 18:30 after work",
                "Plan",
                "18:30–19:00",
                "English",
                "task",
                "19:00–20:00",
                "LeetCode",
                "task",
                "now",
                "Time so far",
                "English: 28 min",
            ]
        );
    }

    #[test]
    fn a_task_for_any_time_is_listed_without_a_time_of_its_own() {
        let mut db = Db::open_in_memory().unwrap();
        start_day(&db, "2026-12-21", "day_off", at(21, 10, 0), None);
        let anytime = AnytimeBlock {
            category: "Projects".to_owned(),
            minutes: 60,
        };
        save_plan(&mut db, &[], &[anytime]);
        assert_eq!(
            lines(&db, at(21, 11, 0))[2..],
            [
                "Plan",
                "Any time: Projects, 1 h 00 min",
                "Time so far",
                "Nothing tracked yet",
            ]
        );
    }

    #[test]
    fn a_started_day_says_when_there_is_no_plan_yet() {
        let db = Db::open_in_memory().unwrap();
        start_day(&db, "2026-12-21", "workday", at(21, 10, 0), None);
        assert_eq!(
            lines(&db, at(21, 10, 0))[2..],
            ["Plan", "No plan yet", "Time so far", "Nothing tracked yet"]
        );
    }

    #[test]
    fn an_empty_plan_says_so() {
        let mut db = Db::open_in_memory().unwrap();
        start_day(&db, "2026-12-21", "workday", at(21, 23, 50), None);
        save_plan(&mut db, &[], &[]);
        assert_eq!(
            lines(&db, at(21, 23, 55))[2..],
            [
                "Plan",
                "Nothing planned",
                "Time so far",
                "Nothing tracked yet",
            ]
        );
    }

    #[test]
    fn the_plan_of_yesterday_is_gone_after_the_day_boundary() {
        let mut db = Db::open_in_memory().unwrap();
        planned_evening(&mut db);
        assert!(lines(&db, at(22, 3, 59)).contains(&"LeetCode".to_owned()));
        assert_eq!(
            lines(&db, at(22, 4, 0)),
            [
                "Tuesday, 22 December 2026",
                "Day not started",
                "Nothing tracked yet",
            ]
        );
    }

    #[test]
    fn the_font_has_every_character_of_the_plan() {
        let mut db = Db::open_in_memory().unwrap();
        planned_evening(&mut db);
        let texts = lines(&db, at(21, 19, 10));
        assert!(texts.contains(&"now".to_owned()), "{texts:?}");
        for text in texts {
            assert!(drawing::can_show(&text), "{text}");
        }
    }

    #[test]
    fn before_the_day_boundary_it_is_still_yesterday() {
        let mut db = Db::open_in_memory().unwrap();
        start_day(&db, "2026-12-26", "weekend", at(26, 9, 5), None);
        db.save_spans(&[
            span(26, at(26, 22, 0), HOUR, "Projects"),
            span(27, at(27, 4, 0), HOUR, "Games"),
        ])
        .unwrap();
        assert_eq!(
            lines(&db, at(27, 3, 0)),
            [
                "Saturday, 26 December 2026",
                "Weekend, started 09:05",
                "Plan",
                "No plan yet",
                "Time so far",
                "Projects: 1 h 00 min",
            ]
        );
        assert_eq!(
            lines(&db, at(27, 5, 0)),
            [
                "Sunday, 27 December 2026",
                "Day not started",
                "Games: 1 h 00 min",
            ]
        );
    }

    /// A database file in a folder of its own, removed again afterwards.
    struct TestDir(PathBuf);

    impl TestDir {
        fn new(test: &str) -> Self {
            let name = format!("lifescheduler-today-{test}-{}", std::process::id());
            let dir = std::env::temp_dir().join(name);
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn db_file(&self) -> PathBuf {
            self.0.join("data.db")
        }

        fn view(&self) -> TodayView<FixedOffset> {
            TodayView::new(self.db_file(), tz(), boundary(), colors())
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Every piece of text that `view` puts on the screen, drawn without a real window.
    fn drawn(view: &TodayView<FixedOffset>) -> Vec<String> {
        drawing::texts(|ui| view.draw(ui))
    }

    #[test]
    fn the_window_shows_what_the_daemon_has_saved_and_keeps_up() {
        let dir = TestDir::new("keeps-up");
        let mut daemon = Db::open(&dir.db_file()).unwrap();
        let mut view = dir.view();
        view.refresh(at(26, 9, 0));
        assert_eq!(
            drawn(&view),
            [
                "Saturday, 26 December 2026",
                "Day not started",
                "Nothing tracked yet",
            ]
        );
        daemon
            .save_spans(&[span(26, at(26, 9, 0), 5 * MINUTE, "Projects")])
            .unwrap();
        view.refresh(at(26, 9, 5));
        assert_eq!(drawn(&view)[2], "Projects: 5 min");
    }

    #[test]
    fn a_missing_database_is_explained_in_the_window_until_there_is_one() {
        let dir = TestDir::new("missing");
        let mut view = dir.view();
        view.refresh(at(26, 9, 0));
        let texts = drawn(&view);
        assert_eq!(texts[0], "Can't show today");
        assert!(texts[1].contains("data.db"), "{texts:?}");
        assert!(!dir.db_file().exists());

        let _daemon = Db::open(&dir.db_file()).unwrap();
        view.refresh(at(26, 9, 1));
        assert_eq!(drawn(&view)[0], "Saturday, 26 December 2026");
    }

    #[test]
    fn a_read_that_fails_is_explained_in_the_window() {
        let dir = TestDir::new("unreadable");
        let daemon = Db::open(&dir.db_file()).unwrap();
        daemon
            .connection()
            .execute_batch("PRAGMA ignore_check_constraints = ON;")
            .unwrap();
        start_day(&daemon, "2026-12-26", "nonsense", at(26, 9, 0), None);
        let mut view = dir.view();
        view.refresh(at(26, 10, 0));
        let texts = drawn(&view);
        assert_eq!(texts[0], "Can't show today");
        assert!(texts[1].contains("nonsense"), "{texts:?}");
    }

    /// The times and names in the plan that `view` shows, and the block that is marked as now.
    fn plan_shown(view: &TodayView<FixedOffset>) -> (Vec<String>, Vec<String>) {
        let texts = drawn(view);
        let times = texts.iter().filter(|text| text.contains('–')).cloned();
        let now = texts.windows(3).filter(|part| part[2] == "now");
        (times.collect(), now.map(|part| part[0].clone()).collect())
    }

    #[test]
    fn the_window_moves_on_to_the_next_block_by_itself() {
        let dir = TestDir::new("next-block");
        let mut daemon = Db::open(&dir.db_file()).unwrap();
        planned_evening(&mut daemon);
        let mut view = dir.view();
        for (now, name) in [(at(21, 18, 59), "English"), (at(21, 19, 0), "LeetCode")] {
            view.refresh(now);
            assert_eq!(plan_shown(&view).1, [name]);
        }
    }

    #[test]
    fn a_new_plan_replaces_the_one_in_the_window() {
        let dir = TestDir::new("new-plan");
        let mut daemon = Db::open(&dir.db_file()).unwrap();
        planned_evening(&mut daemon);
        let mut view = dir.view();
        view.refresh(at(21, 19, 10));
        assert_eq!(plan_shown(&view).0, ["18:30–19:00", "19:00–20:00"]);
        save_plan(
            &mut daemon,
            &[task(at(21, 18, 30), at(21, 20, 0), "Projects")],
            &[],
        );
        view.refresh(at(21, 19, 12));
        assert_eq!(
            plan_shown(&view),
            (vec!["18:30–20:00".to_owned()], vec!["Projects".to_owned()])
        );
    }

    #[test]
    fn a_plan_that_cannot_be_read_is_explained_in_the_window() {
        let dir = TestDir::new("unreadable-plan");
        let daemon = Db::open(&dir.db_file()).unwrap();
        start_day(&daemon, "2026-12-21", "workday", at(21, 10, 0), None);
        daemon
            .connection()
            .execute_batch(
                "INSERT INTO plan (logical_date, version, created_at, reason)
                 VALUES ('2026-12-21', 1, 0, 'nonsense');",
            )
            .unwrap();
        let mut view = dir.view();
        view.refresh(at(21, 11, 0));
        let texts = drawn(&view);
        assert_eq!(texts[0], "Can't show today");
        assert!(texts[1].contains("nonsense"), "{texts:?}");
    }
}
