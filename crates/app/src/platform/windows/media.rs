//! Signs that the user is watching or playing rather than away: a full-screen window in front,
//! or a program asking Windows to keep the screen on (video players do this).

use ::windows::Win32::Foundation::{HWND, RECT};
use ::windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use ::windows::Win32::System::Power::{CallNtPowerInformation, SystemExecutionState};
use ::windows::Win32::UI::Shell::SHQueryUserNotificationState;
use ::windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsZoomed};

/// A screen rectangle in pixels; `right` and `bottom` are exclusive, as in Win32.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// Bit set in the system execution state while any program asks to keep the display on.
pub const DISPLAY_REQUIRED_BIT: u32 = 0x2;

/// True when `window` covers all of `monitor`. Windows may overhang the monitor edges.
pub fn covers_monitor(window: Rect, monitor: Rect) -> bool {
    window.left <= monitor.left
        && window.top <= monitor.top
        && window.right >= monitor.right
        && window.bottom >= monitor.bottom
}

/// Window classes of the shell that cover the monitor without being an app: the desktop itself
/// and the Alt+Tab / Task View overlay.
pub fn is_shell_window(class: &str) -> bool {
    matches!(
        class,
        "Progman" | "WorkerW" | "XamlExplorerHostIslandWindow"
    )
}

/// Full-screen by geometry: the window covers its monitor, isn't a maximized normal window
/// (those can cover it too when the taskbar auto-hides) and isn't the desktop.
pub fn is_fullscreen(window: Rect, monitor: Rect, maximized: bool, class: &str) -> bool {
    !maximized && !is_shell_window(class) && covers_monitor(window, monitor)
}

/// Whether the foreground window `hwnd` (of window class `class`) fills its monitor.
pub fn window_is_fullscreen(hwnd: HWND, class: &str) -> ::windows::core::Result<bool> {
    let mut window = RECT::default();
    // SAFETY: `window` is a valid, writable RECT.
    unsafe { GetWindowRect(hwnd, &mut window)? };
    // SAFETY: plain call with value arguments; "nearest" always returns a monitor.
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is a valid MONITORINFO with `cbSize` set, as the call requires.
    unsafe { GetMonitorInfoW(monitor, &mut info) }.ok()?;
    // SAFETY: plain call with a window handle.
    let maximized = unsafe { IsZoomed(hwnd) }.as_bool();
    Ok(is_fullscreen(
        rect(window),
        rect(info.rcMonitor),
        maximized,
        class,
    ))
}

