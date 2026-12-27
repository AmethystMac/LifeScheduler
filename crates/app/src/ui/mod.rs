//! The main window and its pages. It runs in a process of its own that ends when the window is
//! closed, so the always-on daemon never carries the memory of the window toolkit. The next one
//! opens as this one was left.

mod today;
mod window_state;

use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Context as _;
use chrono::{Local, Utc};
use eframe::egui;
use tracing::{error, info, warn};

use self::today::TodayView;
use self::window_state::{Position, Seen, WindowState};
use crate::cli::Page;
use crate::paths::AppPaths;
use crate::platform::windows::single_instance::{SingleInstance, UI_MUTEX_NAME};
use crate::platform::windows::{monitors, ui_window};
use crate::{config_file, icon, logging};

const WINDOW_TITLE: &str = "LifeScheduler";
const ICON_SIZE: u32 = 64;
/// How often the window reads the database again and saves its own state if that has changed.
const REFRESH_EVERY: Duration = Duration::from_secs(2);

/// How often to look again while another UI process is still starting or closing.
const CLAIM_PAUSE: Duration = Duration::from_millis(50);
/// How many times to look before giving up; with the pause above about 2 seconds.
const CLAIM_TRIES: u32 = 40;

/// Shows the window until the user closes it, on `page` or on the one it had when it was last open.
/// If the window is already open, brings it to the front instead.
pub fn run(page: Option<Page>) -> anyhow::Result<()> {
    let lock = claim(
        CLAIM_TRIES,
        CLAIM_PAUSE,
        || SingleInstance::acquire(UI_MUTEX_NAME).context("checking for an open window"),
        || ui_window::bring_to_front(WINDOW_TITLE),
    )?;
    let Some(_lock) = lock else {
        return Ok(());
    };

    let paths = AppPaths::resolve()?;
    paths.create_dirs()?;
    let _log_guard = logging::init(&paths.log_dir)?;
    info!(?page, "window opening");

    let result = show(page, &paths);
    match &result {
        Ok(()) => info!("window closed"),
        Err(e) => error!("window failed: {e:#}"),
    }
    result
}

