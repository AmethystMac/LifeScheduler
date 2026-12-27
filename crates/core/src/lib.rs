//! Pure logic for LifeScheduler. Nothing in this crate touches Windows APIs, SQLite or the
//! system clock: callers pass the current time in, so everything can be tested with fixed times.
#![forbid(unsafe_code)]

pub mod activity;
pub mod classify;
pub mod config;
pub mod day;
pub mod planner;
pub mod spans;
pub mod targets;
pub mod time;

/// The LifeScheduler version, taken from the workspace `Cargo.toml`.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
