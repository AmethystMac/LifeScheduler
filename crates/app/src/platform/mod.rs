//! Everything that talks to the operating system lives under this module, so the rest of the
//! app can be tested with fakes.

use lifescheduler_core::activity::Sample;

#[cfg(test)]
pub mod fake;
#[cfg(windows)]
pub mod windows;

/// Reads what the user is doing on the PC.
pub trait ActivityProbe {
    /// One reading, stamped with `now` (UTC Unix seconds).
    fn sample(&mut self, now: i64) -> anyhow::Result<Sample>;
}

/// A message for the user that pops up on the desktop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    pub title: String,
    pub body: String,
    pub on_click: ClickAction,
}

/// What clicking a notification does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClickAction {
    OpenConfigFile,
}

/// Shows notifications.
pub trait Notifier {
    /// Hands `notification` to the system, which decides when and whether it pops up.
    fn show(&self, notification: &Notification) -> anyhow::Result<()>;
}
