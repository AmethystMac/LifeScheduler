//! The always-on tray process.

mod engine;
mod events;
mod icon;
mod tray;

use std::path::Path;
use std::process::Command;

use anyhow::Context;
use chrono::{Local, Utc};
use lifescheduler_core::config::Config;
use lifescheduler_storage::{Db, SCHEMA_VERSION, SystemEvent};
use tracing::{error, info, warn};

use self::engine::{Engine, EngineHandle};
use self::tray::{MenuChoice, Tray};
use crate::config_file::{self, ConfigFileError};
use crate::logging;
use crate::paths::AppPaths;
use crate::platform::windows::activity_probe::WindowsProbe;
use crate::platform::windows::message_loop::{self, LoopHandle};
use crate::platform::windows::session::{SessionEvent, SessionWatcher};
use crate::platform::windows::single_instance::{DAEMON_MUTEX_NAME, SingleInstance};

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
    write_config_if_missing(&paths.config_file);
    let loaded = config_file::load(&paths.config_file);
    match &loaded.error {
        None => info!(path = %paths.config_file.display(), "config loaded"),
        Some(problem) => error!("using the built-in config because {problem}"),
    }
    let db = Db::open(&paths.db_file)
        .with_context(|| format!("opening the database {}", paths.db_file.display()))?;
    info!(path = %paths.db_file.display(), schema = SCHEMA_VERSION, "database ready");

    let config_problem = loaded.error.as_ref().map(|e| e.summary.as_str());
    let tray = Tray::new(&tray::tooltip(config_problem))?;
    let main_loop = LoopHandle::current();

    let engine = Engine::start(db, loaded.config, WindowsProbe::default(), Local, now())?;
    let engine = engine::spawn(engine, now)?;
    let _watcher = watch_session(engine.clone(), main_loop)?;
    info!("tracking started");
    message_loop::run(|| {
        while let Some(choice) = tray.next_choice() {
            info!(?choice, "chosen from the tray");
            match choice {
                MenuChoice::ReloadConfig => reload(&paths.config_file, &engine, &tray),
                MenuChoice::OpenConfigFile => open_config_file(&paths.config_file),
                MenuChoice::Quit => {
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

/// Creates the config file with the defaults if there is none.
fn write_config_if_missing(path: &Path) {
    match config_file::write_default_if_missing(path) {
        Ok(true) => info!(path = %path.display(), "wrote the default config"),
        Ok(false) => {}
        Err(e) => warn!(path = %path.display(), "could not write the default config: {e}"),
    }
}

/// Handles *Reload config*: the tooltip shows what is wrong until a reload works.
fn reload(path: &Path, engine: &EngineHandle, tray: &Tray) {
    let result = reload_config(path, |config| engine.reload_config(config));
    if let Err(problem) = &result {
        error!("keeping the current config because {problem}");
    }
    let problem = result.as_ref().err().map(|e| e.summary.as_str());
    if let Err(e) = tray.set_tooltip(&tray::tooltip(problem)) {
        warn!("{e:#}");
    }
}

/// Reads the config again and hands it to `apply`. If it can't be used, `apply` isn't called, so
/// the config in use stays.
fn reload_config(path: &Path, apply: impl FnOnce(Config)) -> Result<(), ConfigFileError> {
    config_file::read(path).map(apply)
}

/// Handles *Open config file*. Uses Notepad because Windows often has no app set for `.toml`.
fn open_config_file(path: &Path) {
    write_config_if_missing(path);
    if let Err(e) = Command::new("notepad.exe").arg(path).spawn() {
        error!(path = %path.display(), "could not open the config in Notepad: {e}");
    }
}

#[cfg(test)]
mod tests {
    use lifescheduler_core::config::DEFAULT_CONFIG_TOML;

    use super::*;

    #[test]
    fn a_reload_applies_a_valid_config_and_drops_a_broken_one() {
        let dir = std::env::temp_dir().join(format!("lifescheduler-reload-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        let bedtime = |text: &str| {
            std::fs::write(&path, text).unwrap();
            let mut applied = None;
            let result = reload_config(&path, |config| {
                applied = Some(config.settings.bedtime.to_string());
            });
            (applied, result.map_err(|e| e.summary))
        };

        let edited = DEFAULT_CONFIG_TOML.replacen("\"23:30\" #", "\"23:45\" #", 1);
        assert_eq!(bedtime(&edited), (Some("23:45".to_owned()), Ok(())));

        let broken = DEFAULT_CONFIG_TOML.replacen("\"23:30\" #", "\"99:99\" #", 1);
        let (applied, result) = bedtime(&broken);
        assert_eq!(applied, None);
        assert!(result.unwrap_err().starts_with("line "));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
