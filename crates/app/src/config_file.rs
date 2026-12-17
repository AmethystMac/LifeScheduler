//! The user's `config.toml`: written on first run, then loaded on every start.

use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::path::Path;

use lifescheduler_core::config::{Config, DEFAULT_CONFIG_TOML};

/// The config the app runs with, plus the reason it fell back to the built-in default.
#[derive(Debug)]
pub struct LoadedConfig {
    pub config: Config,
    /// Set when the user's file couldn't be read or failed validation.
    pub error: Option<String>,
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

/// Loads `path`. If it can't be read or is invalid, returns the built-in default with the error.
pub fn load(path: &Path) -> LoadedConfig {
    let parsed = std::fs::read_to_string(path)
        .map_err(|e| format!("could not read {}: {e}", path.display()))
        .and_then(|text| {
            Config::from_toml_str(&text).map_err(|e| format!("{} has errors:\n{e}", path.display()))
        });
    match parsed {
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
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn temp_dir(test: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "lifescheduler-config-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn first_run_writes_the_default_config() {
        let dir = temp_dir("first-run");
        let path = dir.join("config.toml");
        assert!(write_default_if_missing(&path).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), DEFAULT_CONFIG_TOML);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_existing_config_is_never_overwritten() {
        let dir = temp_dir("existing");
        let path = dir.join("config.toml");
        std::fs::write(&path, "# my edits\n").unwrap();
        assert!(!write_default_if_missing(&path).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "# my edits\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_valid_file_loads_without_error() {
        let dir = temp_dir("valid");
        let path = dir.join("config.toml");
        std::fs::write(&path, DEFAULT_CONFIG_TOML).unwrap();
        let loaded = load(&path);
        assert!(loaded.error.is_none(), "{:?}", loaded.error);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_invalid_file_falls_back_to_the_default_and_names_the_line() {
        let dir = temp_dir("invalid");
        let path = dir.join("config.toml");
        // The default config aligns its values, so match the value and its comment.
        let bedtime = r#""23:30" # nothing is planned after this"#;
        assert!(
            DEFAULT_CONFIG_TOML.contains(bedtime),
            "default sets bedtime"
        );
        let broken = DEFAULT_CONFIG_TOML.replacen(bedtime, r#""99:99""#, 1);
        std::fs::write(&path, &broken).unwrap();

        let loaded = load(&path);
        let error = loaded.error.expect("invalid config is reported");
        assert!(error.contains("line "), "{error}");
        assert_eq!(loaded.config.settings.bedtime.to_string(), "23:30");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_file_falls_back_to_the_default() {
        let dir = temp_dir("missing");
        let loaded = load(&dir.join("nope.toml"));
        assert!(loaded.error.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
