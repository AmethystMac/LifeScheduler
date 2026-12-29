//! The Win32 message loop of the daemon's main thread, and a way to stop it from any thread.

use ::windows::Win32::Foundation::{LPARAM, WPARAM};
use ::windows::Win32::System::Threading::GetCurrentThreadId;
use ::windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, PostQuitMessage,
    PostThreadMessageW, TranslateMessage, WM_NULL, WM_QUIT,
};

/// Points at one thread's message loop so it can be asked to stop, even from another thread.
#[derive(Debug, Clone, Copy)]
pub struct LoopHandle {
    thread_id: u32,
}

impl LoopHandle {
    /// Handle to the calling thread's loop.
    pub fn current() -> Self {
        // A thread only gets a message queue once it touches one, and a quit posted from
        // another thread before that would be lost. Peeking creates the queue right away.
        let mut msg = MSG::default();
        // SAFETY: `msg` is a valid, writable MSG; PM_NOREMOVE leaves any message in the queue.
        unsafe {
            let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        }
        // SAFETY: GetCurrentThreadId has no preconditions.
        let thread_id = unsafe { GetCurrentThreadId() };
        Self { thread_id }
    }

    /// Makes the loop go round once, so that it calls `after_message`.
    pub fn wake(self) -> ::windows::core::Result<()> {
        // SAFETY: only posts an empty message; no pointers involved.
        unsafe { PostThreadMessageW(self.thread_id, WM_NULL, WPARAM(0), LPARAM(0)) }
    }

    /// Asks the loop to stop: [`run`] returns once it reaches this request.
    pub fn quit(self) -> ::windows::core::Result<()> {
        // SAFETY: both calls only post a message; they take no pointers.
        unsafe {
            if GetCurrentThreadId() == self.thread_id {
                PostQuitMessage(0);
                Ok(())
            } else {
                PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0))
            }
        }
    }
}

/// Pumps messages for every window on this thread until a quit is requested. Calls
/// `after_message` after each one, on this thread.
pub fn run(mut after_message: impl FnMut()) {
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
        after_message();
    }
}

#[cfg(test)]
#[path = "tests/message_loop.rs"]
mod tests;
