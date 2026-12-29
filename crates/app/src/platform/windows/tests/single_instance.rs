use super::*;

// Each test uses its own name so tests running in parallel don't see each other.
fn unique_name(test: &str) -> String {
    format!(r"Local\LifeScheduler.Test.{test}.{}", std::process::id())
}

#[test]
fn second_acquire_of_the_same_name_is_refused() {
    let name = unique_name("second");
    let first = SingleInstance::acquire(&name).unwrap();
    assert!(first.is_some());
    let second = SingleInstance::acquire(&name).unwrap();
    assert!(second.is_none());
}

#[test]
fn name_is_free_again_after_the_holder_is_dropped() {
    let name = unique_name("drop");
    let first = SingleInstance::acquire(&name).unwrap();
    assert!(first.is_some());
    drop(first);
    assert!(SingleInstance::acquire(&name).unwrap().is_some());
}

#[test]
fn mutexes_are_session_local() {
    assert!(DAEMON_MUTEX_NAME.starts_with(r"Local\"));
    assert!(UI_MUTEX_NAME.starts_with(r"Local\"));
}

#[test]
fn the_daemon_and_a_window_can_run_at_the_same_time() {
    assert_ne!(DAEMON_MUTEX_NAME, UI_MUTEX_NAME);
}
