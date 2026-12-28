//! The time spent so far: per category, and what is behind each when it is opened.

use anyhow::Context as _;
use chrono::NaiveDate;
use eframe::egui;
use lifescheduler_core::classify::UNCATEGORIZED;
use lifescheduler_storage::{AppTotal, CategoryTotal, Db, TitleTotal};

use super::today::duration_text;

/// Where the time of one logical day went, each list with the longest time first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimeSoFar {
    categories: Vec<CategoryTotal>,
    /// Of all categories.
    apps: Vec<AppTotal>,
    /// The windows that no rule claimed.
    titles: Vec<TitleTotal>,
}

impl TimeSoFar {
    /// Reads everything that was tracked on `date`.
    pub fn read(db: &Db, date: NaiveDate) -> anyhow::Result<Self> {
        Ok(Self {
            categories: db.category_totals(date).context("reading today's time")?,
            apps: db.app_totals(date).context("reading today's apps")?,
            titles: db
                .uncategorized_titles(date)
                .context("reading today's window titles")?,
        })
    }

    /// Draws a line per category. A click on one that has more to tell opens or closes it.
    pub fn draw(&self, ui: &mut egui::Ui) {
        if self.categories.is_empty() {
            ui.label("Nothing tracked yet");
        }
        for total in &self.categories {
            let line = line(&total.category, total.seconds);
            let details = self.details(&total.category);
            if details.is_empty() {
                ui.horizontal(|ui| {
                    // Where the text of the others starts, after their arrow.
                    ui.add_space(ui.spacing().indent);
                    ui.label(line);
                });
                continue;
            }
            egui::CollapsingHeader::new(line)
                // The line itself changes every minute, which would close it again.
                .id_salt(&total.category)
                .show(ui, |ui| {
                    for detail in details {
                        ui.label(detail);
                    }
                });
        }
    }

    /// What is behind the time of `category`, or nothing if no app is known for any of it.
    fn details(&self, category: &str) -> Vec<String> {
        if category == UNCATEGORIZED {
            return self.titles.iter().map(title_line).collect();
        }
        let apps = self.apps.iter().filter(|app| app.category == category);
        if apps.clone().all(|app| app.exe.is_none()) {
            return Vec::new();
        }
        apps.map(|app| line(app.exe.as_deref().unwrap_or("No app"), app.seconds))
            .collect()
    }
}

fn title_line(window: &TitleTotal) -> String {
    let title = window.title.as_deref().filter(|title| !title.is_empty());
    let title = title.unwrap_or("No title");
    let app = window.exe.as_deref().unwrap_or("no app");
    line(&format!("{title} ({app})"), window.seconds)
}

fn line(name: &str, seconds: i64) -> String {
    format!("{name}: {}", duration_text(seconds))
}

#[cfg(test)]
mod tests {
    use lifescheduler_core::activity::ActivityState;
    use lifescheduler_core::spans::Span;

    use super::super::drawing::{ARROW_DOWN, ARROW_RIGHT, Screen};
    use super::*;

    const MINUTE: i64 = 60;
    const FIREFOX: Option<&str> = Some("firefox.exe");
    const CODE: Option<&str> = Some("Code.exe");

