//! Saves tracked spans and reads them back, as a list or as totals.

use chrono::NaiveDate;
use lifescheduler_core::activity::ActivityState;
use lifescheduler_core::classify::UNCATEGORIZED;
use lifescheduler_core::spans::Span;
use rusqlite::{Row, params};

use crate::{Db, StorageError};

/// Time spent in one category.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CategoryTotal {
    pub category: String,
    pub seconds: i64,
}

/// Time spent in one app within a category.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppTotal {
    pub category: String,
    /// `None` for time without a known app, e.g. Away.
    pub exe: Option<String>,
    pub seconds: i64,
}

/// Time spent in one window, by its title.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TitleTotal {
    pub exe: Option<String>,
    pub title: Option<String>,
    pub seconds: i64,
}

impl Db {
    /// Saves spans, all of them or none. A span whose start is already stored replaces the
    /// stored one: until a span closes, everything but its start can still change.
    pub fn save_spans(&mut self, spans: &[Span]) -> Result<(), StorageError> {
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO span
                   (logical_date, start_at, end_at, state, category, exe, title, rule)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT (start_at) DO UPDATE SET
                   logical_date = excluded.logical_date,
                   end_at       = excluded.end_at,
                   state        = excluded.state,
                   category     = excluded.category,
                   exe          = excluded.exe,
                   title        = excluded.title,
                   rule         = excluded.rule",
            )?;
            for span in spans {
                stmt.execute(params![
                    span.logical_date.to_string(),
                    span.start_at,
                    span.end_at,
                    state_to_text(span.state),
                    span.category,
                    span.exe,
                    span.title,
                    span.rule,
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Every span of a logical date, oldest first.
    pub fn spans_on(&self, date: NaiveDate) -> Result<Vec<Span>, StorageError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT start_at, end_at, state, category, exe, title, rule
             FROM span WHERE logical_date = ?1 ORDER BY start_at",
        )?;
        let mut rows = stmt.query([date.to_string()])?;
        let mut spans = Vec::new();
        while let Some(row) = rows.next()? {
            spans.push(Span {
                logical_date: date,
                start_at: row.get(0)?,
                end_at: row.get(1)?,
                state: state_from_text(row.get(2)?)?,
                category: row.get(3)?,
                exe: row.get(4)?,
                title: row.get(5)?,
                rule: row.get(6)?,
            });
        }
        Ok(spans)
    }

    /// When the latest stored span ends, or `None` when nothing is stored.
    pub fn last_span_end(&self) -> Result<Option<i64>, StorageError> {
        Ok(self
            .conn
            .query_row("SELECT MAX(end_at) FROM span", [], |row| row.get(0))?)
    }

    /// Time per category on a logical date, longest first.
    pub fn category_totals(&self, date: NaiveDate) -> Result<Vec<CategoryTotal>, StorageError> {
        self.totals(
            "SELECT category, SUM(end_at - start_at) AS seconds
             FROM span WHERE logical_date = ?1
             GROUP BY category ORDER BY seconds DESC, category",
            &[&date.to_string()],
            |row| {
                Ok(CategoryTotal {
                    category: row.get(0)?,
                    seconds: row.get(1)?,
                })
            },
        )
    }

    /// Time per category and app on a logical date, longest first.
    pub fn app_totals(&self, date: NaiveDate) -> Result<Vec<AppTotal>, StorageError> {
        self.totals(
            "SELECT category, exe, SUM(end_at - start_at) AS seconds
             FROM span WHERE logical_date = ?1
             GROUP BY category, exe ORDER BY seconds DESC, category, exe",
            &[&date.to_string()],
            |row| {
                Ok(AppTotal {
                    category: row.get(0)?,
                    exe: row.get(1)?,
                    seconds: row.get(2)?,
                })
            },
        )
    }

    /// Time per window that no rule claimed on a logical date, longest first.
    pub fn uncategorized_titles(&self, date: NaiveDate) -> Result<Vec<TitleTotal>, StorageError> {
        self.totals(
            "SELECT exe, title, SUM(end_at - start_at) AS seconds
             FROM span WHERE logical_date = ?1 AND category = ?2
             GROUP BY exe, title ORDER BY seconds DESC, exe, title",
            &[&date.to_string(), UNCATEGORIZED],
            |row| {
                Ok(TitleTotal {
                    exe: row.get(0)?,
                    title: row.get(1)?,
                    seconds: row.get(2)?,
                })
            },
        )
    }

    fn totals<T>(
        &self,
        sql: &str,
        params: &[&str],
        read: impl FnMut(&Row<'_>) -> rusqlite::Result<T>,
    ) -> Result<Vec<T>, StorageError> {
        let mut stmt = self.conn.prepare_cached(sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(params), read)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

fn state_to_text(state: ActivityState) -> &'static str {
    match state {
        ActivityState::Active => "active",
        ActivityState::IdleCounted => "idle_counted",
        ActivityState::Away => "away",
        ActivityState::WorkMode => "work_mode",
        ActivityState::DeviceOff => "device_off",
    }
}

fn state_from_text(text: String) -> Result<ActivityState, StorageError> {
    match text.as_str() {
        "active" => Ok(ActivityState::Active),
        "idle_counted" => Ok(ActivityState::IdleCounted),
        "away" => Ok(ActivityState::Away),
        "work_mode" => Ok(ActivityState::WorkMode),
        "device_off" => Ok(ActivityState::DeviceOff),
        _ => Err(StorageError::UnreadableValue {
            column: "state",
            value: text,
        }),
    }
}
