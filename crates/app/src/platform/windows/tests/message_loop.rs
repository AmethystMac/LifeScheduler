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
