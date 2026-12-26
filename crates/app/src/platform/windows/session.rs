//! The user's Windows session: is the screen locked, and what happens to it (lock, sleep,
//! shutdown).

use ::windows::Win32::Foundation::{
    ERROR_CLASS_ALREADY_EXISTS, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM,
};
use ::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use ::windows::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTS_CURRENT_SESSION, WTS_SESSIONSTATE_LOCK, WTS_SESSIONSTATE_UNLOCK,
    WTSFreeMemory, WTSINFOEXW, WTSQuerySessionInformationW, WTSRegisterSessionNotification,
    WTSSessionInfoEx, WTSUnRegisterSessionNotification,
};
use ::windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetWindowLongPtrW,
    PBT_APMRESUMEAUTOMATIC, PBT_APMSUSPEND, RegisterClassW, SetWindowLongPtrW, WINDOW_EX_STYLE,
    WM_ENDSESSION, WM_POWERBROADCAST, WM_WTSSESSION_CHANGE, WNDCLASSW, WS_OVERLAPPED,
    WTS_SESSION_LOCK, WTS_SESSION_LOGOFF, WTS_SESSION_LOGON, WTS_SESSION_UNLOCK,
};
use ::windows::core::{Error, PCWSTR, PWSTR, w};
use tracing::warn;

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

/// Something that happened to the user's session or the PC's power.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionEvent {
    Lock,
    Unlock,
    Logon,
    Logoff,
    Suspend,
    Resume,
    /// Windows is shutting down or logging off and may end this process as soon as the
    /// handler returns.
    Ending,
}

type Handler = Box<dyn Fn(SessionEvent)>;

const WINDOW_CLASS: PCWSTR = w!("LifeScheduler.SessionWatcher");

/// A hidden window through which Windows reports session and power changes. It hears them only
/// while its thread runs a message loop. Dropping it destroys the window.
pub struct SessionWatcher {
    hwnd: HWND,
    /// Made by `Box::into_raw`; the window procedure reads it through the window's user data.
    handler: *mut Handler,
}

impl SessionWatcher {
    /// Calls `on_event` on this thread for every event. The handler for
    /// [`SessionEvent::Ending`] must do all its work before it returns.
    pub fn new(on_event: impl Fn(SessionEvent) + 'static) -> ::windows::core::Result<Self> {
        // SAFETY: `None` asks for this program's own module, which always exists.
        let instance: HINSTANCE = unsafe { GetModuleHandleW(None)? }.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: WINDOW_CLASS,
            ..Default::default()
        };
        // SAFETY: `class` is valid and its name is a static string.
        if unsafe { RegisterClassW(&class) } == 0 {
            let error = Error::from_thread();
            // The class outlives its windows, so it is already there the second time.
            if error.code() != ERROR_CLASS_ALREADY_EXISTS.to_hresult() {
                return Err(error);
            }
        }
        // A normal top-level window that is never shown. A message-only window would be
        // simpler, but Windows doesn't send those the sleep and shutdown messages.
        // SAFETY: the class was registered above; no pointers are passed on.
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                WINDOW_CLASS,
                w!("LifeScheduler"),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance),
                None,
            )?
        };
        let handler: *mut Handler = Box::into_raw(Box::new(Box::new(on_event)));
        // SAFETY: `hwnd` is our own window, and `handler` stays valid until `drop` has
        // destroyed it.
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, handler as isize) };
        // SAFETY: `hwnd` is a valid window of this thread.
        if let Err(e) = unsafe { WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) } {
            // Tracking still works: every reading asks for the lock state itself.
            warn!("lock and unlock events won't be recorded: {e}");
        }
        Ok(Self { hwnd, handler })
    }
}

impl Drop for SessionWatcher {
    fn drop(&mut self) {
        // SAFETY: the window belongs to this thread (the raw pointers keep this type from
        // moving to another one) and is destroyed exactly once.
        let destroyed = unsafe {
            // Fails when registering failed, which was already logged.
            let _ = WTSUnRegisterSessionNotification(self.hwnd);
            DestroyWindow(self.hwnd)
        };
        match destroyed {
            // SAFETY: the pointer came from Box::into_raw, and the window that used it is gone.
            Ok(()) => drop(unsafe { Box::from_raw(self.handler) }),
            // The window may still call the handler, so leaking it is the safe choice.
            Err(e) => warn!("could not destroy the session window: {e}"),
        }
    }
}

/// Handles every message sent to the hidden window.
///
/// # Safety
/// Only Windows calls this, for windows of [`WINDOW_CLASS`]. Their user data is either 0 or the
/// handler stored by [`SessionWatcher::new`].
unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if let Some(event) = session_event(message, wparam) {
        // SAFETY: see above; the handler outlives the window, and it is only ever shared.
        let handler =
            unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Handler).as_ref() };
        if let Some(handler) = handler {
            handler(event);
        }
    }
    // SAFETY: passes on exactly what Windows gave us.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

