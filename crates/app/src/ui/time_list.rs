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
#[path = "tests/time_list.rs"]
mod tests;
