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
    /// Makes this one replace an earlier one with the same tag, so that they don't pile up.
    pub tag: Option<&'static str>,
}

/// What clicking a notification does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(
    clippy::enum_variant_names,
    reason = "so far, every click opens something"
)]
pub enum ClickAction {
    OpenConfigFile,
    /// Show the page of the window that starts the day.
    OpenStartDay,
    /// Show the page of the window that ends the workday.
    OpenEndWorkday,
    /// Show the Today page of the window.
    OpenToday,
}

/// Shows notifications.
pub trait Notifier {
    /// Hands `notification` to the system, which decides when and whether it pops up.
    fn show(&self, notification: &Notification) -> anyhow::Result<()>;
}

/// Starts the app when the user logs in.
pub trait Autostart {
    /// Whether the app really starts at the next login.
    fn is_enabled(&self) -> anyhow::Result<bool>;

    /// Whether `set` was ever used, also by an earlier run of the app.
    fn was_set(&self) -> anyhow::Result<bool>;

    /// Turns it on for the exe that is running now, or off.
    fn set(&self, on: bool) -> anyhow::Result<()>;
}