/// The event a window message stands for, if it is one we care about.
fn session_event(message: u32, wparam: WPARAM) -> Option<SessionEvent> {
    let code = u32::try_from(wparam.0).ok()?;
    match (message, code) {
        (WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK) => Some(SessionEvent::Lock),
        (WM_WTSSESSION_CHANGE, WTS_SESSION_UNLOCK) => Some(SessionEvent::Unlock),
        (WM_WTSSESSION_CHANGE, WTS_SESSION_LOGON) => Some(SessionEvent::Logon),
        (WM_WTSSESSION_CHANGE, WTS_SESSION_LOGOFF) => Some(SessionEvent::Logoff),
        (WM_POWERBROADCAST, PBT_APMSUSPEND) => Some(SessionEvent::Suspend),
        // Sent on every wake-up; the other resume message only comes when a person caused it.
        (WM_POWERBROADCAST, PBT_APMRESUMEAUTOMATIC) => Some(SessionEvent::Resume),
        // 0 means another program stopped the shutdown.
        (WM_ENDSESSION, 1..) => Some(SessionEvent::Ending),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use ::windows::Win32::UI::WindowsAndMessaging::{
        PBT_APMPOWERSTATUSCHANGE, PBT_APMRESUMESUSPEND, SendMessageW, WM_QUERYENDSESSION,
    };

    use super::*;

    #[test]
    fn session_messages_become_events() {
        let session = |code: u32| session_event(WM_WTSSESSION_CHANGE, WPARAM(code as usize));
        assert_eq!(session(WTS_SESSION_LOCK), Some(SessionEvent::Lock));
        assert_eq!(session(WTS_SESSION_UNLOCK), Some(SessionEvent::Unlock));
        assert_eq!(session(WTS_SESSION_LOGON), Some(SessionEvent::Logon));
        assert_eq!(session(WTS_SESSION_LOGOFF), Some(SessionEvent::Logoff));
        assert_eq!(session(9), None); // remote control: not interesting
    }

    #[test]
    fn power_messages_become_events_and_a_resume_counts_once() {
        let power = |code: u32| session_event(WM_POWERBROADCAST, WPARAM(code as usize));
        assert_eq!(power(PBT_APMSUSPEND), Some(SessionEvent::Suspend));
        assert_eq!(power(PBT_APMRESUMEAUTOMATIC), Some(SessionEvent::Resume));
        // Windows sends this one as well when a person woke the PC.
        assert_eq!(power(PBT_APMRESUMESUSPEND), None);
        assert_eq!(power(PBT_APMPOWERSTATUSCHANGE), None);
    }

    #[test]
    fn only_a_shutdown_that_goes_ahead_is_an_ending() {
        assert_eq!(
            session_event(WM_ENDSESSION, WPARAM(1)),
            Some(SessionEvent::Ending)
        );
        assert_eq!(session_event(WM_ENDSESSION, WPARAM(0)), None);
        assert_eq!(session_event(WM_QUERYENDSESSION, WPARAM(0)), None);
    }

    #[test]
    fn the_window_passes_messages_on_until_it_is_dropped() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let watcher = SessionWatcher::new({
            let seen = Rc::clone(&seen);
            move |event| seen.borrow_mut().push(event)
        })
        .unwrap();
        let send = |message: u32, wparam: u32| {
            // SAFETY: the window belongs to this thread; these messages carry no pointers.
            unsafe {
                SendMessageW(
                    watcher.hwnd,
                    message,
                    Some(WPARAM(wparam as usize)),
                    Some(LPARAM(0)),
                )
            }
        };
        send(WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK);
        send(WM_POWERBROADCAST, PBT_APMSUSPEND);
        // Answering 0 here would block the shutdown.
        assert_eq!(send(WM_QUERYENDSESSION, 0).0, 1);
        send(WM_ENDSESSION, 1);
        assert_eq!(
            *seen.borrow(),
            [
                SessionEvent::Lock,
                SessionEvent::Suspend,
                SessionEvent::Ending
            ]
        );
        drop(watcher);
        assert_eq!(Rc::strong_count(&seen), 1, "the handler should be freed");
    }

    #[test]
    fn a_second_window_can_be_created() {
        let first = SessionWatcher::new(|_| {}).unwrap();
        let second = SessionWatcher::new(|_| {}).unwrap();
        assert!(!first.hwnd.is_invalid());
        assert_ne!(first.hwnd, second.hwnd);
    }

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
