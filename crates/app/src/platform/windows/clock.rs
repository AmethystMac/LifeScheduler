//! The local wall clock, for human-readable times.

use ::windows::Win32::System::SystemInformation::GetLocalTime;

/// The local time of day as `HH:MM:SS`.
pub fn local_time_of_day() -> String {
    // SAFETY: GetLocalTime has no preconditions.
    let t = unsafe { GetLocalTime() };
    format!("{:02}:{:02}:{:02}", t.wHour, t.wMinute, t.wSecond)
}

#[cfg(test)]
#[path = "tests/clock.rs"]
mod tests;
