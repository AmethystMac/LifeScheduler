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
