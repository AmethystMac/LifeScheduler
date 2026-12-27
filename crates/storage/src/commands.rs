//! Requests from a window to the daemon. A window never changes the data itself: it adds a
//! command, and the daemon carries it out.

use std::path::Path;

use chrono::NaiveDate;
use lifescheduler_core::day::DayType;
use rusqlite::{Connection, OpenFlags, params};
use serde_json::{Value, json};

use crate::days::{day_type_from_text, day_type_to_text, save_day};
use crate::{BUSY_TIMEOUT, Db, StorageError, StoredDay, migrations};

const START_DAY: &str = "start_day";
const END_WORKDAY: &str = "end_workday";
const REPLAN: &str = "replan";

/// Something a window asks the daemon to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    StartDay {
        day_type: DayType,
        /// The category to put first today, if any.
        focus_category: Option<String>,
    },
    /// The workday of a WFH day is over.
    EndWorkday,
    /// Plan the rest of the day again.
    Replan,
}

/// Why a stored command makes no sense.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CommandError {
    #[error("unknown command {0:?}")]
    UnknownKind(String),
    #[error("the details of {kind} are unreadable: {problem}")]
    BadPayload { kind: &'static str, problem: String },
}

/// A command that has not been carried out yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingCommand {
    pub id: i64,
    /// When the user asked for it, in UTC Unix seconds.
    pub created_at: i64,
    /// One unreadable command must not hide the others, so each has a result of its own.
    pub command: Result<Command, CommandError>,
}

/// Adds `command`, asked for at `at` (UTC Unix seconds), to the daemon's database file. The
/// database is never created or migrated here. This is the only way for a window to write.
pub fn send_command(path: &Path, at: i64, command: &Command) -> Result<(), StorageError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(path, flags)?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    migrations::check_up_to_date(&conn)?;
    insert(&conn, at, command)
}

impl Db {
    /// Adds `command`, asked for at `at` (UTC Unix seconds).
    pub fn add_command(&mut self, at: i64, command: &Command) -> Result<(), StorageError> {
        insert(&self.conn, at, command)
    }

    /// The commands still to be carried out, oldest first.
    pub fn pending_commands(&self) -> Result<Vec<PendingCommand>, StorageError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, created_at, kind, payload FROM command
             WHERE processed_at IS NULL ORDER BY id",
        )?;
        let mut rows = stmt.query([])?;
        let mut commands = Vec::new();
        while let Some(row) = rows.next()? {
            let (kind, payload): (String, String) = (row.get(2)?, row.get(3)?);
            commands.push(PendingCommand {
                id: row.get(0)?,
                created_at: row.get(1)?,
                command: command_from_text(kind, &payload),
            });
        }
        Ok(commands)
    }

    /// Saves `day`, the result of the pending command `id`, and marks the command as done at `at`.
    /// Both happen or neither does, so a command never counts twice.
    pub fn complete_command(
        &mut self,
        id: i64,
        at: i64,
        date: NaiveDate,
        day: &StoredDay,
    ) -> Result<(), StorageError> {
        // Dropping the transaction on an error undoes all of it.
        let tx = self.conn.transaction()?;
        save_day(&tx, date, day)?;
        mark_processed(&tx, id, at, None)?;
        tx.commit()?;
        Ok(())
    }

    /// Marks the pending command `id` as handled at `at`, but failed because of `error`.
    pub fn fail_command(&mut self, id: i64, at: i64, error: &str) -> Result<(), StorageError> {
        mark_processed(&self.conn, id, at, Some(error))
    }
}

fn insert(conn: &Connection, at: i64, command: &Command) -> Result<(), StorageError> {
    let (kind, payload) = command_to_text(command);
    conn.execute(
        "INSERT INTO command (created_at, kind, payload) VALUES (?1, ?2, ?3)",
        params![at, kind, payload],
    )?;
    Ok(())
}

fn mark_processed(
    conn: &Connection,
    id: i64,
    at: i64,
    error: Option<&str>,
) -> Result<(), StorageError> {
    let changed = conn.execute(
        "UPDATE command SET processed_at = ?2, error = ?3
         WHERE id = ?1 AND processed_at IS NULL",
        params![id, at, error],
    )?;
    if changed == 0 {
        return Err(StorageError::CommandNotPending(id));
    }
    Ok(())
}

/// The kind and the JSON payload to store for `command`.
fn command_to_text(command: &Command) -> (&'static str, String) {
    let (kind, payload) = match command {
        Command::StartDay {
            day_type,
            focus_category,
        } => (
            START_DAY,
            json!({
                "day_type": day_type_to_text(*day_type),
                "focus_category": focus_category,
            }),
        ),
        Command::EndWorkday => (END_WORKDAY, json!({})),
        Command::Replan => (REPLAN, json!({})),
    };
    (kind, payload.to_string())
}

fn command_from_text(kind: String, payload: &str) -> Result<Command, CommandError> {
    match kind.as_str() {
        START_DAY => start_day_from_json(payload).map_err(|problem| CommandError::BadPayload {
            kind: START_DAY,
            problem,
        }),
        END_WORKDAY => Ok(Command::EndWorkday),
        REPLAN => Ok(Command::Replan),
        _ => Err(CommandError::UnknownKind(kind)),
    }
}

/// Reads the payload of a start-day command. The error says what is wrong with it.
fn start_day_from_json(payload: &str) -> Result<Command, String> {
    let payload: Value = serde_json::from_str(payload).map_err(|e| e.to_string())?;
    let day_type = payload
        .get("day_type")
        .and_then(Value::as_str)
        .ok_or("day_type is missing or not a text")?;
    let focus_category = match payload.get("focus_category") {
        None | Some(Value::Null) => None,
        Some(Value::String(name)) => Some(name.clone()),
        Some(_) => return Err("focus_category is not a text".to_owned()),
    };
    Ok(Command::StartDay {
        day_type: day_type_from_text(day_type.to_owned()).map_err(|e| e.to_string())?,
        focus_category,
    })
}
