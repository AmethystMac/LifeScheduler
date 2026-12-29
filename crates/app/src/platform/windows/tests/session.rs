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
