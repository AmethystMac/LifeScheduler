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
