//! Scripted stand-ins for the operating system, for tests.

use std::cell::{Cell, RefCell};
use std::time::Duration;

use lifescheduler_core::activity::Sample;

use super::{ActivityProbe, Autostart, Notification, Notifier};

/// Reports whatever the test last told it to.
#[derive(Debug)]
pub struct FakeProbe {
    pub exe: &'static str,
    pub title: &'static str,
    /// When the user last touched the keyboard or mouse; `None` means right now.
    pub last_input: Option<i64>,
    pub locked: bool,
    /// Makes every reading fail.
    pub broken: bool,
}

impl FakeProbe {
    /// The user is working in the window `title` of `exe`.
    pub fn using(exe: &'static str, title: &'static str) -> Self {
        Self {
            exe,
            title,
            last_input: None,
            locked: false,
            broken: false,
        }
    }
}

impl ActivityProbe for FakeProbe {
    fn sample(&mut self, now: i64) -> anyhow::Result<Sample> {
        anyhow::ensure!(!self.broken, "the fake probe is broken");
        let idle = self.last_input.map_or(0, |input| now.abs_diff(input));
        Ok(Sample {
            at: now,
            exe: Some(self.exe.to_owned()),
            title: Some(self.title.to_owned()),
            idle_for: Duration::from_secs(idle),
            fullscreen: false,
            video_playing: false,
            locked: self.locked,
        })
    }
}

/// Remembers every notification it was asked to show.
#[derive(Debug, Default)]
pub struct FakeNotifier {
    pub shown: RefCell<Vec<Notification>>,
    /// Makes every attempt fail, after remembering it.
    pub broken: bool,
}

impl Notifier for FakeNotifier {
    fn show(&self, notification: &Notification) -> anyhow::Result<()> {
        self.shown.borrow_mut().push(notification.clone());
        anyhow::ensure!(!self.broken, "the fake notifier is broken");
        Ok(())
    }
}

/// Remembers whether the app starts at login, and every attempt to change that.
#[derive(Debug, Default)]
pub struct FakeAutostart {
    pub enabled: Cell<bool>,
    pub was_set: Cell<bool>,
    pub calls: RefCell<Vec<bool>>,
    /// Makes every question fail.
    pub unreadable: bool,
    /// Makes every attempt to change it fail, after remembering it.
    pub read_only: bool,
}

impl Autostart for FakeAutostart {
    fn is_enabled(&self) -> anyhow::Result<bool> {
        anyhow::ensure!(!self.unreadable, "the fake autostart is unreadable");
        Ok(self.enabled.get())
    }

    fn was_set(&self) -> anyhow::Result<bool> {
        anyhow::ensure!(!self.unreadable, "the fake autostart is unreadable");
        Ok(self.was_set.get())
    }

    fn set(&self, on: bool) -> anyhow::Result<()> {
        self.calls.borrow_mut().push(on);
        anyhow::ensure!(!self.read_only, "the fake autostart is read-only");
        self.enabled.set(on);
        self.was_set.set(true);
        Ok(())
    }
}
