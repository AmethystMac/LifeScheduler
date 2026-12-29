use super::*;
use crate::platform::windows::foreground::ExeError;
use ::windows::Win32::Foundation::HWND;

fn firefox_reading() -> Reading {
    Reading {
        time: "21:04:05".into(),
        window: Some(Foreground {
            hwnd: HWND::default(),
            title: "Lofi \"beats\" – YouTube — Mozilla Firefox".into(),
            class: "MozillaWindowClass".into(),
            exe: Ok("firefox.exe".into()),
        }),
        idle: Ok(Duration::from_millis(3_400)),
        fullscreen_rect: Ok(true),
        notification: Ok("busy".into()),
        execution_state: Ok(0x8000_0003),
        locked: Ok(Some(false)),
    }
}

#[test]
fn line_lists_every_probe_with_the_title_last() {
    assert_eq!(
        format_line(&firefox_reading()),
        "21:04:05 exe=firefox.exe idle=3s fs_rect=yes quns=busy disp_req=yes \
             exec=0x80000003 locked=no class=\"MozillaWindowClass\" \
             title=\"Lofi \\\"beats\\\" – YouTube — Mozilla Firefox\""
    );
}

#[test]
fn blocked_exe_shows_why() {
    let mut reading = firefox_reading();
    if let Some(window) = reading.window.as_mut() {
        window.exe = Err(ExeError {
            step: "OpenProcess",
            code: 0x8007_0005_u32 as i32,
        });
    }
    let line = format_line(&reading);
    assert!(
        line.contains("exe=?(OpenProcess failed (0x80070005))"),
        "{line}"
    );
}

#[test]
fn no_foreground_window_shows_dashes() {
    let mut reading = firefox_reading();
    reading.window = None;
    reading.fullscreen_rect = Ok(false);
    let line = format_line(&reading);
    assert!(line.contains("exe=- "), "{line}");
    assert!(line.contains("fs_rect=no "), "{line}");
    assert!(line.ends_with("class=- title=-"), "{line}");
}

#[test]
fn failed_probes_show_their_error_and_the_rest_still_print() {
    let mut reading = firefox_reading();
    reading.idle = Err("no input info".into());
    reading.execution_state = Err("power call failed".into());
    reading.locked = Ok(None);
    let line = format_line(&reading);
    assert!(line.contains("idle=err(no input info)"), "{line}");
    assert!(
        line.contains("disp_req=err(power call failed) exec=-"),
        "{line}"
    );
    assert!(line.contains("locked=?"), "{line}");
    assert!(line.contains("exe=firefox.exe"), "{line}");
}

#[test]
fn normal_tick_is_not_a_gap() {
    let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
    assert_eq!(gap(t0, t0 + Duration::from_secs(2), INTERVAL), None);
    assert_eq!(gap(t0, t0 + Duration::from_secs(4), INTERVAL), None);
}

#[test]
fn hibernate_shows_as_a_gap() {
    let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
    let three_hours = Duration::from_secs(3 * 3600);
    assert_eq!(gap(t0, t0 + three_hours, INTERVAL), Some(three_hours));
}

#[test]
fn clock_going_backwards_is_not_a_gap() {
    let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
    assert_eq!(gap(t0, t0 - Duration::from_secs(60), INTERVAL), None);
}

#[test]
fn gap_line_gives_hours_minutes_seconds() {
    assert_eq!(
        format_gap(Duration::from_secs(3 * 3600 + 5 * 60 + 7)),
        "--- gap of 3h 05m 07s (sleep, hibernate or paused) ---"
    );
}
