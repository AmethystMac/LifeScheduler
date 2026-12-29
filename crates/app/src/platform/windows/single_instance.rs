//! Single-instance guard backed by a named Win32 mutex.

use ::windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use ::windows::Win32::System::Threading::CreateMutexW;
use ::windows::core::HSTRING;

/// Name of the mutex held by the running daemon. `Local\` scopes it to the user's session.
pub const DAEMON_MUTEX_NAME: &str = r"Local\LifeScheduler.Daemon";

/// Name of the mutex held by the process that shows a window.
pub const UI_MUTEX_NAME: &str = r"Local\LifeScheduler.Ui";

/// Holds the named mutex while alive; dropping it lets another copy start.
pub struct SingleInstance {
    handle: HANDLE,
}

impl SingleInstance {
    /// Takes the mutex called `name`. Returns `Ok(None)` when another holder already exists.
    pub fn acquire(name: &str) -> ::windows::core::Result<Option<Self>> {
        let name = HSTRING::from(name);
        // SAFETY: `name` is a valid, null-terminated wide string that outlives the call, and
        // `None` asks for default security attributes.
        let handle = unsafe { CreateMutexW(None, false, &name)? };
        // CreateMutexW succeeds for an existing mutex too; the last error tells the two apart.
        // SAFETY: no other API call happens on this thread between CreateMutexW and this read.
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            // SAFETY: `handle` was just returned by CreateMutexW and is closed exactly once.
            unsafe { CloseHandle(handle)? };
            return Ok(None);
        }
        Ok(Some(Self { handle }))
    }
}

impl Drop for SingleInstance {
    fn drop(&mut self) {
        // SAFETY: the handle is owned by this guard and closed only here. Nothing useful can be
        // done if closing fails while dropping, and the OS releases it at process exit anyway.
        let _ = unsafe { CloseHandle(self.handle) };
    }
}

#[cfg(test)]
#[path = "tests/single_instance.rs"]
mod tests;
