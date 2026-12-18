//! The always-on tray process.

mod icon;
mod tray;

use std::sync::Arc;

use anyhow::Context;
use lifescheduler_storage::{Db, SCHEMA_VERSION};
use tracing::{error, info, warn};
use tray_icon::menu::{MenuEvent, MenuId};

use crate::config_file;
use crate::logging;
use crate::paths::AppPaths;
use crate::platform::windows::message_loop::{self, LoopHandle};
use crate::platform::windows::single_instance::{DAEMON_MUTEX_NAME, SingleInstance};

const TOOLTIP: &str = "LifeScheduler";
const TOOLTIP_CONFIG_ERROR: &str = "LifeScheduler — config error";

/// Runs the daemon until *Quit* is chosen. Returns at once if another copy is already running.
pub fn run() -> anyhow::Result<()> {
    let Some(_instance) = SingleInstance::acquire(DAEMON_MUTEX_NAME)? else {
        return Ok(());
    };

    let paths = AppPaths::resolve()?;
    paths.create_dirs()?;
    let _log_guard = logging::init(&paths.log_dir)?;
    info!(version = lifescheduler_core::version(), "daemon starting");

    let result = start(&paths);
    match &result {
        Ok(()) => info!("daemon stopped"),
        Err(e) => error!("daemon failed: {e:#}"),
    }
    result
}

/// Bootstraps config and database, then shows the tray until *Quit*.
fn start(paths: &AppPaths) -> anyhow::Result<()> {
    match config_file::write_default_if_missing(&paths.config_file) {
        Ok(true) => info!(path = %paths.config_file.display(), "wrote the default config"),
        Ok(false) => {}
        Err(e) => {
            warn!(path = %paths.config_file.display(), "could not write the default config: {e}")
        }
    }
    let loaded = config_file::load(&paths.config_file);
    let tooltip = match &loaded.error {
        None => {
            info!(path = %paths.config_file.display(), "config loaded");
            TOOLTIP
        }
        Some(problem) => {
            error!("using the built-in config because {problem}");
            TOOLTIP_CONFIG_ERROR
        }
    };
    // The engine takes over the config and the database in the next phase.
    let _config = loaded.config;
    let _db = Db::open(&paths.db_file)
        .with_context(|| format!("opening the database {}", paths.db_file.display()))?;
    info!(path = %paths.db_file.display(), schema = SCHEMA_VERSION, "database ready");

    let tray = tray::Tray::new(tooltip)?;
    quit_on_menu_item(tray.quit_id().clone(), LoopHandle::current());
    message_loop::run();

    // Remove the icon before the single-instance guard is released.
    drop(tray);
    Ok(())
}

/// Stops the message loop behind `main_loop` when the menu item `quit_id` is chosen.
fn quit_on_menu_item(quit_id: MenuId, main_loop: LoopHandle) {
    // The handler normally runs on the loop thread (which owns the menu), but the handle
    // also works if it is ever called from another thread.
    MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
        if event.id != quit_id {
            return;
        }
        info!("quit chosen from the tray");
        if let Err(e) = main_loop.quit() {
            error!("could not stop the message loop: {e}");
        }
    })));
}
