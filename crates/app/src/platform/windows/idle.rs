//! How long since the last keyboard or mouse input. Controllers don't count: Windows doesn't
//! report gamepad input here.

use std::time::Duration;

use ::windows::Win32::System::SystemInformation::GetTickCount64;
use ::windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

/// Time since the last keyboard or mouse input in this session.
pub fn idle_for() -> ::windows::core::Result<Duration> {
    let mut info = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: `info` is a valid LASTINPUTINFO with `cbSize` set, as the call requires.
    unsafe { GetLastInputInfo(&mut info) }.ok()?;
    // SAFETY: GetTickCount64 has no preconditions.
    let now = unsafe { GetTickCount64() };
    Ok(Duration::from_millis(idle_millis(now, info.dwTime)))
}

/// Milliseconds between the last input and now. The last-input time is a 32-bit tick count
/// that wraps every 49.7 days, so only the low 32 bits of `now_ms` are compared.
pub fn idle_millis(now_ms: u64, last_input_ms: u32) -> u64 {
    // Truncating to the low 32 bits is the point: both values then share the same wrap.
    u64::from((now_ms as u32).wrapping_sub(last_input_ms))
}

#[cfg(test)]
#[path = "tests/idle.rs"]
mod tests;
