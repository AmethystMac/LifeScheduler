//! The always-on tray process.

mod icon;
mod tray;

use std::sync::Arc;

use ::windows::Win32::Foundation::{LPARAM, WPARAM};
use ::windows::Win32::System::Threading::GetCurrentThreadId;
use ::windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, MSG, PostQuitMessage, PostThreadMessageW, TranslateMessage,
    WM_QUIT,
};
use anyhow::Context;
use lifescheduler_storage::{Db, SCHEMA_VERSION};
use tracing::{error, info, warn};
use tray_icon::menu::{MenuEvent, MenuId};

use crate::config_file;
use crate::logging;
use crate::paths::AppPaths;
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
    quit_on_menu_item(tray.quit_id().clone());
    run_message_loop();

    // Remove the icon before the single-instance guard is released.
    drop(tray);
    Ok(())
}

/// Ends the message loop when the menu item `quit_id` is chosen.
fn quit_on_menu_item(quit_id: MenuId) {
    // SAFETY: GetCurrentThreadId has no preconditions.
    let loop_thread = unsafe { GetCurrentThreadId() };
    MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
        if event.id != quit_id {
            return;
        }
        info!("quit chosen from the tray");
        // The menu is owned by the loop thread, so the handler normally runs there and
        // PostQuitMessage is enough. Otherwise post WM_QUIT to that thread explicitly.
        // SAFETY: both calls only post a message; they take no pointers.
        unsafe {
            if GetCurrentThreadId() == loop_thread {
                PostQuitMessage(0);
            } else {
                let _ = PostThreadMessageW(loop_thread, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
    })));
}

/// Pumps Win32 messages for the tray window until WM_QUIT.
fn run_message_loop() {
    let mut msg = MSG::default();
    loop {
        // SAFETY: `msg` is a valid, writable MSG; `None` reads messages for any window on this
        // thread. Returns 0 on WM_QUIT and -1 on error; both end the loop.
        let result = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if result.0 <= 0 {
            break;
        }
        // SAFETY: `msg` was just filled in by GetMessageW.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
