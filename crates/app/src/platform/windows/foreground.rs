//! The window in front: its title, window class and the program that owns it.

use std::fmt;

use ::windows::Win32::Foundation::{CloseHandle, HWND};
use ::windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use ::windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId,
};
use ::windows::core::PWSTR;

/// What we know about the foreground window.
#[derive(Debug, Clone)]
pub struct Foreground {
    pub hwnd: HWND,
    pub title: String,
    pub class: String,
    /// File name of the owning program, e.g. `firefox.exe`. Some programs (games with
    /// anti-cheat, elevated apps) refuse to be opened, so this can fail on its own.
    pub exe: Result<String, ExeError>,
}

/// Why the program name of a window couldn't be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExeError {
    /// The Win32 call that failed.
    pub step: &'static str,
    /// Its HRESULT, e.g. `0x80070005` for "access denied".
    pub code: i32,
}

impl ExeError {
    fn new(step: &'static str, error: &::windows::core::Error) -> Self {
        Self {
            step,
            code: error.code().0,
        }
    }
}

impl fmt::Display for ExeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Cast keeps the bits so the code prints the way Windows documents it.
        write!(f, "{} failed (0x{:08X})", self.step, self.code as u32)
    }
}

/// Reads the foreground window, or `None` when there is none (e.g. while switching windows).
pub fn read() -> Option<Foreground> {
    // SAFETY: GetForegroundWindow has no preconditions.
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_invalid() {
        return None;
    }
    Some(Foreground {
        hwnd,
        title: window_title(hwnd),
        class: window_class(hwnd),
        exe: exe_of(hwnd),
    })
}

fn window_title(hwnd: HWND) -> String {
    let mut buf = [0u16; 512];
    // SAFETY: `buf` is writable for its whole length; the call writes at most that many units.
    let len = unsafe { GetWindowTextW(hwnd, &mut buf) };
    utf16_prefix(&buf, len)
}

fn window_class(hwnd: HWND) -> String {
    // Class names are at most 256 characters.
    let mut buf = [0u16; 257];
    // SAFETY: as in `window_title`.
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    utf16_prefix(&buf, len)
}

/// The first `len` units of `buf` as text; a failed call reports 0 or less.
fn utf16_prefix(buf: &[u16], len: i32) -> String {
    let len = usize::try_from(len).unwrap_or(0).min(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

fn exe_of(hwnd: HWND) -> Result<String, ExeError> {
    let mut pid = 0u32;
    // SAFETY: `pid` is a valid, writable u32 for the duration of the call.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid == 0 {
        return Err(ExeError::new(
            "GetWindowThreadProcessId",
            &::windows::core::Error::from_thread(),
        ));
    }
    // The "limited" right is the least we can ask for; it still fails for some protected games.
    // SAFETY: plain call with value arguments.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
        .map_err(|e| ExeError::new("OpenProcess", &e))?;
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: `buf` holds `len` writable units and `len` is a valid in/out u32.
    let queried = unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
    };
    // SAFETY: `process` came from OpenProcess above and is closed exactly once. A failed close
    // leaks one handle at worst, which doesn't change the answer.
    let _ = unsafe { CloseHandle(process) };
    queried.map_err(|e| ExeError::new("QueryFullProcessImageNameW", &e))?;
    let path = String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())]);
    exe_name_from_path(&path)
        .map(str::to_owned)
        .ok_or(ExeError {
            step: "QueryFullProcessImageNameW",
            code: 0,
        })
}

/// The file-name part of a full program path: `C:\Apps\Code.exe` → `Code.exe`.
pub fn exe_name_from_path(path: &str) -> Option<&str> {
    path.rsplit(['\\', '/'])
        .next()
        .filter(|name| !name.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exe_name_is_the_last_part_of_a_windows_path() {
        assert_eq!(
            exe_name_from_path(r"C:\Program Files\Mozilla Firefox\firefox.exe"),
            Some("firefox.exe")
        );
    }

    #[test]
    fn exe_name_without_folders_is_kept() {
        assert_eq!(exe_name_from_path("Spotify.exe"), Some("Spotify.exe"));
    }

    #[test]
    fn exe_name_of_an_empty_path_or_a_folder_is_none() {
        assert_eq!(exe_name_from_path(""), None);
        assert_eq!(exe_name_from_path(r"C:\Games\"), None);
    }

    #[test]
    fn exe_error_names_the_step_and_the_code_in_hex() {
        let err = ExeError {
            step: "OpenProcess",
            code: 0x8007_0005_u32 as i32,
        };
        assert_eq!(err.to_string(), "OpenProcess failed (0x80070005)");
    }

    #[test]
    fn reading_the_foreground_window_does_not_panic() {
        // A test runner may have no foreground window at all; both outcomes are fine.
        if let Some(fg) = read() {
            assert!(!fg.hwnd.is_invalid());
        }
    }
}