    fn date() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 21).unwrap()
    }

    /// A day on which each of `parts` (minutes, category, app, title) came right after the last.
    fn day(parts: &[(i64, &str, Option<&str>, Option<&str>)]) -> Db {
        let mut db = Db::open_in_memory().unwrap();
        track(&mut db, 0, parts);
        db
    }

    fn track(db: &mut Db, from: i64, parts: &[(i64, &str, Option<&str>, Option<&str>)]) {
        let mut end_at = from;
        let mut spans = Vec::new();
        for &(minutes, category, exe, title) in parts {
            let start_at = end_at;
            end_at += minutes * MINUTE;
            spans.push(Span {
                logical_date: date(),
                start_at,
                end_at,
                state: ActivityState::Active,
                category: category.to_owned(),
                exe: exe.map(str::to_owned),
                title: title.map(str::to_owned),
                rule: None,
            });
        }
        db.save_spans(&spans).unwrap();
    }

    /// What `screen` shows of the day in `db`, from top to bottom.
    fn shown(screen: &Screen, db: &Db) -> Vec<String> {
        let time = TimeSoFar::read(db, date()).unwrap();
        screen.texts(|ui| time.draw(ui))
    }

    /// The same after a click on `label`.
    fn clicked(screen: &Screen, db: &Db, label: &str) -> Vec<String> {
        let time = TimeSoFar::read(db, date()).unwrap();
        screen.click(label, 0, |ui| time.draw(ui));
        shown(screen, db)
    }

    /// Projects in two apps and LeetCode in one of them.
    fn coding() -> Db {
        day(&[
            (10, "Projects", FIREFOX, Some("docs.rs")),
            (20, "Projects", CODE, Some("main.rs")),
            (15, "LeetCode", FIREFOX, Some("Two Sum")),
            (25, "Projects", CODE, Some("lib.rs")),
        ])
    }

    #[test]
    fn every_category_is_closed_at_first() {
        assert_eq!(
            shown(&Screen::new(), &coding()),
            [
                ARROW_RIGHT,
                "Projects: 55 min",
                ARROW_RIGHT,
                "LeetCode: 15 min",
            ]
        );
    }

    #[test]
    fn a_click_opens_a_category_and_lists_its_own_apps_longest_first() {
        assert_eq!(
            clicked(&Screen::new(), &coding(), "Projects: 55 min"),
            [
                ARROW_DOWN,
                "Projects: 55 min",
                "Code.exe: 45 min",
                "firefox.exe: 10 min",
                ARROW_RIGHT,
                "LeetCode: 15 min",
            ]
        );
    }

    #[test]
    fn a_second_click_closes_it_again() {
        let (screen, db) = (Screen::new(), coding());
        let closed = shown(&screen, &db);
        assert_ne!(clicked(&screen, &db, "Projects: 55 min"), closed);
        assert_eq!(clicked(&screen, &db, "Projects: 55 min"), closed);
    }

    #[test]
    fn two_categories_can_be_open_at_the_same_time() {
        let (screen, db) = (Screen::new(), coding());
        clicked(&screen, &db, "Projects: 55 min");
        let texts = clicked(&screen, &db, "LeetCode: 15 min");
        assert_eq!(texts[2..4], ["Code.exe: 45 min", "firefox.exe: 10 min"]);
        assert_eq!(texts[6..], ["firefox.exe: 15 min"]);
    }

    #[test]
    fn uncategorized_lists_window_titles_with_their_app() {
        let db = day(&[
            (5, "Uncategorized", FIREFOX, Some("News")),
            (30, "Projects", CODE, Some("main.rs")),
            (8, "Uncategorized", CODE, Some("News")),
            (6, "Uncategorized", FIREFOX, Some("News")),
            (0, "Uncategorized", None, None),
        ]);
        assert_eq!(
            clicked(&Screen::new(), &db, "Uncategorized: 19 min")[2..],
            [
                ARROW_DOWN,
                "Uncategorized: 19 min",
                "News (firefox.exe): 11 min",
                "News (Code.exe): 8 min",
                "No title (no app): under 1 min",
            ]
        );
    }

    #[test]
    fn a_window_without_a_title_or_a_known_app_says_so() {
        let db = day(&[
            (4, "Uncategorized", Some("explorer.exe"), None),
            (3, "Uncategorized", Some("game.exe"), Some("")),
            (2, "Uncategorized", None, Some("Settings")),
            (1, "Uncategorized", None, None),
        ]);
        assert_eq!(
            clicked(&Screen::new(), &db, "Uncategorized: 10 min")[2..],
            [
                "No title (explorer.exe): 4 min",
                "No title (game.exe): 3 min",
                "Settings (no app): 2 min",
                "No title (no app): 1 min",
            ]
        );
    }

    #[test]
    fn time_without_any_app_cannot_be_opened() {
        let db = day(&[
            (70, "Away", None, None),
            (30, "Device off", None, None),
            (20, "Work", None, None),
        ]);
        let screen = Screen::new();
        let lines = ["Away: 1 h 10 min", "Device off: 30 min", "Work: 20 min"];
        assert_eq!(shown(&screen, &db), lines);
        for line in lines {
            assert_eq!(clicked(&screen, &db, line), lines);
        }
    }

    #[test]
    fn time_without_an_app_is_listed_next_to_the_apps() {
        let db = day(&[
            (90, "Work", None, None),
            (10, "Work", CODE, Some("main.rs")),
        ]);
        assert_eq!(
            clicked(&Screen::new(), &db, "Work: 1 h 40 min")[2..],
            ["No app: 1 h 30 min", "Code.exe: 10 min"]
        );
    }

    #[test]
    fn an_open_category_stays_open_when_its_time_and_place_change() {
        let (screen, mut db) = (Screen::new(), coding());
        clicked(&screen, &db, "LeetCode: 15 min");
        track(&mut db, 70 * MINUTE, &[(45, "LeetCode", CODE, None)]);
        assert_eq!(
            shown(&screen, &db),
            [
                ARROW_DOWN,
                "LeetCode: 1 h 00 min",
                "Code.exe: 45 min",
                "firefox.exe: 15 min",
                ARROW_RIGHT,
                "Projects: 55 min",
            ]
        );
    }
}
