//! Scripted stand-ins for the operating system, for tests.

use std::time::Duration;

use lifescheduler_core::activity::Sample;

use super::ActivityProbe;

/// Reports whatever the test last told it to.
#[derive(Debug)]
pub struct FakeProbe {
    pub exe: &'static str,
    pub title: &'static str,
    /// When the user last touched the keyboard or mouse; `None` means right now.
    pub last_input: Option<i64>,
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
            locked: false,
        })
    }
}
