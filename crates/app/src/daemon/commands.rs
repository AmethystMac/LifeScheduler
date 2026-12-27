//! What a command from a window does to the stored day.

use anyhow::{Context as _, bail};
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
            focus_category,
        } => {
            state.start(*day_type, at)?;
            Ok(StoredDay {
                day_type: *day_type,
                focus_category: focus_category.clone(),
                started_at: at,
                work_ended_at: None,
            })
        }
        Command::EndWorkday => {
            state.end_workday(at)?;
            let day = stored.ok_or(DayError::NotStarted)?;
            Ok(StoredDay {
                work_ended_at: Some(at),
                ..day
            })
        }
        Command::Replan => bail!("planning is not available yet"),
    }
}

/// Repeats the steps of the stored day.
fn restore(date: NaiveDate, stored: Option<&StoredDay>) -> Result<DayState, DayError> {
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
mod tests {
    use lifescheduler_core::day::DayType;

    use super::*;

    fn date() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 21).unwrap()
    }

    fn start(day_type: DayType) -> Command {
        Command::StartDay {
            day_type,
            focus_category: Some("LeetCode".to_owned()),
        }
    }

    fn day(day_type: DayType, work_ended_at: Option<i64>) -> StoredDay {
        StoredDay {
            day_type,
            focus_category: Some("LeetCode".to_owned()),
            started_at: 100,
            work_ended_at,
        }
    }

    fn error(command: &Command, stored: Option<StoredDay>) -> String {
        apply(command, 200, date(), stored).unwrap_err().to_string()
    }

    #[test]
    fn starting_a_day_keeps_its_type_focus_and_time() {
        for day_type in [
            DayType::Wfh,
            DayType::Evening,
            DayType::Weekend,
            DayType::DayOff,
        ] {
            assert_eq!(
                apply(&start(day_type), 100, date(), None).unwrap(),
                day(day_type, None)
            );
        }
    }

    #[test]
    fn a_started_day_cannot_be_started_again() {
        for stored in [
            day(DayType::Evening, None),
            day(DayType::Wfh, None),
            day(DayType::Wfh, Some(150)),
        ] {
            assert_eq!(
                error(&start(DayType::Weekend), Some(stored)),
                "the day has already been started"
            );
        }
    }

    #[test]
    fn ending_the_workday_adds_only_the_time_it_ended() {
        assert_eq!(
            apply(
                &Command::EndWorkday,
                200,
                date(),
                Some(day(DayType::Wfh, None))
            )
            .unwrap(),
            day(DayType::Wfh, Some(200))
        );
    }

    #[test]
    fn ending_a_workday_that_is_not_there_is_refused() {
        for (stored, expected) in [
            (None, "the day has not been started yet"),
            (
                Some(day(DayType::Evening, None)),
                "only a day working from home has a workday to end",
            ),
            (
                Some(day(DayType::Wfh, Some(150))),
                "the workday has already been ended",
            ),
        ] {
            assert_eq!(error(&Command::EndWorkday, stored), expected);
        }
    }

    #[test]
    fn planning_again_is_refused_until_there_is_a_planner() {
        assert_eq!(
            error(&Command::Replan, Some(day(DayType::Wfh, None))),
            "planning is not available yet"
        );
    }
}
