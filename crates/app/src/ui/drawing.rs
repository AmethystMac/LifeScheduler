//! Draws without a real window, for tests.

use eframe::egui;

/// Stands for a drawn triangle that points up.
pub const ARROW_UP: &str = "(up)";
/// Stands for a drawn triangle that points down.
pub const ARROW_DOWN: &str = "(down)";
/// Stands for a drawn triangle that points right.
pub const ARROW_RIGHT: &str = "(right)";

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
            // The tick of a checkbox has three points too, but it is an open line.
            egui::Shape::Path(path) if path.closed && path.points.len() == 3 => {
                let area = egui::Rect::from_points(&path.points);
                let at_left = |point: &&egui::Pos2| point.x < area.left() + 0.1;
                let above = |point: &&egui::Pos2| point.y < area.center().y;
                let arrow = if path.points.iter().filter(at_left).count() == 2 {
                    ARROW_RIGHT
                } else if path.points.iter().filter(above).count() == 1 {
                    ARROW_UP
                } else {
                    ARROW_DOWN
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

/// A window that remembers what was opened in it, as the real one does while it is open.
pub struct Screen(egui::Context);

impl Screen {
    pub fn new() -> Self {
        let ctx = egui::Context::default();
        // What is opened is there in the next frame, not bit by bit.
        ctx.all_styles_mut(|style| {
            style.animation_time = 0.0;
            // So are tooltips.
            style.interaction.tooltip_delay = 0.0;
            style.interaction.show_tooltips_only_when_still = false;
        });
        Self(ctx)
    }

    /// Every piece of text that `draw` puts on the screen.
    pub fn texts(&self, mut draw: impl FnMut(&mut egui::Ui)) -> Vec<String> {
        frame(&self.0, Vec::new(), &mut draw)
            .into_iter()
            .map(|(text, _)| text)
            .collect()
    }

    /// Every piece of text on the screen while the mouse is right of or left of the text `row` and
    /// above or below the text `column`.
    pub fn texts_with_mouse_at(
        &self,
        column: &str,
        row: &str,
        mut draw: impl FnMut(&mut egui::Ui),
    ) -> Vec<String> {
        let shown = frame(&self.0, Vec::new(), &mut draw);
        let place = |label: &str| {
            let found = shown.iter().find(|(text, _)| text == label);
            found
                .unwrap_or_else(|| panic!("{label:?} is not on the screen"))
                .1
        };
        let mouse = egui::pos2(place(column).x, place(row).y);
        frame(&self.0, vec![egui::Event::PointerMoved(mouse)], &mut draw);
        // A new tooltip is measured in its first frame and shown in the next one.
        self.texts(&mut draw);
        self.texts(draw)
    }

    /// Clicks on the `nth` (from 0) piece of text that says `label`.
    pub fn click(&self, label: &str, nth: usize, mut draw: impl FnMut(&mut egui::Ui)) {
        let (_, pos) = frame(&self.0, Vec::new(), &mut draw)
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
            frame(&self.0, events, &mut draw);
        }
    }
}

/// Every piece of text that `draw` puts on a new screen.
pub fn texts(draw: impl FnMut(&mut egui::Ui)) -> Vec<String> {
    Screen::new().texts(draw)
}

/// Clicks on the `nth` (from 0) piece of text that says `label` on a new screen.
pub fn click(label: &str, nth: usize, draw: impl FnMut(&mut egui::Ui)) {
    Screen::new().click(label, nth, draw);
}

/// Whether the fonts that come with the toolkit have every character of `text`. Others would show
/// up as an empty box.
pub fn can_show(text: &str) -> bool {
    let ctx = egui::Context::default();
    frame(&ctx, Vec::new(), &mut |_| {});
    ctx.fonts_mut(|fonts| fonts.has_glyphs(&egui::FontId::default(), text))
}
