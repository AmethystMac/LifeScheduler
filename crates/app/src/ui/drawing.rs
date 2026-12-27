//! Draws without a real window, for tests.

use eframe::egui;

/// Stands for a drawn triangle that points up.
pub const ARROW_UP: &str = "(up)";
/// Stands for a drawn triangle that points down.
pub const ARROW_DOWN: &str = "(down)";

/// Every piece of text and every arrow that `draw` puts on the screen, and where.
fn frame(
    ctx: &egui::Context,
    events: Vec<egui::Event>,
    draw: &mut impl FnMut(&mut egui::Ui),
) -> Vec<(String, egui::Pos2)> {
    fn collect(shape: &egui::Shape, texts: &mut Vec<(String, egui::Pos2)>) {
        match shape {
            egui::Shape::Text(text) => {
                let middle = text.visual_bounding_rect().center();
                texts.push((text.galley.text().to_owned(), middle));
            }
            egui::Shape::Path(path) if path.points.len() == 3 => {
                let area = egui::Rect::from_points(&path.points);
                let above = |point: &&egui::Pos2| point.y < area.center().y;
                let arrow = match path.points.iter().filter(above).count() {
                    1 => ARROW_UP,
                    _ => ARROW_DOWN,
                };
                texts.push((arrow.to_owned(), area.center()));
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, texts)),
            _ => {}
        }
    }
    let input = egui::RawInput {
        events,
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| draw(ui));
    // There is no screen to send the font image to; egui insists that this is on purpose.
    output.textures_delta.clear();
    let mut texts = Vec::new();
    for clipped in &output.shapes {
        collect(&clipped.shape, &mut texts);
    }
    texts
}

/// Every piece of text that `draw` puts on the screen.
pub fn texts(mut draw: impl FnMut(&mut egui::Ui)) -> Vec<String> {
    frame(&egui::Context::default(), Vec::new(), &mut draw)
        .into_iter()
        .map(|(text, _)| text)
        .collect()
}

/// Clicks on the `nth` (from 0) piece of text that says `label`.
pub fn click(label: &str, nth: usize, mut draw: impl FnMut(&mut egui::Ui)) {
    let ctx = egui::Context::default();
    let (_, pos) = frame(&ctx, Vec::new(), &mut draw)
        .into_iter()
        .filter(|(text, _)| text == label)
        .nth(nth)
        .unwrap_or_else(|| panic!("{label:?} is not on the screen"));
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    for events in [
        vec![egui::Event::PointerMoved(pos)],
        vec![button(true)],
        vec![button(false)],
    ] {
        frame(&ctx, events, &mut draw);
    }
}

/// Whether the fonts that come with the toolkit have every character of `text`. Others would show
/// up as an empty box.
pub fn can_show(text: &str) -> bool {
    let ctx = egui::Context::default();
    frame(&ctx, Vec::new(), &mut |_| {});
    ctx.fonts_mut(|fonts| fonts.has_glyphs(&egui::FontId::default(), text))
}
