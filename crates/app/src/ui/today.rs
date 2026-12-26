//! The Today window: for now, the state of the day and the time per category as plain text.

use std::path::PathBuf;

use anyhow::Context as _;
use chrono::{NaiveDate, TimeZone};
use eframe::egui;
use lifescheduler_core::day::DayType;
use lifescheduler_core::time::{ClockTime, local_clock_time, logical_date};
use lifescheduler_storage::{CategoryTotal, Db, StoredDay};
use tracing::warn;

/// What the database knows about one logical day.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Today {
    date: NaiveDate,
    /// `None` until the user starts the day.
    day: Option<StoredDay>,
    totals: Vec<CategoryTotal>,
}

impl Today {
    /// Reads the logical day that `now` belongs to.
    fn read<Tz: TimeZone>(db: &Db, now: i64, tz: &Tz, boundary: ClockTime) -> anyhow::Result<Self> {
        let date = logical_date(now, tz, boundary).context("the PC's clock is out of range")?;
        Ok(Self {
            date,
            day: db.day_on(date).context("reading the day")?,
            totals: db.category_totals(date).context("reading today's time")?,
        })
    }

    /// The day as lines of text, with local times.
    fn lines<Tz: TimeZone>(&self, tz: &Tz) -> Vec<String> {
        let mut lines = vec![
            self.date.format("%A, %-d %B %Y").to_string(),
            self.day
                .as_ref()
                .map_or("Day not started".to_owned(), |day| day_text(day, tz)),
        ];
        if self.totals.is_empty() {
            lines.push("Nothing tracked yet".to_owned());
        }
        for total in &self.totals {
            let time = duration_text(total.seconds);
            lines.push(format!("{}: {time}", total.category));
        }
        lines
    }
}

fn day_text<Tz: TimeZone>(day: &StoredDay, tz: &Tz) -> String {
    let day_type = match day.day_type {
        DayType::Wfh => "Working from home",
        DayType::Evening => "Evening",
        DayType::Weekend => "Weekend",
        DayType::DayOff => "Day off",
    };
    let mut text = format!("{day_type}, started {}", time_text(day.started_at, tz));
    if let Some(ended_at) = day.work_ended_at {
        text += &format!(", workday ended {}", time_text(ended_at, tz));
    }
    text
}

fn time_text<Tz: TimeZone>(at: i64, tz: &Tz) -> String {
    local_clock_time(at, tz).map_or("at an unknown time".to_owned(), |time| time.to_string())
}

fn duration_text(seconds: i64) -> String {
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
    /// The lines to show, or why there are none.
    content: Result<Vec<String>, String>,
}

impl<Tz: TimeZone> TodayView<Tz> {
    /// Shows the days in `db_file`, which change at `boundary` local time.
    pub fn new(db_file: PathBuf, tz: Tz, boundary: ClockTime) -> Self {
        Self {
            db_file,
            db: None,
            tz,
            boundary,
            content: Ok(Vec::new()),
        }
    }

    /// Reads everything again. A problem is shown in the window until a later read works.
    pub fn refresh(&mut self, now: i64) {
        let content = self.read(now).map_err(|e| format!("{e:#}"));
        if let Err(problem) = &content
            && self.content != content
        {
            // Once per problem: this runs every few seconds.
            warn!("could not read today: {problem}");
        }
        self.content = content;
    }

    fn read(&mut self, now: i64) -> anyhow::Result<Vec<String>> {
        let db = match &mut self.db {
            Some(db) => db,
            closed => {
                let db = Db::open_read_only(&self.db_file)
                    .with_context(|| format!("opening {}", self.db_file.display()))?;
                closed.insert(db)
            }
        };
        let today = Today::read(db, now, &self.tz, self.boundary)?;
        Ok(today.lines(&self.tz))
    }

    /// Draws what the last refresh found.
    pub fn draw(&self, ui: &mut egui::Ui) {
        match &self.content {
            Ok(lines) => {
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        for line in lines {
                            ui.label(line);
                        }
                    });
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
    use lifescheduler_core::spans::Span;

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

    fn lines(db: &Db, now: i64) -> Vec<String> {
        Today::read(db, now, &tz(), boundary())
            .unwrap()
            .lines(&tz())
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
            ("wfh", "Working from home, started 09:05"),
            ("evening", "Evening, started 09:05"),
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
            "wfh",
            at(21, 10, 58),
            Some(at(21, 18, 10)),
        );
        assert_eq!(
            lines(&db, at(21, 19, 0))[1],
            "Working from home, started 10:58, workday ended 18:10"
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
            TodayView::new(self.db_file(), tz(), boundary())
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Every piece of text that `view` puts on the screen, drawn without a real window.
    fn drawn(view: &TodayView<FixedOffset>) -> Vec<String> {
        fn collect(shape: &egui::Shape, texts: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(text) => texts.push(text.galley.text().to_owned()),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, texts)),
                _ => {}
            }
        }
        let mut output =
            egui::Context::default().run_ui(egui::RawInput::default(), |ui| view.draw(ui));
        // There is no screen to send the font image to; egui insists that this is on purpose.
        output.textures_delta.clear();
        let mut texts = Vec::new();
        for clipped in &output.shapes {
            collect(&clipped.shape, &mut texts);
        }
        texts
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
}
