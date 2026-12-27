//! Where the screens are.

use ::windows::Win32::Foundation::RECT;
use ::windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect,
};

/// A rectangle on the desktop that all screens share, in pixels. `right` and `bottom` are just
/// outside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// The part of the screen nearest to `rect` that the taskbar leaves free.
pub fn work_area_near(rect: ScreenRect) -> Option<ScreenRect> {
    let rect = RECT {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `rect` and `info` are valid for the calls, and `cbSize` is set as required.
    let found = unsafe {
        let monitor = MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(monitor, &mut info).as_bool()
    };
    let area = info.rcWork;
    found.then_some(ScreenRect {
        left: area.left,
        top: area.top,
        right: area.right,
        bottom: area.bottom,
    })
}

#[cfg(test)]
mod tests {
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
}
