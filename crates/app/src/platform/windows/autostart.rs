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
#[path = "tests/autostart.rs"]
mod tests;
