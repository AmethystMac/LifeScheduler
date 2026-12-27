//! Scripted stand-ins for the operating system, for tests.

use std::cell::RefCell;
use std::time::Duration;

use lifescheduler_core::activity::Sample;

use super::{ActivityProbe, Notification, Notifier};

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
