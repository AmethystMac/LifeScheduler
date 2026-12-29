use std::path::PathBuf;

use super::*;

/// A file in a folder of its own, removed again afterwards.
struct TestFile {
    dir: PathBuf,
    path: PathBuf,
}

impl TestFile {
    fn new(test: &str) -> Self {
        let name = format!("lifescheduler-window-{test}-{}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("window.toml");
        Self { dir, path }
    }

    fn with(test: &str, text: &str) -> Self {
        let file = Self::new(test);
        std::fs::write(&file.path, text).unwrap();
        file
    }
}

impl Drop for TestFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

const SCREEN: ScreenRect = ScreenRect {
    left: 0,
    top: 0,
    right: 1920,
    bottom: 1040,
};

fn at(x: f32, y: f32) -> Option<Position> {
    Some(Position { x, y, scale: 1.0 })
}

fn state(position: Option<Position>) -> WindowState {
    WindowState {
        position,
        size: [400.0, 500.0],
        ..WindowState::default()
    }
}

fn moved(mut state: WindowState, screen: ScreenRect) -> WindowState {
    state.move_into_reach(screen);
    state
}

#[test]
fn a_saved_state_is_read_back_the_same() {
    let file = TestFile::new("round-trip");
    for state in [
        WindowState::default(),
        WindowState {
            page: Page::Today,
            maximized: true,
            size: [512.5, 640.0],
            position: Some(Position {
                x: -1200.0,
                y: 33.6,
                scale: 1.25,
            }),
            whole_day: true,
        },
    ] {
        state.save(&file.path).unwrap();
        assert_eq!(WindowState::read(&file.path).unwrap(), state);
    }
}

#[test]
fn a_missing_file_gives_the_defaults() {
    let file = TestFile::new("missing");
    assert_eq!(
        WindowState::read(&file.path).unwrap(),
        WindowState::default()
    );
}

#[test]
fn a_broken_file_is_an_error_that_names_it() {
    for (test, text) in [("garbage", "page = = ["), ("wrong-type", "width = \"big\"")] {
        let file = TestFile::with(test, text);
        let error = format!("{:#}", WindowState::read(&file.path).unwrap_err());
        assert!(error.contains("window.toml"), "{error}");
    }
}

#[test]
fn what_a_file_leaves_out_has_its_default() {
    let file = TestFile::with("partial", "width = 700.0\nx = 5.0\n");
    assert_eq!(
        WindowState::read(&file.path).unwrap(),
        WindowState {
            size: [700.0, DEFAULT_SIZE[1]],
            // Half a position is none.
            position: None,
            ..WindowState::default()
        }
    );
}

#[test]
fn an_unknown_page_becomes_today_and_the_rest_is_kept() {
    let file = TestFile::with("page", "page = \"tomorrow\"\nmaximized = true\n");
    let state = WindowState::read(&file.path).unwrap();
    assert_eq!(state.page, Page::Today);
    assert!(state.maximized);
}

#[test]
fn impossible_numbers_are_corrected() {
    for (test, text, size) in [
        ("small", "width = 0.0\nheight = -5.0", [MIN_SIZE, MIN_SIZE]),
        ("large", "width = 1e9\nheight = 300.0", [MAX_SIZE, 300.0]),
        ("nan", "width = nan\nheight = inf", DEFAULT_SIZE),
    ] {
        let file = TestFile::with(test, text);
        assert_eq!(WindowState::read(&file.path).unwrap().size, size, "{test}");
    }
    for (test, text) in [
        ("nan-x", "x = nan\ny = 1.0\nscale = 1.0"),
        ("no-scale", "x = 1.0\ny = 1.0\nscale = 0.0"),
    ] {
        let file = TestFile::with(test, text);
        assert_eq!(
            WindowState::read(&file.path).unwrap().position,
            None,
            "{test}"
        );
    }
}

#[test]
fn a_moved_and_resized_window_is_remembered() {
    let mut state = WindowState::default();
    state.observe(Seen {
        minimized: false,
        maximized: false,
        size: Some([600.0, 700.0]),
        position: at(50.0, 60.0),
    });
    assert_eq!(state.size, [600.0, 700.0]);
    assert_eq!(state.position, at(50.0, 60.0));
}

#[test]
fn a_maximized_window_keeps_the_size_it_goes_back_to() {
    let mut state = state(at(50.0, 60.0));
    let before = state;
    state.observe(Seen {
        minimized: false,
        maximized: true,
        size: Some([1920.0, 1017.0]),
        position: at(-8.0, -8.0),
    });
    assert_eq!(
        state,
        WindowState {
            maximized: true,
            ..before
        }
    );
}

#[test]
fn a_minimized_window_changes_nothing() {
    for maximized in [false, true] {
        let mut state = WindowState {
            maximized,
            ..state(at(50.0, 60.0))
        };
        let before = state;
        state.observe(Seen {
            minimized: true,
            maximized: false,
            size: Some([0.0, 0.0]),
            position: at(-32000.0, -32000.0),
        });
        assert_eq!(state, before);
    }
}

#[test]
fn a_window_that_is_no_longer_maximized_is_remembered_as_normal() {
    let mut state = WindowState {
        maximized: true,
        ..state(at(50.0, 60.0))
    };
    state.observe(Seen {
        minimized: false,
        maximized: false,
        size: Some([400.0, 500.0]),
        position: at(50.0, 60.0),
    });
    assert!(!state.maximized);
}

#[test]
fn the_title_bar_is_measured_in_pixels() {
    let mut state = state(at(100.0, 200.0));
    state.position = state.position.map(|p| Position { scale: 1.5, ..p });
    assert_eq!(
        state.title_bar(),
        Some(ScreenRect {
            left: 150,
            top: 300,
            right: 750,
            bottom: 348,
        })
    );
    assert_eq!(WindowState::default().title_bar(), None);
}

#[test]
fn a_window_whose_title_bar_can_be_reached_stays_where_it_is() {
    for (x, y) in [
        (100.0, 100.0),
        // Partly over the left, right and bottom edge.
        (-300.0, 100.0),
        (1800.0, 100.0),
        (100.0, 1000.0),
    ] {
        let state = state(at(x, y));
        assert_eq!(moved(state, SCREEN), state, "{x}, {y}");
    }
}

#[test]
fn a_window_on_a_screen_that_is_gone_moves_into_the_nearest_one() {
    for ((x, y), expected) in [
        ((2500.0, 100.0), at(1520.0, 100.0)),
        ((-1500.0, 100.0), at(0.0, 100.0)),
        // The title bar and the content both have to fit.
        ((100.0, 1500.0), at(100.0, 508.0)),
        // The title bar is above the screen, the content isn't.
        ((100.0, -100.0), at(100.0, 0.0)),
        // Only a sliver of the title bar is left.
        ((1910.0, 100.0), at(1520.0, 100.0)),
    ] {
        let moved = moved(state(at(x, y)), SCREEN);
        assert_eq!(moved.position, expected, "{x}, {y}");
        assert_eq!(moved.size, [400.0, 500.0]);
    }
}

#[test]
fn a_window_too_large_for_the_nearest_screen_shrinks_to_fit() {
    let screen = ScreenRect {
        left: -800,
        top: 0,
        right: 0,
        bottom: 600,
    };
    let mut state = state(at(3000.0, 0.0));
    state.size = [1000.0, 900.0];
    let moved = moved(state, screen);
    assert_eq!(moved.position, at(-800.0, 0.0));
    assert_eq!(moved.size, [800.0, 568.0]);
}

#[test]
fn a_window_without_a_position_is_left_to_windows() {
    let state = state(None);
    assert_eq!(moved(state, SCREEN), state);
}
