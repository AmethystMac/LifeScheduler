//! The app's icon, drawn in code until a real `.ico` asset exists.

/// Fill colour of the icon (opaque RGB).
pub const ICON_COLOR: [u8; 3] = [0x4E, 0x79, 0xA7];

/// The same circle as a PNG file, for places where Windows wants a file.
pub const ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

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
#[path = "tests/icon.rs"]
mod tests;
