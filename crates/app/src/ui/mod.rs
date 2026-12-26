//! The windows. Each runs in a process of its own that ends when the window is closed, so the
//! always-on daemon never carries the memory of the window toolkit.

mod today;

use std::thread;
use std::time::{Duration, Instant};

use anyhow::Context as _;
use chrono::{Local, Utc};
use eframe::egui;
use tracing::{error, info};

use self::today::TodayView;
use crate::cli::View;
use crate::paths::AppPaths;
use crate::platform::windows::single_instance::{SingleInstance, UI_MUTEX_NAME};
use crate::platform::windows::ui_window;
use crate::{config_file, icon, logging};

const TODAY_TITLE: &str = "LifeScheduler – Today";
const WINDOW_SIZE: [f32; 2] = [380.0, 460.0];
const ICON_SIZE: u32 = 64;
/// How often the window reads the database again.
const REFRESH_EVERY: Duration = Duration::from_secs(2);

/// How often to look again while another UI process is still starting or closing.
const CLAIM_PAUSE: Duration = Duration::from_millis(50);
/// How many times to look before giving up; with the pause above about 2 seconds.
const CLAIM_TRIES: u32 = 40;

/// Shows `view` until the user closes it. If a window is already open, brings that one to the
/// front instead.
pub fn run(view: View) -> anyhow::Result<()> {
    let title = match view {
        View::Today => TODAY_TITLE,
    };
    let lock = claim(
        CLAIM_TRIES,
        CLAIM_PAUSE,
        || SingleInstance::acquire(UI_MUTEX_NAME).context("checking for an open window"),
        || ui_window::bring_to_front(title),
    )?;
    let Some(_lock) = lock else {
        return Ok(());
    };

    let paths = AppPaths::resolve()?;
    paths.create_dirs()?;
    let _log_guard = logging::init(&paths.log_dir)?;
    info!(?view, "window opening");

    let result = show(title, &paths);
    match &result {
        Ok(()) => info!(?view, "window closed"),
        Err(e) => error!(?view, "window failed: {e:#}"),
    }
    result
}

/// Opens the window and returns once it is closed.
fn show(title: &str, paths: &AppPaths) -> anyhow::Result<()> {
    let config = config_file::load(&paths.config_file);
    if let Some(problem) = &config.error {
        // The daemon has already told the user.
        error!("using the built-in config because {problem}");
    }
    let boundary = config.config.settings.day_boundary;
    let app = TodayApp {
        view: TodayView::new(paths.db_file.clone(), Local, boundary),
        next_refresh: Instant::now(),
    };

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(title)
            .with_inner_size(WINDOW_SIZE)
            .with_icon(egui::IconData {
                rgba: icon::circle_rgba(ICON_SIZE),
                width: ICON_SIZE,
                height: ICON_SIZE,
            }),
        ..Default::default()
    };
    eframe::run_native(title, options, Box::new(|_| Ok(Box::new(app))))
        .map_err(|e| anyhow::anyhow!("{e}"))
        .context("showing the window")
}

/// Connects the Today view to the clock and the screen.
struct TodayApp {
    view: TodayView<Local>,
    next_refresh: Instant,
}

impl eframe::App for TodayApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let now = Instant::now();
        // Moving the mouse draws many times a second; that is no reason to read each time.
        if now >= self.next_refresh {
            self.view.refresh(Utc::now().timestamp());
            self.next_refresh = now + REFRESH_EVERY;
        }
        egui::CentralPanel::default().show(ui, |ui| self.view.draw(ui));
        ui.ctx()
            .request_repaint_after(self.next_refresh.saturating_duration_since(now));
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
