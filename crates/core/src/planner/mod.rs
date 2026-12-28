//! Plans the day: first its shape (see [`template`]), then a category for every open slot (see
//! [`fill`]).

use crate::time::ClockTime;

pub mod fill;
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

/// A task without a time of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnytimeBlock {
    pub category: String,
    pub minutes: u32,
}
