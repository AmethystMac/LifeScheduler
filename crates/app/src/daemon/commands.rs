//! What a command from a window does to the stored day.

use anyhow::Context as _;
use chrono::NaiveDate;
use lifescheduler_core::day::{DayError, DayState};
use lifescheduler_storage::{Command, StoredDay};

/// The day after carrying out `command`, asked for at `at`. `stored` is the day so far, `None` if
/// the user hasn't started it. An error means that nothing changes.
pub fn apply(
    command: &Command,
    at: i64,
    date: NaiveDate,
    stored: Option<StoredDay>,
) -> anyhow::Result<StoredDay> {
    let mut state = restore(date, stored.as_ref()).context("restoring the stored day")?;
    match command {
        Command::StartDay {
            day_type,
            priority,
            work_done,
        } => {
            state.start(*day_type, at)?;
            if *work_done {
                state.end_workday(at)?;
            }
            Ok(StoredDay {
                day_type: *day_type,
                priority: priority.clone(),
                started_at: at,
                work_ended_at: work_done.then_some(at),
            })
        }
        Command::EndWorkday { priority } => {
            state.end_workday(at)?;
            let day = stored.ok_or(DayError::NotStarted)?;
            Ok(StoredDay {
                priority: priority.clone().or(day.priority),
                work_ended_at: Some(at),
                ..day
            })
        }
        // The day itself stays as it is.
        Command::Replan => Ok(stored.ok_or(DayError::NotStarted)?),
    }
}

/// Repeats the steps of the stored day.
pub fn restore(date: NaiveDate, stored: Option<&StoredDay>) -> Result<DayState, DayError> {
    let mut state = DayState::new(date);
    if let Some(day) = stored {
        state.start(day.day_type, day.started_at)?;
        if let Some(ended_at) = day.work_ended_at {
            state.end_workday(ended_at)?;
        }
    }
    Ok(state)
}

#[cfg(test)]
#[path = "tests/commands.rs"]
mod tests;
