//! The always-on tray process.

mod engine;
mod events;
mod icon;
mod tray;

use std::sync::Arc;

use anyhow::Context;
use chrono::{Local, Utc};
use lifescheduler_storage::{Db, SCHEMA_VERSION, SystemEvent};
use tracing::{error, info, warn};
use tray_icon::menu::{MenuEvent, MenuId};

use self::engine::{Engine, EngineHandle};
use crate::config_file;
use crate::logging;
use crate::paths::AppPaths;
use crate::platform::windows::activity_probe::WindowsProbe;
use crate::platform::windows::message_loop::{self, LoopHandle};
use crate::platform::windows::session::{SessionEvent, SessionWatcher};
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

/// Bootstraps config and database, then shows the tray and tracks until *Quit*.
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
    let db = Db::open(&paths.db_file)
        .with_context(|| format!("opening the database {}", paths.db_file.display()))?;
    info!(path = %paths.db_file.display(), schema = SCHEMA_VERSION, "database ready");

    let tray = tray::Tray::new(tooltip)?;
    let main_loop = LoopHandle::current();
    quit_on_menu_item(tray.quit_id().clone(), main_loop);

    let engine = Engine::start(db, loaded.config, WindowsProbe::default(), Local, now())?;
    let engine = engine::spawn(engine, now)?;
    let _watcher = watch_session(engine.clone(), main_loop)?;
    info!("tracking started");
    message_loop::run();
    engine.stop(now());

    // Remove the icon before the single-instance guard is released.
    drop(tray);
    Ok(())
}

/// The current time in UTC Unix seconds.
fn now() -> i64 {
    Utc::now().timestamp()
}

/// Passes session and power changes on to the engine for as long as the result is kept.
fn watch_session(engine: EngineHandle, main_loop: LoopHandle) -> anyhow::Result<SessionWatcher> {
    SessionWatcher::new(move |event| {
        let event = match event {
            SessionEvent::Lock => SystemEvent::Lock,
            SessionEvent::Unlock => SystemEvent::Unlock,
            SessionEvent::Logon => SystemEvent::Logon,
            SessionEvent::Logoff => SystemEvent::Logoff,
            SessionEvent::Suspend => SystemEvent::Suspend,
            SessionEvent::Resume => SystemEvent::Resume,
            SessionEvent::Ending => {
                info!("Windows is shutting down or logging off");
                // Windows may end the process once this returns, so save first.
                engine.stop(now());
                if let Err(e) = main_loop.quit() {
                    error!("could not stop the message loop: {e}");
                }
                return;
            }
        };
        engine.system_event(now(), event);
    })
    .context("creating the window that hears about lock, sleep and shutdown")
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
