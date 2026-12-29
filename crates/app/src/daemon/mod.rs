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
mod tests {
    use std::path::PathBuf;

    use lifescheduler_core::config::DEFAULT_CONFIG_TOML;

    use super::*;
    use crate::platform::fake::{FakeAutostart, FakeNotifier};

    /// A config file in a folder of its own, removed again afterwards.
    struct TestConfig {
        dir: PathBuf,
        path: PathBuf,
    }

    impl TestConfig {
        fn new(test: &str) -> Self {
            let name = format!("lifescheduler-daemon-{test}-{}", std::process::id());
            let dir = std::env::temp_dir().join(name);
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("config.toml");
            Self { dir, path }
        }

        /// Writes the default config with this bedtime.
        fn set_bedtime(&self, bedtime: &str) {
            let new = format!("\"{bedtime}\" #");
            let text = DEFAULT_CONFIG_TOML.replacen("\"23:30\" #", &new, 1);
            assert_ne!(text, DEFAULT_CONFIG_TOML);
            std::fs::write(&self.path, text).unwrap();
        }

        /// Reloads and returns the bedtime that was applied, if any, and the result.
        fn reload(&self, notifier: &FakeNotifier) -> (Option<String>, Result<(), String>) {
            let mut applied = None;
            let result = reload_config(&self.path, notifier, |config| {
                applied = Some(config.settings.bedtime.to_string());
            });
            (applied, result.map_err(|e| e.summary))
        }
    }

    impl Drop for TestConfig {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// Tells the copy of the test program that the test below starts what to do.
    const STARTER_VARIABLE: &str = "LIFESCHEDULER_TEST_STARTER";

    #[test]
    fn a_started_program_does_not_get_the_input_and_output_of_the_app() {
        let test_program = std::env::current_exe().unwrap();
        if std::env::var_os(STARTER_VARIABLE).is_some() {
            // This is the copy, in the role of the app. The first program writes to its output and
            // the second one to its error output.
            start_program(Command::new(&test_program).arg("--list")).unwrap();
            start_program(Command::new(&test_program).arg("--no-such-option")).unwrap();
            return;
        }

        let name = "a_started_program_does_not_get_the_input_and_output_of_the_app";
        // Waits until nobody can write to the copy's output any more, also not what it started.
        let copy = Command::new(&test_program)
            .args(["--exact", &format!("daemon::tests::{name}")])
            .env(STARTER_VARIABLE, "1")
            .output()
            .unwrap();
        let output = String::from_utf8_lossy(&copy.stdout);
        let errors = String::from_utf8_lossy(&copy.stderr);
        assert!(copy.status.success(), "{output}{errors}");
        assert!(output.contains("1 passed"), "{output}");
        assert!(!output.contains(": test"), "{output}");
        assert_eq!(errors, "");
    }

    #[test]
    fn a_valid_config_is_applied_on_reload_without_a_notification() {
        let config = TestConfig::new("reload-valid");
        config.set_bedtime("23:45");
        let notifier = FakeNotifier::default();
        assert_eq!(config.reload(&notifier), (Some("23:45".to_owned()), Ok(())));
        assert_eq!(*notifier.shown.borrow(), []);
    }

    #[test]
    fn a_failed_reload_applies_nothing_and_shows_one_notification_with_the_problem() {
        let config = TestConfig::new("reload-broken");
        config.set_bedtime("99:99");
        let notifier = FakeNotifier::default();
        let (applied, result) = config.reload(&notifier);
        let problem = result.unwrap_err();
        assert_eq!(applied, None);
        assert!(problem.starts_with("line "), "{problem}");
        assert_eq!(
            *notifier.shown.borrow(),
            [Notification {
                title: "Config not reloaded".to_owned(),
                body: problem,
                on_click: ClickAction::OpenConfigFile,
                tag: None,
            }]
        );
    }

    #[test]
    fn a_reload_still_works_when_notifications_fail() {
        let config = TestConfig::new("reload-notifier-broken");
        let notifier = FakeNotifier {
            broken: true,
            ..FakeNotifier::default()
        };
        config.set_bedtime("99:99");
        let (applied, result) = config.reload(&notifier);
        assert_eq!(applied, None);
        assert!(result.unwrap_err().starts_with("line "));
        assert_eq!(notifier.shown.borrow().len(), 1);
        config.set_bedtime("23:45");
        assert_eq!(config.reload(&notifier).0.as_deref(), Some("23:45"));
    }

    #[test]
    fn starting_with_a_broken_config_shows_one_notification() {
        let config = TestConfig::new("start-broken");
        config.set_bedtime("99:99");
        let notifier = FakeNotifier::default();
        let loaded = load_config(&config.path, &notifier);
        assert_eq!(loaded.config.settings.bedtime.to_string(), "23:30");
        assert_eq!(
            *notifier.shown.borrow(),
            [Notification {
                title: "Using the built-in config".to_owned(),
                body: loaded.error.unwrap().summary,
                on_click: ClickAction::OpenConfigFile,
                tag: None,
            }]
        );
    }

    #[test]
    fn starting_with_a_valid_config_shows_nothing() {
        let config = TestConfig::new("start-valid");
        config.set_bedtime("23:45");
        let notifier = FakeNotifier::default();
        let loaded = load_config(&config.path, &notifier);
        assert_eq!(loaded.config.settings.bedtime.to_string(), "23:45");
        assert_eq!(*notifier.shown.borrow(), []);
    }

    #[test]
    fn the_first_start_turns_starting_with_windows_on() {
        let autostart = FakeAutostart::default();
        assert!(prepare_autostart(&autostart));
        assert!(autostart.enabled.get());
    }

    #[test]
    fn once_turned_off_it_stays_off_at_later_starts() {
        let autostart = FakeAutostart::default();
        prepare_autostart(&autostart);
        assert!(!switch_autostart(&autostart, false));
        for _ in 0..2 {
            assert!(!prepare_autostart(&autostart));
        }
        // Not even an attempt: that would undo switching it off in Task Manager.
        assert_eq!(*autostart.calls.borrow(), [true, false]);
    }

    #[test]
    fn while_it_is_on_every_start_sets_it_again_for_the_running_exe() {
        let autostart = FakeAutostart::default();
        for _ in 0..3 {
            assert!(prepare_autostart(&autostart));
        }
        assert_eq!(*autostart.calls.borrow(), [true, true, true]);
    }

    #[test]
    fn switching_starting_with_windows_returns_the_new_state() {
        let autostart = FakeAutostart::default();
        for on in [true, false, true] {
            assert_eq!(switch_autostart(&autostart, on), on);
            assert_eq!(autostart.enabled.get(), on);
        }
    }

    #[test]
    fn a_failed_switch_returns_what_is_really_set() {
        for on in [true, false] {
            let autostart = FakeAutostart {
                read_only: true,
                ..FakeAutostart::default()
            };
            autostart.enabled.set(on);
            assert_eq!(switch_autostart(&autostart, !on), on);
            assert_eq!(*autostart.calls.borrow(), [!on]);
        }
    }

    #[test]
    fn a_start_changes_nothing_if_the_state_cannot_be_read() {
        let autostart = FakeAutostart {
            unreadable: true,
            ..FakeAutostart::default()
        };
        assert!(!prepare_autostart(&autostart));
        assert!(autostart.calls.borrow().is_empty());
    }
}
