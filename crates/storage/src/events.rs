//! Records when the app and the PC start, stop, sleep, wake, lock and unlock.

use rusqlite::params;

use crate::{Db, StorageError};

/// Something that happened to the app or the PC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SystemEvent {
    AppStart,
    AppStop,
    Suspend,
    Resume,
    Lock,
    Unlock,
    Logon,
    Logoff,
    ConfigReload,
}

impl Db {
    /// Saves that `event` happened at `at` (UTC Unix seconds).
    pub fn record_event(&mut self, at: i64, event: SystemEvent) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT INTO system_event (at, kind) VALUES (?1, ?2)",
            params![at, event_to_text(event)],
        )?;
        Ok(())
    }

    /// Every event at or after `from`, in the order they were recorded.
    pub fn events_since(&self, from: i64) -> Result<Vec<(i64, SystemEvent)>, StorageError> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT at, kind FROM system_event WHERE at >= ?1 ORDER BY id")?;
        let mut rows = stmt.query([from])?;
        let mut events = Vec::new();
        while let Some(row) = rows.next()? {
            events.push((row.get(0)?, event_from_text(row.get(1)?)?));
        }
        Ok(events)
    }
}

fn event_to_text(event: SystemEvent) -> &'static str {
    match event {
        SystemEvent::AppStart => "app_start",
        SystemEvent::AppStop => "app_stop",
        SystemEvent::Suspend => "suspend",
        SystemEvent::Resume => "resume",
        SystemEvent::Lock => "lock",
        SystemEvent::Unlock => "unlock",
        SystemEvent::Logon => "logon",
        SystemEvent::Logoff => "logoff",
        SystemEvent::ConfigReload => "config_reload",
    }
}

fn event_from_text(text: String) -> Result<SystemEvent, StorageError> {
    match text.as_str() {
        "app_start" => Ok(SystemEvent::AppStart),
        "app_stop" => Ok(SystemEvent::AppStop),
        "suspend" => Ok(SystemEvent::Suspend),
        "resume" => Ok(SystemEvent::Resume),
        "lock" => Ok(SystemEvent::Lock),
        "unlock" => Ok(SystemEvent::Unlock),
        "logon" => Ok(SystemEvent::Logon),
        "logoff" => Ok(SystemEvent::Logoff),
        "config_reload" => Ok(SystemEvent::ConfigReload),
        _ => Err(StorageError::UnreadableValue {
            column: "kind",
            value: text,
        }),
    }
}
