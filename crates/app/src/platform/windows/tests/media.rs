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
