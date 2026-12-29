//! Lets one UI process tell the one that has the window open which page to show.

use ::windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_FAILED, WAIT_OBJECT_0};
use ::windows::Win32::System::Threading::{
    CreateEventW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, SetEvent, WaitForMultipleObjects,
};
use ::windows::core::{Error, HSTRING};

/// The start of every signal's name. `Local\` scopes it to the user's session.
const PREFIX: &str = r"Local\LifeScheduler.Ui.Page.";

/// The signals of a set of pages, listened to by the process with the window.
pub struct PageSignals {
    events: Vec<HANDLE>,
}

// SAFETY: event handles belong to the process, not to a thread.
unsafe impl Send for PageSignals {}

impl PageSignals {
    /// Starts listening for these pages. From now on [`send`] finds them.
    pub fn listen(pages: &[&str]) -> ::windows::core::Result<Self> {
        // Grows one by one, so that dropping it after an error closes what was created so far.
        let mut signals = Self { events: Vec::new() };
        for page in pages {
            // Resets itself once a wait has seen it.
            // SAFETY: the name is a null-terminated string that outlives the call, and `None` asks
            // for default security attributes.
            let event = unsafe { CreateEventW(None, false, false, &event_name(page))? };
            signals.events.push(event);
        }
        Ok(signals)
    }

    /// Waits until one of the pages is asked for and returns its index.
    pub fn wait(&self) -> ::windows::core::Result<usize> {
        // SAFETY: the handles stay open as long as `self` does.
        let result = unsafe { WaitForMultipleObjects(&self.events, false, INFINITE) };
        if result == WAIT_FAILED {
            return Err(Error::from_thread());
        }
        Ok((result.0 - WAIT_OBJECT_0.0) as usize)
    }
}

impl Drop for PageSignals {
    fn drop(&mut self) {
        for &event in &self.events {
            // SAFETY: each handle is owned by this value and closed only here. Nothing useful can
            // be done if that fails.
            let _ = unsafe { CloseHandle(event) };
        }
    }
}

fn event_name(page: &str) -> HSTRING {
    HSTRING::from(format!("{PREFIX}{page}"))
}

/// Asks the process that listens for `page` to show it. Returns whether there is one.
pub fn send(page: &str) -> bool {
    // SAFETY: the name is a null-terminated string that outlives the call.
    let Ok(event) = (unsafe { OpenEventW(EVENT_MODIFY_STATE, false, &event_name(page)) }) else {
        return false;
    };
    // SAFETY: `event` was just opened and is closed exactly once, after its last use.
    unsafe {
        let sent = SetEvent(event).is_ok();
        let _ = CloseHandle(event);
        sent
    }
}

#[cfg(test)]
#[path = "tests/page_signal.rs"]
mod tests;
