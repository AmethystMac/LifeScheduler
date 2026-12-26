//! The tray icon image, drawn in code until a real `.ico` asset exists.

/// Fill colour of the icon (opaque RGB).
pub const ICON_COLOR: [u8; 3] = [0x4E, 0x79, 0xA7];

/// The same circle as a PNG file, for places where Windows wants a file.
pub const ICON_PNG: &[u8] = include_bytes!("../../assets/icon.png");

/// RGBA pixels of a filled circle on a transparent square, `size` × `size`.
pub fn circle_rgba(size: u32) -> Vec<u8> {
    let centre = size as f32 / 2.0;
    let radius = centre - 1.0;
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 + 0.5 - centre;
            let dy = y as f32 + 0.5 - centre;
            let distance = (dx * dx + dy * dy).sqrt();
            // One pixel of soft edge so the circle isn't jagged at small sizes.
            let coverage = (radius - distance + 0.5).clamp(0.0, 1.0);
            rgba.extend_from_slice(&ICON_COLOR);
            rgba.push((coverage * 255.0).round() as u8);
        }
    }
    rgba
}

#[cfg(test)]
mod tests {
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
}
