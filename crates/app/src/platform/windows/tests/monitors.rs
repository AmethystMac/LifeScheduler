use super::*;

#[test]
fn a_place_far_off_every_screen_still_has_a_nearest_one() {
    let far = ScreenRect {
        left: 500_000,
        top: 500_000,
        right: 500_100,
        bottom: 500_030,
    };
    let area = work_area_near(far).unwrap();
    assert!(area.left < area.right && area.top < area.bottom, "{area:?}");
    assert!(area.right < far.left, "{area:?}");
}
