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
mod tests {
    use super::*;

    // Each test uses its own name so tests running in parallel don't see each other.
    fn unique_name(test: &str) -> String {
        format!(r"Local\LifeScheduler.Test.{test}.{}", std::process::id())
    }

    #[test]
    fn second_acquire_of_the_same_name_is_refused() {
        let name = unique_name("second");
        let first = SingleInstance::acquire(&name).unwrap();
        assert!(first.is_some());
        let second = SingleInstance::acquire(&name).unwrap();
        assert!(second.is_none());
    }

    #[test]
    fn name_is_free_again_after_the_holder_is_dropped() {
        let name = unique_name("drop");
        let first = SingleInstance::acquire(&name).unwrap();
        assert!(first.is_some());
        drop(first);
        assert!(SingleInstance::acquire(&name).unwrap().is_some());
    }

    #[test]
    fn mutexes_are_session_local() {
        assert!(DAEMON_MUTEX_NAME.starts_with(r"Local\"));
        assert!(UI_MUTEX_NAME.starts_with(r"Local\"));
    }

    #[test]
    fn the_daemon_and_a_window_can_run_at_the_same_time() {
        assert_ne!(DAEMON_MUTEX_NAME, UI_MUTEX_NAME);
    }
}
