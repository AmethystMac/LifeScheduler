//! Everything that talks to the operating system lives under this module, so the rest of the
//! app can be tested with fakes.

#[cfg(windows)]
pub mod windows;
