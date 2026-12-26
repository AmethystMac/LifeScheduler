//! Takes one full reading of what the user is doing.

use std::collections::HashSet;
use std::fmt::Display;

use anyhow::Context;
use lifescheduler_core::activity::Sample;
use tracing::warn;

use super::{foreground, idle, media, session};
use crate::platform::ActivityProbe;

/// The real probe, built on the readers in this folder.
#[derive(Debug, Default)]
pub struct WindowsProbe {
    /// Readers that have failed before, so each problem is logged once and not every reading.
    reported: HashSet<&'static str>,
}

impl WindowsProbe {
    /// The value, or `fallback` when reading `what` failed: the rest of the reading is still
    /// worth having.
    fn or_else<T, E: Display>(
        &mut self,
        what: &'static str,
        value: Result<T, E>,
        fallback: T,
    ) -> T {
        value.unwrap_or_else(|e| {
            if self.reported.insert(what) {
                warn!("could not read {what} (logged only the first time): {e}");
            }
            fallback
        })
    }
}

impl ActivityProbe for WindowsProbe {
    fn sample(&mut self, now: i64) -> anyhow::Result<Sample> {
        // Without the idle time there's no telling whether anyone is there.
        let idle_for = idle::idle_for().context("reading the idle time")?;
        let window = foreground::read();

        let covers_monitor = match &window {
            Some(w) => {
                let covers = media::window_is_fullscreen(w.hwnd, &w.class);
                self.or_else("the window size", covers, false)
            }
            None => false,
        };
        let shell_says = media::notification_state().map(|state| media::means_fullscreen(&state));
        let shell_says = self.or_else("the full-screen state", shell_says, false);
        let video = media::system_execution_state().map(media::display_required);
        let locked = session::is_locked();

        let (exe, title) = match window {
            // Some games don't let their program name be read; the title has to do then.
            Some(w) => (w.exe.ok(), Some(w.title).filter(|t| !t.is_empty())),
            None => (None, None),
        };
        Ok(Sample {
            at: now,
            exe,
            title,
            idle_for,
            fullscreen: covers_monitor || shell_says,
            video_playing: self.or_else("the display state", video, false),
            locked: self
                .or_else("the lock state", locked, None)
                .unwrap_or(false),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_real_reading_succeeds_and_carries_the_given_time() {
        let sample = WindowsProbe::default().sample(1_234).unwrap();
        assert_eq!(sample.at, 1_234);
        // The test machine may have no window in front; an empty name is never reported.
        assert_ne!(sample.exe.as_deref(), Some(""));
        assert_ne!(sample.title.as_deref(), Some(""));
    }

    #[test]
    fn a_failed_reader_uses_the_fallback() {
        let mut probe = WindowsProbe::default();
        assert!(probe.or_else("a test", Ok::<_, String>(true), false));
        assert!(!probe.or_else("a test", Err("broken"), false));
    }
}
