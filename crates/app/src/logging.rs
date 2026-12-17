//! Logging to a daily rolling file (the tray app has no console).

use std::path::Path;

use anyhow::Context;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{RollingFileAppender, Rotation};

const LOG_FILE_PREFIX: &str = "lifescheduler";
const LOG_FILE_SUFFIX: &str = "log";
const LOG_FILES_KEPT: usize = 14;

/// Starts logging to `log_dir\lifescheduler.YYYY-MM-DD.log` at `info` level and routes panics
/// into the log. Keep the returned guard alive until exit so buffered lines are written.
pub fn init(log_dir: &Path) -> anyhow::Result<WorkerGuard> {
    let appender = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix(LOG_FILE_PREFIX)
        .filename_suffix(LOG_FILE_SUFFIX)
        .max_log_files(LOG_FILES_KEPT)
        .build(log_dir)
        .with_context(|| format!("opening the log folder {}", log_dir.display()))?;
    let (writer, guard) = tracing_appender::non_blocking(appender);

    tracing_subscriber::fmt()
        .with_writer(writer)
        .with_ansi(false)
        .with_max_level(tracing::Level::INFO)
        .try_init()
        .map_err(|e| anyhow::anyhow!(e))
        .context("starting the logger")?;

    std::panic::set_hook(Box::new(|info| {
        tracing::error!("panic: {info}");
    }));

    Ok(guard)
}
