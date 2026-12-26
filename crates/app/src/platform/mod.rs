//! Everything that talks to the operating system lives under this module, so the rest of the
//! app can be tested with fakes.

use lifescheduler_core::activity::Sample;

#[cfg(test)]
pub mod fake;
#[cfg(windows)]
pub mod windows;

/// Reads what the user is doing on the PC.
pub trait ActivityProbe {
    /// One reading, stamped with `now` (UTC Unix seconds).
    fn sample(&mut self, now: i64) -> anyhow::Result<Sample>;
}
