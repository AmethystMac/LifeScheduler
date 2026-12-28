//! Starting the app when the user logs in to Windows.

use std::ffi::OsString;
use std::path::PathBuf;

use ::windows::core::HSTRING;
use anyhow::Context;

use crate::platform::Autostart;
use crate::platform::windows::registry;

/// Windows starts every program listed here at login.
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Where Windows keeps which of those programs the user switched off in Task Manager or Settings.
/// Microsoft doesn't document it. The first byte is odd for a program that is switched off, and a
/// program without a value is on.
const APPROVED_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
/// The app's own settings in the registry.
const APP_KEY: &str = r"Software\LifeScheduler";
/// The name of the app in the lists of Windows.
const ENTRY: &str = "LifeScheduler";
/// Exists once starting with Windows was turned on or off.
const WAS_SET: &str = "StartWithWindowsWasSet";

/// Starts an exe at login through the registry of the user.
pub struct WindowsAutostart {
    exe: PathBuf,
    run_key: String,
    approved_key: String,
    app_key: String,
}

impl WindowsAutostart {
    /// Turning it on makes Windows start the exe that is running now.
    pub fn for_this_exe() -> anyhow::Result<Self> {
        Ok(Self {
            exe: std::env::current_exe().context("finding the path of this exe")?,
            run_key: RUN_KEY.to_owned(),
            approved_key: APPROVED_KEY.to_owned(),
            app_key: APP_KEY.to_owned(),
        })
    }

    /// The command line for Windows. In quotes, because the path can have spaces.
    fn command(&self) -> HSTRING {
        let mut command = OsString::from("\"");
        command.push(&self.exe);
        command.push("\"");
        HSTRING::from(command.as_os_str())
    }
}

impl Autostart for WindowsAutostart {
    fn is_enabled(&self) -> anyhow::Result<bool> {
        let entry = registry::value(&self.run_key, ENTRY)
            .context("reading the start-up entry of the app")?;
        let approved = registry::value(&self.approved_key, ENTRY)
            .context("reading whether the app was switched off in Task Manager")?;
        Ok(entry.is_some() && !approved.is_some_and(|bytes| is_switched_off(&bytes)))
    }

    fn was_set(&self) -> anyhow::Result<bool> {
        let was_set = registry::value(&self.app_key, WAS_SET)
            .context("reading whether starting with Windows was ever set")?;
        Ok(was_set.is_some())
    }

    fn set(&self, on: bool) -> anyhow::Result<()> {
        if on {
            registry::set_string(&self.run_key, ENTRY, &self.command())
                .context("adding the app to the programs that start with Windows")?;
            registry::delete_value(&self.approved_key, ENTRY)
                .context("switching the app on in Task Manager")?;
        } else {
            registry::delete_value(&self.run_key, ENTRY)
                .context("removing the app from the programs that start with Windows")?;
        }
        registry::set_string(&self.app_key, WAS_SET, &HSTRING::from("1"))
            .context("remembering that starting with Windows was set")
    }
}

/// Whether this value of Task Manager says that the program is switched off.
fn is_switched_off(approved: &[u8]) -> bool {
    approved.first().is_some_and(|byte| byte % 2 == 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::windows::registry::testing::{TestKey, set_bytes, string};
    use crate::platform::windows::registry::value;

    const EXE: &str = r"C:\Users\Zoë\My apps\lifescheduler.exe";

    /// Start-up lists of a test's own, with another program in them.
    struct TestLists {
        _key: TestKey,
        autostart: WindowsAutostart,
    }

    impl TestLists {
        fn new(test: &str) -> Self {
            let key = TestKey::under("Software", test);
            let autostart = WindowsAutostart {
                exe: PathBuf::from(EXE),
                run_key: format!(r"{}\Run", key.0),
                approved_key: format!(r"{}\Approved", key.0),
                app_key: format!(r"{}\App", key.0),
            };
            let other = HSTRING::from("other.exe");
            registry::set_string(&autostart.run_key, "Other", &other).unwrap();
            set_bytes(&autostart.approved_key, "Other", &[3; 12]);
            Self {
                _key: key,
                autostart,
            }
        }

        fn entry(&self) -> Option<String> {
            string(&self.autostart.run_key, ENTRY)
        }

        /// What Task Manager does: the first byte says whether the program is on.
        fn set_in_task_manager(&self, first_byte: u8) {
            let mut bytes = [0; 12];
            bytes[0] = first_byte;
            set_bytes(&self.autostart.approved_key, ENTRY, &bytes);
        }

        fn assert_other_program_untouched(&self) {
            let other = string(&self.autostart.run_key, "Other");
            assert_eq!(other.as_deref(), Some("other.exe"));
            let approved = value(&self.autostart.approved_key, "Other").unwrap();
            assert_eq!(approved, Some(vec![3; 12]));
        }
    }

    #[test]
    fn it_can_be_turned_on_and_off_again() {
        let lists = TestLists::new("autostart-on-off");
        assert!(!lists.autostart.is_enabled().unwrap());
        for on in [true, true, false, false, true] {
            lists.autostart.set(on).unwrap();
            assert_eq!(lists.autostart.is_enabled().unwrap(), on);
            assert_eq!(lists.entry().is_some(), on);
        }
        lists.assert_other_program_untouched();
    }

    #[test]
    fn turning_it_on_or_off_is_remembered_as_a_choice() {
        for on in [true, false] {
            let lists = TestLists::new(&format!("autostart-was-set-{on}"));
            assert!(!lists.autostart.was_set().unwrap());
            lists.autostart.set(on).unwrap();
            assert!(lists.autostart.was_set().unwrap());
            lists.autostart.set(false).unwrap();
            assert!(lists.autostart.was_set().unwrap());
        }
    }

    #[test]
    fn the_path_is_in_quotes_because_it_can_have_spaces() {
        let lists = TestLists::new("autostart-quotes");
        lists.autostart.set(true).unwrap();
        assert_eq!(lists.entry(), Some(format!("\"{EXE}\"")));
    }

    #[test]
    fn an_entry_for_an_older_exe_counts_as_on_and_is_replaced() {
        let lists = TestLists::new("autostart-older");
        let older = HSTRING::from(r#""C:\old\lifescheduler.exe""#);
        registry::set_string(&lists.autostart.run_key, ENTRY, &older).unwrap();
        assert!(lists.autostart.is_enabled().unwrap());
        lists.autostart.set(true).unwrap();
        assert_eq!(lists.entry(), Some(format!("\"{EXE}\"")));
    }

    #[test]
    fn switched_off_in_task_manager_is_off_until_it_is_turned_on_here() {
        let lists = TestLists::new("autostart-task-manager");
        lists.autostart.set(true).unwrap();
        for (first_byte, on) in [(2, true), (3, false), (6, true), (7, false)] {
            lists.set_in_task_manager(first_byte);
            let is_enabled = lists.autostart.is_enabled().unwrap();
            assert_eq!(is_enabled, on, "first byte {first_byte}");
        }
        lists.autostart.set(true).unwrap();
        assert!(lists.autostart.is_enabled().unwrap());
        lists.assert_other_program_untouched();
    }

    #[test]
    fn switched_on_in_task_manager_is_still_off_without_an_entry() {
        let lists = TestLists::new("autostart-no-entry");
        lists.set_in_task_manager(2);
        assert!(!lists.autostart.is_enabled().unwrap());
    }
}
