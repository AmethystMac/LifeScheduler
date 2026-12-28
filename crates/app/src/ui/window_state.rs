//! How the window looked when it was last open: its page, size, position and
//! switches. Kept in a small file of its own, because the window may not write to the database.

use std::io::ErrorKind;
use std::path::Path;

use anyhow::Context as _;
use serde::{Deserialize, Serialize};

use crate::cli::Page;
use crate::platform::windows::monitors::ScreenRect;

const DEFAULT_SIZE: [f32; 2] = [380.0, 460.0];
/// Smaller than this, the window would be hard to find or grab.
const MIN_SIZE: f32 = 120.0;
/// Larger than any screen; a bigger number in the file is a mistake.
const MAX_SIZE: f32 = 16_000.0;

/// Height of the title bar, in points.
const TITLE_BAR: f32 = 32.0;
/// How much of the title bar must be on a screen to drag the window back, in points.
const GRAB_WIDTH: f32 = 64.0;
const GRAB_HEIGHT: f32 = 16.0;

/// The top left corner of the window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Position {
    /// In points, like the size.
    pub x: f32,
    pub y: f32,
    /// Pixels per point on the screen the window was on. Screens are laid out in pixels.
    pub scale: f32,
}

/// Everything needed to open the window as it was.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowState {
    pub page: Page,
    /// If so, `size` and `position` are what the window goes back to.
    pub maximized: bool,
    /// Width and height without the frame, in points.
    pub size: [f32; 2],
    /// `None` leaves the choice to Windows.
    pub position: Option<Position>,
    /// Whether the timeline shows the whole day or only the used part.
    pub whole_day: bool,
}

/// What the window looks like right now.
#[derive(Debug, Clone, Copy)]
pub struct Seen {
    pub minimized: bool,
    pub maximized: bool,
    pub size: Option<[f32; 2]>,
    pub position: Option<Position>,
}

/// The file's content. Everything is optional, so an older or shortened file still works.
#[derive(Serialize, Deserialize)]
struct StateFile {
    page: Option<String>,
    maximized: Option<bool>,
    width: Option<f32>,
    height: Option<f32>,
    x: Option<f32>,
    y: Option<f32>,
    scale: Option<f32>,
    whole_day: Option<bool>,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            page: Page::Today,
            maximized: false,
            size: DEFAULT_SIZE,
            position: None,
            whole_day: false,
        }
    }
}

impl WindowState {
    /// Reads the state from `path`. A missing file gives the defaults; an unreadable one is an
    /// error.
    pub fn read(path: &Path) -> anyhow::Result<Self> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        let file: StateFile =
            toml::from_str(&text).with_context(|| format!("reading {}", path.display()))?;
        Ok(file.into())
    }

    /// Writes the state to `path`.
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        let text = toml::to_string(&StateFile::from(*self)).context("describing the window")?;
        std::fs::write(path, text).with_context(|| format!("writing {}", path.display()))
    }

    /// Takes over what the window looks like now.
    pub fn observe(&mut self, seen: Seen) {
        // Windows moves a minimised window far off every screen.
        if seen.minimized {
            return;
        }
        self.maximized = seen.maximized;
        if seen.maximized {
            return;
        }
        self.size = seen.size.map_or(self.size, sane_size);
        self.position = seen.position.or(self.position);
    }

    /// The title bar in pixels, if the position is known.
    pub fn title_bar(&self) -> Option<ScreenRect> {
        let Position { x, y, scale } = self.position?;
        let pixels = |points: f32| (points * scale).round() as i32;
        Some(ScreenRect {
            left: pixels(x),
            top: pixels(y),
            right: pixels(x + self.size[0]),
            bottom: pixels(y + TITLE_BAR),
        })
    }

    /// Moves the window into `screen`, the usable part of the screen nearest to its title bar,
    /// unless the title bar can still be reached there.
    pub fn move_into_reach(&mut self, screen: ScreenRect) {
        let (Some(bar), Some(position)) = (self.title_bar(), &mut self.position) else {
            return;
        };
        let points = |pixels: i32| pixels as f32 / position.scale;
        let width = points(bar.right.min(screen.right) - bar.left.max(screen.left));
        let height = points(bar.bottom.min(screen.bottom) - bar.top.max(screen.top));
        if width >= GRAB_WIDTH && height >= GRAB_HEIGHT {
            return;
        }

        let (left, top) = (points(screen.left), points(screen.top));
        let (right, bottom) = (points(screen.right), points(screen.bottom));
        let size = [
            self.size[0].min(right - left),
            self.size[1].min(bottom - top - TITLE_BAR),
        ];
        // Not `clamp`, which panics if the screen is smaller than the window.
        position.x = position.x.min(right - size[0]).max(left);
        position.y = position.y.min(bottom - size[1] - TITLE_BAR).max(top);
        self.size = sane_size(size);
    }
}

/// `size` without numbers that would hide the window or that no screen has.
fn sane_size(size: [f32; 2]) -> [f32; 2] {
    let sane = |points: f32, default: f32| {
        if points.is_finite() {
            points.clamp(MIN_SIZE, MAX_SIZE)
        } else {
            default
        }
    };
    [
        sane(size[0], DEFAULT_SIZE[0]),
        sane(size[1], DEFAULT_SIZE[1]),
    ]
}

impl From<StateFile> for WindowState {
    fn from(file: StateFile) -> Self {
        let position = match (file.x, file.y, file.scale) {
            (Some(x), Some(y), Some(scale))
                if x.is_finite() && y.is_finite() && scale.is_finite() && scale > 0.0 =>
            {
                Some(Position { x, y, scale })
            }
            _ => None,
        };
        let default = Self::default();
        Self {
            page: file
                .page
                .and_then(|name| Page::from_name(&name))
                .unwrap_or(default.page),
            maximized: file.maximized.unwrap_or(default.maximized),
            size: sane_size([
                file.width.unwrap_or(default.size[0]),
                file.height.unwrap_or(default.size[1]),
            ]),
            position,
            whole_day: file.whole_day.unwrap_or(default.whole_day),
        }
    }
}

impl From<WindowState> for StateFile {
    fn from(state: WindowState) -> Self {
        Self {
            page: Some(state.page.name().to_owned()),
            maximized: Some(state.maximized),
            width: Some(state.size[0]),
            height: Some(state.size[1]),
            x: state.position.map(|position| position.x),
            y: state.position.map(|position| position.y),
            scale: state.position.map(|position| position.scale),
            whole_day: Some(state.whole_day),
        }
    }
}

#[cfg(test)]
mod tests {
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
}
