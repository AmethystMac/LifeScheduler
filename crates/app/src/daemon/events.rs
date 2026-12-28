//! What the main thread tells the engine.

use std::sync::mpsc::Sender;

use lifescheduler_core::config::Config;
use lifescheduler_storage::SystemEvent;

/// A message to the engine thread. Times are UTC Unix seconds and say when it happened: after a
/// sleep, the engine may only get to a message once the PC is awake again.
#[derive(Debug)]
pub enum Event {
    System {
        at: i64,
        event: SystemEvent,
    },
    /// The user turned Work Mode on or off.
    WorkMode {
        at: i64,
        on: bool,
    },
    /// The user wants the rest of the day planned again.
    Replan {
        at: i64,
    },
    /// Use this config from now on.
    ReloadConfig(Box<Config>),
    /// Save everything and end the thread.
    Stop {
        at: i64,
        /// Answered once everything is saved and the database is closed.
        done: Sender<()>,
    },
}
