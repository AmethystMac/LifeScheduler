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
