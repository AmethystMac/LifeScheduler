//! Finds the window of another UI process.

use ::windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindow,
};
use ::windows::core::{HSTRING, w};

/// Brings the UI window called `title` to the front, restoring it if it is minimised. Returns
/// whether there is one.
pub fn bring_to_front(title: &str) -> bool {
    // The class every window of the UI toolkit has. Without it, a folder with the same name open
    // in Explorer could be found instead.
    let class = w!("Window Class");
    // SAFETY: both strings are null-terminated and outlive the call.
    let Ok(window) = (unsafe { FindWindowW(class, &HSTRING::from(title)) }) else {
        return false;
    };
    // SAFETY: these take no pointers, and a handle to a window that has closed since then only
    // makes them fail.
    unsafe {
        if IsIconic(window).as_bool() {
            let _ = ShowWindow(window, SW_RESTORE);
        }
        // Windows may refuse and flash the taskbar button instead; the window is still there.
        let _ = SetForegroundWindow(window);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_that_does_not_exist_is_not_found() {
        let title = format!("LifeScheduler test, no such window {}", std::process::id());
        assert!(!bring_to_front(&title));
    }
}
