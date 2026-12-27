//! Where the app keeps its files: `%APPDATA%\LifeScheduler\`.

use std::path::{Path, PathBuf};

use anyhow::Context;

const APP_FOLDER: &str = "LifeScheduler";

/// Locations of the app's files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    pub root: PathBuf,
    pub config_file: PathBuf,
    pub db_file: PathBuf,
    pub log_dir: PathBuf,
    /// The icon Windows shows on notifications; it only takes one from a file.
    pub icon_file: PathBuf,
    /// How the window looked when it was last open.
    pub window_file: PathBuf,
}

impl AppPaths {
    /// Paths inside the user's roaming app-data folder (`%APPDATA%` on Windows).
    pub fn resolve() -> anyhow::Result<Self> {
        let base = directories::BaseDirs::new().context("finding the user's app-data folder")?;
        Ok(Self::under(base.config_dir()))
    }

    /// Paths inside `<base>\LifeScheduler\`.
    pub fn under(base: &Path) -> Self {
        let root = base.join(APP_FOLDER);
        Self {
            config_file: root.join("config.toml"),
            db_file: root.join("data.db"),
            log_dir: root.join("logs"),
            icon_file: root.join("icon.png"),
            window_file: root.join("window.toml"),
            root,
        }
    }

    /// Creates the app folder and the log folder if they don't exist yet.
    pub fn create_dirs(&self) -> anyhow::Result<()> {
        std::fs::create_dir_all(&self.log_dir)
            .with_context(|| format!("creating {}", self.log_dir.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_live_in_the_app_folder() {
        let paths = AppPaths::under(Path::new(r"C:\Users\me\AppData\Roaming"));
        let root = PathBuf::from(r"C:\Users\me\AppData\Roaming\LifeScheduler");
        assert_eq!(paths.root, root);
        assert_eq!(paths.config_file, root.join("config.toml"));
        assert_eq!(paths.db_file, root.join("data.db"));
        assert_eq!(paths.log_dir, root.join("logs"));
        assert_eq!(paths.icon_file, root.join("icon.png"));
        assert_eq!(paths.window_file, root.join("window.toml"));
    }

    #[test]
    fn create_dirs_makes_root_and_logs_and_is_repeatable() {
        let base = std::env::temp_dir().join(format!("lifescheduler-paths-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let paths = AppPaths::under(&base);
        paths.create_dirs().unwrap();
        paths.create_dirs().unwrap();
        assert!(paths.root.is_dir());
        assert!(paths.log_dir.is_dir());
        let _ = std::fs::remove_dir_all(&base);
    }
}
