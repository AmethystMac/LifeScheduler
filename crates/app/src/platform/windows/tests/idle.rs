use super::*;

#[test]
fn idle_is_the_difference_between_now_and_the_last_input() {
    assert_eq!(idle_millis(10_000, 7_000), 3_000);
}

#[test]
fn input_right_now_means_zero_idle() {
    assert_eq!(idle_millis(5_000, 5_000), 0);
}

#[test]
fn idle_survives_the_32_bit_tick_wrap() {
    // 49.7 days after boot the 32-bit counter starts again at 0, the 64-bit one doesn't.
    let now = (1_u64 << 32) + 5;
    let last_input = u32::MAX - 4;
    assert_eq!(idle_millis(now, last_input), 10);
}

#[test]
fn idle_for_succeeds_with_a_plausible_value() {
    // The test runner may never have had input; the call must still succeed.
    let idle = idle_for().unwrap();
    assert!(idle < Duration::from_secs(50 * 24 * 3600));
}