fn rect(r: RECT) -> Rect {
    Rect {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

/// The system-wide execution state flags (`ES_*`), as reported by the power manager.
pub fn system_execution_state() -> ::windows::core::Result<u32> {
    let mut state = 0u32;
    // SAFETY: the output buffer is `state`, a writable u32 whose size is passed alongside it.
    let status = unsafe {
        CallNtPowerInformation(
            SystemExecutionState,
            None,
            0,
            Some((&raw mut state).cast()),
            size_of::<u32>() as u32,
        )
    };
    status.ok()?;
    Ok(state)
}

/// True when the execution state says some program wants the display kept on.
pub fn display_required(execution_state: u32) -> bool {
    execution_state & DISPLAY_REQUIRED_BIT != 0
}

/// What the shell says about interrupting the user: `busy` (full-screen app or presentation),
/// `d3d_fullscreen` (exclusive full-screen game), `accepts` (normal), and so on.
pub fn notification_state() -> ::windows::core::Result<String> {
    // SAFETY: SHQueryUserNotificationState has no preconditions.
    let state = unsafe { SHQueryUserNotificationState()? };
    Ok(notification_state_name(state.0))
}

/// Whether that state (its short name) means something full-screen is in front. This catches
/// programs the window's size misses, e.g. Firefox.
pub fn means_fullscreen(notification_state: &str) -> bool {
    matches!(
        notification_state,
        "busy" | "d3d_fullscreen" | "presentation"
    )
}

/// Short name for a `QUERY_USER_NOTIFICATION_STATE` value.
pub fn notification_state_name(value: i32) -> String {
    let name = match value {
        1 => "not_present",
        2 => "busy",
        3 => "d3d_fullscreen",
        4 => "presentation",
        5 => "accepts",
        6 => "quiet_time",
        7 => "app",
        other => return format!("unknown({other})"),
    };
    name.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MONITOR: Rect = Rect {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };

    #[test]
    fn window_exactly_the_monitor_size_covers_it() {
        assert!(covers_monitor(MONITOR, MONITOR));
    }

    #[test]
    fn window_overhanging_the_monitor_covers_it() {
        let window = Rect {
            left: -8,
            top: -8,
            right: 1928,
            bottom: 1088,
        };
        assert!(covers_monitor(window, MONITOR));
    }

    #[test]
    fn maximized_window_above_a_visible_taskbar_does_not_cover_it() {
        let window = Rect {
            left: -8,
            top: -8,
            right: 1928,
            bottom: 1048,
        };
        assert!(!covers_monitor(window, MONITOR));
    }

    #[test]
    fn half_screen_window_does_not_cover_it() {
        let window = Rect {
            left: 0,
            top: 0,
            right: 960,
            bottom: 1080,
        };
        assert!(!covers_monitor(window, MONITOR));
    }

    #[test]
    fn window_on_a_second_monitor_is_compared_with_that_monitor() {
        let second = Rect {
            left: 1920,
            top: 0,
            right: 4480,
            bottom: 1440,
        };
        assert!(covers_monitor(second, second));
        assert!(!covers_monitor(MONITOR, second));
    }

    #[test]
    fn desktop_window_classes_are_shell_windows() {
        assert!(is_shell_window("Progman"));
        assert!(is_shell_window("WorkerW"));
        assert!(!is_shell_window("MozillaWindowClass"));
    }

    #[test]
    fn borderless_game_window_is_fullscreen() {
        assert!(is_fullscreen(MONITOR, MONITOR, false, "UnityWndClass"));
    }

    #[test]
    fn desktop_is_not_fullscreen() {
        assert!(!is_fullscreen(MONITOR, MONITOR, false, "WorkerW"));
    }

    #[test]
    fn alt_tab_overlay_is_not_fullscreen() {
        // The Alt+Tab / Task View overlay fills the screen for a moment while switching apps.
        assert!(is_shell_window("XamlExplorerHostIslandWindow"));
        assert!(!is_fullscreen(
            MONITOR,
            MONITOR,
            false,
            "XamlExplorerHostIslandWindow"
        ));
    }

    #[test]
    fn maximized_window_with_hidden_taskbar_is_not_fullscreen() {
        let window = Rect {
            left: -8,
            top: -8,
            right: 1928,
            bottom: 1088,
        };
        assert!(!is_fullscreen(window, MONITOR, true, "Chrome_WidgetWin_1"));
    }

    #[test]
    fn display_required_reads_its_own_bit_only() {
        assert!(display_required(0x8000_0002));
        assert!(display_required(0x2));
        assert!(!display_required(0x8000_0001));
        assert!(!display_required(0));
    }

    #[test]
    fn notification_states_have_short_names() {
        assert_eq!(notification_state_name(2), "busy");
        assert_eq!(notification_state_name(3), "d3d_fullscreen");
        assert_eq!(notification_state_name(4), "presentation");
        assert_eq!(notification_state_name(5), "accepts");
        assert_eq!(notification_state_name(99), "unknown(99)");
    }

    #[test]
    fn system_calls_succeed() {
        system_execution_state().unwrap();
        notification_state().unwrap();
    }

    #[test]
    fn full_screen_states_are_busy_game_and_presentation() {
        let fullscreen: Vec<i32> = (0..=8)
            .filter(|&value| means_fullscreen(&notification_state_name(value)))
            .collect();
        assert_eq!(fullscreen, [2, 3, 4]);
    }
}
