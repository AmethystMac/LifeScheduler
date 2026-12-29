use super::*;

#[test]
fn a_window_that_does_not_exist_is_not_found() {
    let title = format!("LifeScheduler test, no such window {}", std::process::id());
    assert!(!bring_to_front(&title));
}
