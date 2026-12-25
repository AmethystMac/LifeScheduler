//! The kind of day being planned and tracked.

/// Chosen by the user when they start the day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DayType {
    /// Working from home: work from the configured start until the user ends the workday.
    Wfh,
    /// A weekday evening after a day at the office.
    Evening,
    Weekend,
    DayOff,
}