/// Opens the window and returns once it is closed.
fn show(page: Option<Page>, paths: &AppPaths) -> anyhow::Result<()> {
    let config = config_file::load(&paths.config_file);
    if let Some(problem) = &config.error {
        // The daemon has already told the user.
        error!("using the built-in config because {problem}");
    }
    let boundary = config.config.settings.day_boundary;
    let state = state_to_open(&paths.window_file, page);
    let app = MainWindow {
        today: TodayView::new(paths.db_file.clone(), Local, boundary),
        next_refresh: Instant::now(),
        state,
        saved_state: state,
        state_file: paths.window_file.clone(),
        next_save: Instant::now() + REFRESH_EVERY,
    };

    let mut viewport = egui::ViewportBuilder::default()
        .with_title(WINDOW_TITLE)
        .with_inner_size(state.size)
        .with_maximized(state.maximized)
        .with_icon(egui::IconData {
            rgba: icon::circle_rgba(ICON_SIZE),
            width: ICON_SIZE,
            height: ICON_SIZE,
        });
    if let Some(position) = state.position {
        viewport = viewport.with_position([position.x, position.y]);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(WINDOW_TITLE, options, Box::new(|_| Ok(Box::new(app))))
        .map_err(|e| anyhow::anyhow!("{e}"))
        .context("showing the window")
}

/// How to open the window: as `file` says, but on `page` if one is asked for, and never out of
/// reach.
fn state_to_open(file: &Path, page: Option<Page>) -> WindowState {
    let mut state = WindowState::read(file).unwrap_or_else(|e| {
        warn!("opening the window as if for the first time: {e:#}");
        WindowState::default()
    });
    if let Some(page) = page {
        state.page = page;
    }
    if let Some(screen) = state.title_bar().and_then(monitors::work_area_near) {
        state.move_into_reach(screen);
    }
    state
}

/// Connects the pages to the clock and the screen, and remembers how the window looks.
struct MainWindow {
    today: TodayView<Local>,
    next_refresh: Instant,
    state: WindowState,
    /// What `state_file` was last given.
    saved_state: WindowState,
    state_file: PathBuf,
    next_save: Instant,
}

impl MainWindow {
    fn save_state(&mut self) {
        if self.state == self.saved_state {
            return;
        }
        if let Err(e) = self.state.save(&self.state_file) {
            warn!("could not remember how the window looks: {e:#}");
        }
        // Also after a failure, so that it is logged once per change and not every time.
        self.saved_state = self.state;
    }
}

impl eframe::App for MainWindow {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.state.observe(ctx.input(seen));
        let now = Instant::now();
        // Dragging the window changes it many times a second.
        if now >= self.next_save {
            self.save_state();
            self.next_save = now + REFRESH_EVERY;
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let now = Instant::now();
        // Moving the mouse draws many times a second; that is no reason to read each time.
        if now >= self.next_refresh {
            self.today.refresh(Utc::now().timestamp());
            self.next_refresh = now + REFRESH_EVERY;
        }
        egui::CentralPanel::default().show(ui, |ui| match self.state.page {
            Page::Today => self.today.draw(ui),
        });
        ui.ctx()
            .request_repaint_after(self.next_refresh.saturating_duration_since(now));
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_state();
    }
}

/// What the toolkit knows about the window right now.
fn seen(input: &egui::InputState) -> Seen {
    let window = input.viewport();
    Seen {
        minimized: window.minimized.unwrap_or(false),
        maximized: window.maximized.unwrap_or(false),
        size: window.inner_rect.map(|rect| rect.size().into()),
        position: window.outer_rect.map(|rect| Position {
            x: rect.min.x,
            y: rect.min.y,
            scale: input.pixels_per_point(),
        }),
    }
}

/// Decides whether this process shows the window. `acquire` takes the lock that only one UI
/// process can hold; `show_open` brings the window of the holder to the front, if it has one.
/// Returns the lock, or `None` when this process has nothing left to do.
fn claim<L>(
    tries: u32,
    pause: Duration,
    mut acquire: impl FnMut() -> anyhow::Result<Option<L>>,
    mut show_open: impl FnMut() -> bool,
) -> anyhow::Result<Option<L>> {
    for _ in 0..tries {
        if let Some(lock) = acquire()? {
            return Ok(Some(lock));
        }
        if show_open() {
            return Ok(None);
        }
        // The holder has no window: it is still starting, or its window has just closed.
        thread::sleep(pause);
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs `claim` with 3 tries. The lock is free from try `free_from` on and the other window
    /// can be found from try `window_from` on (1-based). Returns whether this process got the
    /// lock, and how many times it asked for the lock and for the window.
    fn claimed(free_from: u32, window_from: u32) -> (bool, u32, u32) {
        let (mut asked, mut looked) = (0, 0);
        let lock = claim(
            3,
            Duration::ZERO,
            || {
                asked += 1;
                Ok((asked >= free_from).then_some(()))
            },
            || {
                looked += 1;
                looked >= window_from
            },
        )
        .unwrap();
        (lock.is_some(), asked, looked)
    }

    /// The state to open with when the file holds `text`, or doesn't exist.
    fn opened(test: &str, text: Option<&str>, page: Option<Page>) -> WindowState {
        let name = format!("lifescheduler-open-{test}-{}.toml", std::process::id());
        let file = std::env::temp_dir().join(name);
        let _ = std::fs::remove_file(&file);
        if let Some(text) = text {
            std::fs::write(&file, text).unwrap();
        }
        let state = state_to_open(&file, page);
        let _ = std::fs::remove_file(&file);
        state
    }

    #[test]
    fn the_window_opens_as_it_was_left() {
        let text = "page = \"today\"\nmaximized = true\nwidth = 500.0\nheight = 600.0";
        for page in [None, Some(Page::Today)] {
            let state = opened("left", Some(text), page);
            assert_eq!(state.page, Page::Today);
            assert_eq!((state.maximized, state.size), (true, [500.0, 600.0]));
        }
    }

    #[test]
    fn a_missing_or_broken_state_file_never_stops_the_window() {
        for (test, text) in [("missing", None), ("broken", Some("page = = ["))] {
            assert_eq!(opened(test, text, None), WindowState::default(), "{test}");
        }
    }

    #[test]
    fn a_window_left_on_a_screen_that_is_gone_opens_within_reach() {
        let text = "x = 90000.0\ny = 90000.0\nscale = 1.0";
        let position = opened("gone", Some(text), None).position.unwrap();
        assert!(
            position.x < 90_000.0 && position.y < 90_000.0,
            "{position:?}"
        );
    }

    const NEVER: u32 = u32::MAX;

    #[test]
    fn the_first_process_shows_the_window() {
        assert_eq!(claimed(1, NEVER), (true, 1, 0));
    }

    #[test]
    fn a_second_process_brings_the_open_window_to_the_front_and_ends() {
        assert_eq!(claimed(NEVER, 1), (false, 1, 1));
    }

    #[test]
    fn a_window_that_is_just_closing_is_replaced_by_a_new_one() {
        assert_eq!(claimed(3, NEVER), (true, 3, 2));
    }

    #[test]
    fn a_window_that_is_just_opening_is_waited_for() {
        assert_eq!(claimed(NEVER, 2), (false, 2, 2));
    }

    #[test]
    fn waiting_ends_when_nothing_happens() {
        assert_eq!(claimed(NEVER, NEVER), (false, 3, 3));
    }

    #[test]
    fn a_lock_that_cannot_be_checked_is_an_error() {
        let result = claim::<()>(3, Duration::ZERO, || anyhow::bail!("no lock"), || true);
        assert_eq!(result.unwrap_err().to_string(), "no lock");
    }
}
