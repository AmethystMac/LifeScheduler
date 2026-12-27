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
mod tests {
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    use super::*;

    // Long enough for a slow CI machine, short enough that a hang fails the test quickly.
    const LIMIT: Duration = Duration::from_secs(5);

    #[test]
    fn loop_stops_when_quit_is_asked_on_its_own_thread() {
        let (done_tx, done_rx) = mpsc::channel();
        thread::spawn(move || {
            LoopHandle::current().quit().unwrap();
            run(|| {});
            done_tx.send(()).unwrap();
        });
        done_rx
            .recv_timeout(LIMIT)
            .expect("the loop should have stopped");
    }

    #[test]
    fn loop_stops_when_quit_is_asked_from_another_thread() {
        let (handle_tx, handle_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        thread::spawn(move || {
            handle_tx.send(LoopHandle::current()).unwrap();
            run(|| {});
            done_tx.send(()).unwrap();
        });
        let handle = handle_rx
            .recv_timeout(LIMIT)
            .expect("the loop thread should hand over its handle");
        handle.quit().unwrap();
        done_rx
            .recv_timeout(LIMIT)
            .expect("the loop should have stopped");
    }

    #[test]
    fn the_callback_runs_after_a_message_and_can_end_the_loop() {
        let (done_tx, done_rx) = mpsc::channel();
        thread::spawn(move || {
            let main_loop = LoopHandle::current();
            main_loop.wake().unwrap();
            let mut calls = 0;
            run(|| {
                calls += 1;
                main_loop.quit().unwrap();
            });
            done_tx.send(calls).unwrap();
        });
        let calls = done_rx
            .recv_timeout(LIMIT)
            .expect("the callback should have ended the loop");
        assert_eq!(calls, 1);
    }
}
