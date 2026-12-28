//! Plans the day: first its shape (see [`template`]), then a category for every open slot (see
//! [`fill`]). When something gets in the way, the rest of the day is planned again (see
//! [`replan`]).

use std::fmt;

use crate::config::Settings;
use crate::time::ClockTime;

pub mod fill;
pub mod replan;
pub mod template;

/// What to do on one day.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    /// In order, without gaps or overlaps.
    pub blocks: Vec<Block>,
    /// Tasks that may be done whenever the user likes, so they have no block.
    pub anytime: Vec<AnytimeBlock>,
}

/// One planned stretch of time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub from: ClockTime,
    pub until: ClockTime,
    pub kind: BlockKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockKind {
    /// A block that is at the same time every day, by its name in the config (e.g. "dinner").
    Fixed(String),
    Work,
    /// Time for an allowance category (e.g. Games).
    Allowance(String),
    /// Time for a category with a weekly target.
    Task(String),
    /// Nothing is planned, but time is tracked as always.
    Free,
}

impl BlockKind {
    /// What to call the block when talking to the user, e.g. "Dinner".
    pub fn label(&self) -> String {
        match self {
            // The name of its key in the config, which is usually in lower case.
            Self::Fixed(name) => {
                let mut chars = name.chars();
                chars.next().map_or(String::new(), |first| {
                    first.to_uppercase().chain(chars).collect()
                })
            }
            Self::Allowance(category) | Self::Task(category) => category.clone(),
            Self::Work => "Work".to_owned(),
            Self::Free => "Free".to_owned(),
        }
    }
}

/// A task without a time of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnytimeBlock {
    pub category: String,
    pub minutes: u32,
}

/// Why a plan was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PlanReason {
    DayStart,
    WorkModeOff,
    /// The work of a workday is over.
    WorkEnd,
    ConfigReload,
    /// The user asked for it.
    Manual,
}

/// The length that planned times are a multiple of, in minutes.
fn step(settings: &Settings) -> u32 {
    settings.block_step_minutes.max(1)
}

/// The longest a task may be, in whole steps.
fn longest_task(settings: &Settings) -> u32 {
    let step = step(settings);
    (settings.block_max_minutes / step).max(1) * step
}

/// The first step of the clock, like a quarter hour, that is not before a minute of the day.
fn step_at_or_after(minutes_into_day: u32, settings: &Settings) -> u32 {
    // Steps count from midnight, the minutes of the day from its boundary.
    let boundary = u32::from(settings.day_boundary.minutes());
    (minutes_into_day + boundary).next_multiple_of(step(settings)) - boundary
}

/// The last step of the clock that is not after a minute of the day.
fn step_at_or_before(minutes_into_day: u32, settings: &Settings) -> u32 {
    let boundary = u32::from(settings.day_boundary.minutes());
    let step = step(settings);
    ((minutes_into_day + boundary) / step * step).saturating_sub(boundary)
}

/// For the log, e.g. `20:00-21:00 dinner`.
impl fmt::Display for Block {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match &self.kind {
            BlockKind::Fixed(name) | BlockKind::Allowance(name) | BlockKind::Task(name) => name,
            BlockKind::Work => "work",
            BlockKind::Free => "free",
        };
        write!(f, "{}-{} {name}", self.from, self.until)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_is_called_what_the_user_calls_it() {
        let label = |kind: BlockKind| kind.label();
        assert_eq!(label(BlockKind::Fixed("dinner".to_owned())), "Dinner");
        assert_eq!(label(BlockKind::Task("LeetCode".to_owned())), "LeetCode");
        assert_eq!(label(BlockKind::Allowance("Games".to_owned())), "Games");
        assert_eq!(label(BlockKind::Work), "Work");
        assert_eq!(label(BlockKind::Free), "Free");
    }

    #[test]
    fn a_category_is_written_as_in_the_config_and_a_strange_name_is_no_problem() {
        assert_eq!(BlockKind::Task("vim".to_owned()).label(), "vim");
        assert_eq!(BlockKind::Fixed("éclair".to_owned()).label(), "Éclair");
        assert_eq!(BlockKind::Fixed(String::new()).label(), "");
    }
}
