//! The user's Windows session: is the screen locked?

use ::windows::Win32::System::RemoteDesktop::{
    WTS_CURRENT_SESSION, WTS_SESSIONSTATE_LOCK, WTS_SESSIONSTATE_UNLOCK, WTSFreeMemory, WTSINFOEXW,
    WTSQuerySessionInformationW, WTSSessionInfoEx,
};
use ::windows::core::PWSTR;

/// Whether this session's screen is locked, or `None` when Windows can't tell.
pub fn is_locked() -> ::windows::core::Result<Option<bool>> {
    let mut buffer = PWSTR::null();
    let mut bytes = 0u32;
    // SAFETY: both out-pointers are valid; `None` means the local server.
    unsafe {
        WTSQuerySessionInformationW(
            None,
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &mut buffer,
            &mut bytes,
        )?
    };
    let enough = bytes as usize >= size_of::<WTSINFOEXW>();
    let locked = if !buffer.is_null() && enough {
        // SAFETY: for WTSSessionInfoEx the buffer holds a WTSINFOEXW (size checked above), and
        // level 1 is the only level Windows defines, so reading that union member is sound.
        let info = unsafe { &*buffer.0.cast::<WTSINFOEXW>() };
        if info.Level == 1 {
            // SAFETY: see above.
            locked_from_session_flags(unsafe { info.Data.WTSInfoExLevel1.SessionFlags })
        } else {
            None
        }
    } else {
        None
    };
    // SAFETY: `buffer` was allocated by WTSQuerySessionInformationW and is freed exactly once,
    // after the last read from it.
    unsafe { WTSFreeMemory(buffer.0.cast()) };
    Ok(locked)
}

/// Reads the lock state out of the session flags returned by `WTSQuerySessionInformationW`.
pub fn locked_from_session_flags(flags: i32) -> Option<bool> {
    match u32::try_from(flags).ok()? {
        WTS_SESSIONSTATE_LOCK => Some(true),
        WTS_SESSIONSTATE_UNLOCK => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_flag_means_locked() {
        assert_eq!(locked_from_session_flags(0), Some(true));
    }

    #[test]
    fn unlock_flag_means_unlocked() {
        assert_eq!(locked_from_session_flags(1), Some(false));
    }

    #[test]
    fn unknown_flag_means_we_cannot_tell() {
        assert_eq!(locked_from_session_flags(-1), None);
        assert_eq!(locked_from_session_flags(7), None);
    }

    #[test]
    fn querying_the_lock_state_succeeds() {
        is_locked().unwrap();
    }
}
