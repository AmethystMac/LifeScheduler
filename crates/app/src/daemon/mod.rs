//! The always-on tray process.

mod commands;
mod engine;
mod events;
mod planning;
mod scheduler;
mod tray;

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Context;
use chrono::{Local, Utc};
use lifescheduler_core::config::Config;
use lifescheduler_storage::{Db, SCHEMA_VERSION, SystemEvent};
use tracing::{error, info, warn};

use self::engine::{Engine, EngineHandle};
use self::tray::{Tray, TrayChoice};
use crate::cli::{self, Page};
use crate::config_file::{self, ConfigFileError, LoadedConfig};
use crate::icon;
use crate::logging;
use crate::paths::AppPaths;
use crate::platform::windows::activity_probe::WindowsProbe;
use crate::platform::windows::autostart::WindowsAutostart;
use crate::platform::windows::message_loop::{self, LoopHandle};
use crate::platform::windows::notify::{self, WindowsNotifier};
use crate::platform::windows::session::{SessionEvent, SessionWatcher};
use crate::platform::windows::single_instance::{DAEMON_MUTEX_NAME, SingleInstance};
use crate::platform::{Autostart, ClickAction, Notification, Notifier};
use crate::ui;

/// Runs the daemon until *Quit* is chosen. If another copy is already running, shows the window
/// instead: starting the app again means the user wants to see it.
pub fn run() -> anyhow::Result<()> {
    let Some(_instance) = SingleInstance::acquire(DAEMON_MUTEX_NAME)? else {
        return ui::run(None);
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
    write_config_if_missing(&paths.config_file);
    let notifier = create_notifier(paths);
    let loaded = load_config(&paths.config_file, &notifier);
    let db = Db::open(&paths.db_file)
        .with_context(|| format!("opening the database {}", paths.db_file.display()))?;
    info!(path = %paths.db_file.display(), schema = SCHEMA_VERSION, "database ready");

    let config_problem = loaded.error.as_ref().map(|e| e.summary.as_str());
    let mut tray = Tray::new(&tray::tooltip(config_problem))?;
    let main_loop = LoopHandle::current();
    let autostart = WindowsAutostart::for_this_exe()?;
    let mut starts_with_windows = prepare_autostart(&autostart);

    let probe = WindowsProbe::default();
    // The engine knows what the menu should show, but only this thread can change the menu.
    let needs_start = Arc::new(AtomicBool::new(false));
    let day_started = Arc::new(AtomicBool::new(false));
    let workday_running = Arc::new(AtomicBool::new(false));
    let work_mode = Arc::new(AtomicBool::new(false));
    let engine = Engine::start(db, loaded.config, probe, notifier.clone(), Local, now())?
        .on_status({
            let needs_start = Arc::clone(&needs_start);
            let day_started = Arc::clone(&day_started);
            let workday_running = Arc::clone(&workday_running);
            let work_mode = Arc::clone(&work_mode);
            move |status| {
                needs_start.store(status.needs_start, Ordering::Relaxed);
                day_started.store(status.day_started, Ordering::Relaxed);
                workday_running.store(status.workday_running, Ordering::Relaxed);
                work_mode.store(status.work_mode, Ordering::Relaxed);
                if let Err(e) = main_loop.wake() {
                    warn!("the tray menu may be out of date: {e}");
                }
            }
        });
    let engine = engine::spawn(engine, now)?;
    let _watcher = watch_session(engine.clone(), main_loop)?;
    info!("tracking started");
    message_loop::run(|| {
        if let Err(e) = tray.offer_start_day(needs_start.load(Ordering::Relaxed)) {
            warn!("{e:#}");
        }
        if let Err(e) = tray.offer_end_workday(workday_running.load(Ordering::Relaxed)) {
            warn!("{e:#}");
        }
        tray.allow_replan(day_started.load(Ordering::Relaxed));
        let work_mode = work_mode.load(Ordering::Relaxed);
        tray.show_work_mode(work_mode);
        tray.show_start_with_windows(starts_with_windows);
        while let Some(choice) = tray.next_choice() {
            info!(?choice, "chosen from the tray");
            match choice {
                TrayChoice::OpenWindow => open_window(None),
                TrayChoice::OpenToday => open_window(Some(Page::Today)),
                TrayChoice::StartDay => open_window(Some(Page::StartDay)),
                TrayChoice::EndWorkday => open_window(Some(Page::EndWorkday)),
                // The opposite of what the menu showed, so clicking twice in a hurry is harmless.
                TrayChoice::WorkMode => engine.set_work_mode(now(), !work_mode),
                TrayChoice::Replan => engine.replan(now()),
                TrayChoice::ReloadConfig => reload(&paths.config_file, &engine, &tray, &notifier),
                TrayChoice::OpenConfigFile => open_config_file(&paths.config_file),
                TrayChoice::StartWithWindows => {
                    starts_with_windows = switch_autostart(&autostart, !starts_with_windows);
                    tray.show_start_with_windows(starts_with_windows);
                }
                TrayChoice::Quit => {
                    if let Err(e) = main_loop.quit() {
                        error!("could not stop the message loop: {e}");
                    }
                }
            }
        }
    });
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

/// Turns starting with Windows on the first time the app runs, and later makes sure that Windows
/// starts the exe that is running now, in case it was moved. Returns whether it is on.
fn prepare_autostart(autostart: &impl Autostart) -> bool {
    match should_turn_on(autostart) {
        Ok(true) => switch_autostart(autostart, true),
        Ok(false) => false,
        Err(e) => {
            warn!("leaving starting with Windows as it is: {e:#}");
            false
        }
    }
}

/// Whether a start of the app has to turn starting with Windows on. Not if the user turned it off,
/// here or in Task Manager.
fn should_turn_on(autostart: &impl Autostart) -> anyhow::Result<bool> {
    Ok(!autostart.was_set()? || autostart.is_enabled()?)
}

/// Turns starting with Windows on or off and returns whether it is on now.
fn switch_autostart(autostart: &impl Autostart, on: bool) -> bool {
    if let Err(e) = autostart.set(on) {
        error!(on, "could not change starting with Windows: {e:#}");
    }
    let is_enabled = autostart.is_enabled().unwrap_or_else(|e| {
        warn!("could not read whether the app starts with Windows: {e:#}");
        false
    });
    info!(on = is_enabled, "starting with Windows");
    is_enabled
}

/// Creates the config file with the defaults if there is none.
fn write_config_if_missing(path: &Path) {
    match config_file::write_default_if_missing(path) {
        Ok(true) => info!(path = %path.display(), "wrote the default config"),
        Ok(false) => {}
        Err(e) => warn!(path = %path.display(), "could not write the default config: {e}"),
    }
}

/// Handles *Reload config*: the tooltip shows what is wrong until a reload works.
fn reload(path: &Path, engine: &EngineHandle, tray: &Tray, notifier: &impl Notifier) {
    let result = reload_config(path, notifier, |config| engine.reload_config(config));
    let problem = result.as_ref().err().map(|e| e.summary.as_str());
    if let Err(e) = tray.set_tooltip(&tray::tooltip(problem)) {
        warn!("{e:#}");
    }
}

/// Reads the config for the start of the app and tells the user if it can't be used.
fn load_config(path: &Path, notifier: &impl Notifier) -> LoadedConfig {
    let loaded = config_file::load(path);
    match &loaded.error {
        None => info!(path = %path.display(), "config loaded"),
        Some(problem) => {
            error!("using the built-in config because {problem}");
            notify_config_problem(notifier, "Using the built-in config", problem);
        }
    }
    loaded
}

/// Reads the config again and hands it to `apply`. If it can't be used, `apply` isn't called, so
/// the config in use stays, and the user is told why.
fn reload_config(
    path: &Path,
    notifier: &impl Notifier,
    apply: impl FnOnce(Config),
) -> Result<(), ConfigFileError> {
    let result = config_file::read(path).map(apply);
    if let Err(problem) = &result {
        error!("keeping the current config because {problem}");
        notify_config_problem(notifier, "Config not reloaded", problem);
    }
    result
}

/// Shows the first problem with the config; a click opens the file.
fn notify_config_problem(notifier: &impl Notifier, title: &str, problem: &ConfigFileError) {
    let notification = Notification {
        title: title.to_owned(),
        body: problem.summary.clone(),
        on_click: ClickAction::OpenConfigFile,
        tag: None,
    };
    if let Err(e) = notifier.show(&notification) {
        warn!("could not show a notification: {e:#}");
    }
}

/// Sets up notifications. If Windows can't be told the app's name or icon, tracking matters more,
/// so that is only logged.
fn create_notifier(paths: &AppPaths) -> WindowsNotifier {
    if let Err(e) = std::fs::write(&paths.icon_file, icon::ICON_PNG) {
        warn!(path = %paths.icon_file.display(), "could not write the notification icon: {e}");
    }
    if let Err(e) = notify::register(&paths.icon_file) {
        warn!("could not register the app for notifications: {e}");
    }
    let config_file = paths.config_file.clone();
    WindowsNotifier::new(move |action| {
        info!(?action, "notification clicked");
        match action {
            ClickAction::OpenConfigFile => open_config_file(&config_file),
            ClickAction::OpenStartDay => open_window(Some(Page::StartDay)),
            ClickAction::OpenEndWorkday => open_window(Some(Page::EndWorkday)),
            ClickAction::OpenToday => open_window(Some(Page::Today)),
        }
    })
}

/// Shows the window in a process of its own, on `page` or as it was. That process sees to it that
/// only one window is open.
fn open_window(page: Option<Page>) {
    let started = std::env::current_exe()
        .and_then(|exe| start_program(Command::new(exe).args(cli::ui_args(page))));
    if let Err(e) = started {
        error!(?page, "could not open the window: {e}");
    }
}

/// Handles *Open config file*. Uses Notepad because Windows often has no app set for `.toml`.
fn open_config_file(path: &Path) {
    write_config_if_missing(path);
    if let Err(e) = start_program(Command::new("notepad.exe").arg(path)) {
        error!(path = %path.display(), "could not open the config in Notepad: {e}");
    }
}

/// Starts another program and doesn't wait for it.
fn start_program(command: &mut Command) -> std::io::Result<()> {
    // By default the program would get copies of the app's own input and output. Some terminals, like
    // Git Bash, start the app with one that can't be copied, and then Windows starts nothing at all.
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
}

#[cfg(test)]
#[path = "tests/mod.rs"]
mod tests;
