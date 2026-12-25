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
mod tests {
    use super::*;

    #[test]
    fn idle_is_the_difference_between_now_and_the_last_input() {
        assert_eq!(idle_millis(10_000, 7_000), 3_000);
    }

    #[test]
    fn input_right_now_means_zero_idle() {
        assert_eq!(idle_millis(5_000, 5_000), 0);
    }

    #[test]
    fn idle_survives_the_32_bit_tick_wrap() {
        // 49.7 days after boot the 32-bit counter starts again at 0, the 64-bit one doesn't.
        let now = (1_u64 << 32) + 5;
        let last_input = u32::MAX - 4;
        assert_eq!(idle_millis(now, last_input), 10);
    }

    #[test]
    fn idle_for_succeeds_with_a_plausible_value() {
        // The test runner may never have had input; the call must still succeed.
        let idle = idle_for().unwrap();
        assert!(idle < Duration::from_secs(50 * 24 * 3600));
    }
}
