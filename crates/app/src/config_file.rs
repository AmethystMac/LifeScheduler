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
        let bedtime = r#""23:30" # the first plan of a day ends here"#;
        assert!(
            DEFAULT_CONFIG_TOML.contains(bedtime),
            "default sets bedtime"
        );
        let broken = DEFAULT_CONFIG_TOML.replacen(bedtime, r#""99:99""#, 1);
        std::fs::write(&path, &broken).unwrap();

        let loaded = load(&path);
        let error = loaded
            .error
            .expect("invalid config is reported")
            .to_string();
        assert!(error.contains("line "), "{error}");
        assert_eq!(loaded.config.settings.bedtime.to_string(), "23:30");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_summary_is_the_first_problem_and_how_many_more_there_are() {
        let dir = temp_dir("summary");
        let path = dir.join("config.toml");
        let summary = |text: &str| {
            std::fs::write(&path, text).unwrap();
            read(&path).expect_err("the config is invalid").summary
        };
        let bad_rule = "\n[[rule]]\ncategory = \"Nope\"\nexe = [\"a.exe\"]\n";
        let line = DEFAULT_CONFIG_TOML.lines().count() + 3;

        let one = summary(&format!("{DEFAULT_CONFIG_TOML}{bad_rule}"));
        assert!(one.starts_with(&format!("line {line}: ")), "{one}");
        assert!(one.contains("Nope"), "{one}");
        assert!(!one.contains("more"), "{one}");

        let three = summary(&format!("{DEFAULT_CONFIG_TOML}{}", bad_rule.repeat(3)));
        assert!(three.starts_with(&format!("line {line}: ")), "{three}");
        assert!(three.ends_with(" (and 2 more)"), "{three}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_summary_of_a_missing_file_says_so_without_the_whole_path() {
        let dir = temp_dir("missing-summary");
        let error = read(&dir.join("config.toml")).expect_err("there is no file");
        assert_eq!(error.summary, "could not read config.toml");
        assert!(error.to_string().contains(&dir.display().to_string()));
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
