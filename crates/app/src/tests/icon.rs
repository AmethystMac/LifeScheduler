use super::*;

fn pixel(rgba: &[u8], size: u32, x: u32, y: u32) -> &[u8] {
    let i = ((y * size + x) * 4) as usize;
    &rgba[i..i + 4]
}

#[test]
fn buffer_has_four_bytes_per_pixel() {
    assert_eq!(circle_rgba(32).len(), 32 * 32 * 4);
}

#[test]
fn the_icon_file_is_a_square_png() {
    assert!(ICON_PNG.starts_with(b"\x89PNG\r\n\x1a\n"));
    let (width, height) = (&ICON_PNG[16..20], &ICON_PNG[20..24]);
    assert_eq!(width, height);
}

#[test]
fn corners_are_transparent_and_centre_is_opaque_icon_colour() {
    let rgba = circle_rgba(32);
    assert_eq!(pixel(&rgba, 32, 0, 0)[3], 0);
    assert_eq!(pixel(&rgba, 32, 31, 31)[3], 0);
    let centre = pixel(&rgba, 32, 16, 16);
    assert_eq!(&centre[..3], &ICON_COLOR);
    assert_eq!(centre[3], 255);
}
