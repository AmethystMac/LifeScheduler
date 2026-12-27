// No console window for the tray app.
#![cfg_attr(windows, windows_subsystem = "windows")]
// These modules are cross-platform, but only the Windows daemon calls them so far.
#![cfg_attr(
    not(windows),
    allow(dead_code, reason = "only the Windows daemon uses these modules")
)]

mod cli;
mod config_file;
#[cfg(windows)]
mod daemon;
#[cfg(windows)]
mod icon;
mod logging;
mod paths;
mod platform;
#[cfg(windows)]
mod probe;
#[cfg(windows)]
mod ui;

#[cfg(windows)]
fn main() -> anyhow::Result<()> {
    match cli::parse(std::env::args().skip(1))? {
        cli::Mode::Daemon => daemon::run(),
        cli::Mode::Probe => probe::run(),
        cli::Mode::Ui(page) => ui::run(page),
    }
}

#[cfg(not(windows))]
fn main() -> anyhow::Result<()> {
    cli::parse(std::env::args().skip(1))?;
    anyhow::bail!("lifescheduler only runs on Windows")
}
