use super::*;

#[test]
fn a_real_reading_succeeds_and_carries_the_given_time() {
    let sample = WindowsProbe::default().sample(1_234).unwrap();
    assert_eq!(sample.at, 1_234);
    // The test machine may have no window in front; an empty name is never reported.
    assert_ne!(sample.exe.as_deref(), Some(""));
    assert_ne!(sample.title.as_deref(), Some(""));
}

#[test]
fn a_failed_reader_uses_the_fallback() {
    let mut probe = WindowsProbe::default();
    assert!(probe.or_else("a test", Ok::<_, String>(true), false));
    assert!(!probe.or_else("a test", Err("broken"), false));
}
