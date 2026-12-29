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
    without_extras(drawing::texts(|ui| {
        today.draw(ui, &tz(), &colors(), &mut false);
    }))
}

/// Leaves out the arrows of the categories that can be opened, and the timeline.
fn without_extras(mut texts: Vec<String>) -> Vec<String> {
    let extras = [
        drawing::ARROW_RIGHT,
        "Timeline",
        "Whole day",
        "Planned",
        "Actual",
    ];
    texts.retain(|text| !extras.contains(&text.as_str()) && !is_hour(text));
    texts
}

/// Whether this is one of the hours under the timeline.
fn is_hour(text: &str) -> bool {
    ClockTime::parse(text).is_some()
}

/// What is written on the timeline: its hours from left to right.
fn hours(db: &Db, now: i64, whole_day: &mut bool) -> Vec<String> {
    let today = Today::read(db, now, &tz(), boundary()).unwrap();
    let mut texts = drawing::texts(|ui| today.draw(ui, &tz(), &colors(), whole_day));
    texts.retain(|text| is_hour(text));
    texts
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
fn the_timeline_covers_the_plan_and_what_was_done() {
    let mut planned = Db::open_in_memory().unwrap();
    planned_evening(&mut planned);
    assert_eq!(
        hours(&planned, at(21, 19, 10), &mut false),
        ["18:00", "19:00", "20:00"]
    );
    // Not started, so there is no plan.
    let mut tracked = Db::open_in_memory().unwrap();
    tracked
        .save_spans(&[span(21, at(21, 9, 10), HOUR, "English")])
        .unwrap();
    assert_eq!(
        hours(&tracked, at(21, 10, 10), &mut false),
        ["09:00", "10:00", "11:00"]
    );
}

#[test]
fn a_day_without_anything_has_no_timeline() {
    let db = Db::open_in_memory().unwrap();
    for mut whole_day in [false, true] {
        let today = Today::read(&db, at(26, 9, 0), &tz(), boundary()).unwrap();
        let texts = drawing::texts(|ui| today.draw(ui, &tz(), &colors(), &mut whole_day));
        assert_eq!(texts.len(), 3, "{texts:?}");
    }
}

#[test]
fn a_click_on_the_switch_shows_the_whole_day_and_back() {
    let mut db = Db::open_in_memory().unwrap();
    planned_evening(&mut db);
    let now = at(21, 19, 10);
    let today = Today::read(&db, now, &tz(), boundary()).unwrap();
    let mut whole_day = false;
    drawing::click("Whole day", 0, |ui| {
        today.draw(ui, &tz(), &colors(), &mut whole_day);
    });
    assert!(whole_day);
    let shown = hours(&db, now, &mut whole_day);
    assert_eq!(shown.len(), 25, "{shown:?}");
    assert_eq!((shown[0].as_str(), shown[24].as_str()), ("04:00", "04:00"));
    drawing::click("Whole day", 0, |ui| {
        today.draw(ui, &tz(), &colors(), &mut whole_day);
    });
    assert!(!whole_day);
}

#[test]
fn the_mouse_over_the_timeline_tells_what_is_there() {
    let mut db = Db::open_in_memory().unwrap();
    planned_evening(&mut db);
    save_plan(
        &mut db,
        &[task(at(21, 18, 30), at(21, 20, 0), "Projects")],
        &[],
    );
    db.save_spans(&[span(21, at(21, 18, 40), 30 * MINUTE, "English")])
        .unwrap();
    let today = Today::read(&db, at(21, 19, 10), &tz(), boundary()).unwrap();
    // The tooltip is the last thing that is drawn.
    let last = |hour, row| {
        let screen = drawing::Screen::new();
        let mut draw = |ui: &mut egui::Ui| today.draw(ui, &tz(), &colors(), &mut false);
        let before = screen.texts(&mut draw).len();
        let mut texts = screen.texts_with_mouse_at(hour, row, draw);
        texts.split_off(before)
    };
    assert_eq!(last("19:00", "Planned"), ["Projects, 18:30–20:00"]);
    assert_eq!(last("19:00", "Actual"), ["English, 18:40–19:10"]);
    assert!(last("20:00", "Actual").is_empty());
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
    without_extras(drawing::texts(|ui| view.draw(ui, &mut false)))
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
