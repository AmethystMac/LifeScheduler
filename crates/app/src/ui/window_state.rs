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
#[path = "tests/window_state.rs"]
mod tests;
