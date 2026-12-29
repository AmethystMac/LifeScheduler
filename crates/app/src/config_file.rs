//! The user's `config.toml`: written on first run, then loaded on every start.

use std::fmt;
use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::path::Path;

use lifescheduler_core::config::{Config, DEFAULT_CONFIG_TOML, Problem};

/// The config the app runs with, plus the reason it fell back to the built-in default.
#[derive(Debug)]
pub struct LoadedConfig {
    pub config: Config,
    /// Set when the user's file couldn't be read or failed validation.
    pub error: Option<ConfigFileError>,
}

/// Why the user's file can't be used. Displays every problem, for the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigFileError {
    /// The first problem on one line, for places with little room.
    pub summary: String,
    details: String,
}

impl fmt::Display for ConfigFileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.details)
    }
}

/// Writes the built-in default config to `path` unless a file is already there.
/// Returns `true` when it wrote the file.
pub fn write_default_if_missing(path: &Path) -> std::io::Result<bool> {
    // `create_new` fails if the file exists, so a user's file can never be replaced, even if
    // it appears between a check and the write.
    match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(mut file) => {
            file.write_all(DEFAULT_CONFIG_TOML.as_bytes())?;
            Ok(true)
        }
        Err(e) if e.kind() == ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e),
    }
}

/// Reads and checks the config at `path`.
pub fn read(path: &Path) -> Result<Config, ConfigFileError> {
    let text = std::fs::read_to_string(path).map_err(|e| ConfigFileError {
        summary: format!(
            "could not read {}",
            path.file_name().unwrap_or(path.as_os_str()).display()
        ),
        details: format!("could not read {}: {e}", path.display()),
    })?;
    Config::from_toml_str(&text).map_err(|e| ConfigFileError {
        summary: summarise(&e.problems),
        details: format!("{} has errors:\n{e}", path.display()),
    })
}

fn summarise(problems: &[Problem]) -> String {
    match problems {
        [] => "invalid config".to_owned(),
        [only] => only.to_string(),
        [first, rest @ ..] => format!("{first} (and {} more)", rest.len()),
    }
}

/// Loads `path`. If it can't be read or is invalid, returns the built-in default with the error.
pub fn load(path: &Path) -> LoadedConfig {
    match read(path) {
        Ok(config) => LoadedConfig {
            config,
            error: None,
        },
        Err(error) => LoadedConfig {
            config: Config::built_in(),
            error: Some(error),
        },
    }
}

#[cfg(test)]
#[path = "tests/config_file.rs"]
mod tests;
