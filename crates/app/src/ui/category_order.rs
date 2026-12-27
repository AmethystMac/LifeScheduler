//! The list with which the user puts the categories in order.

use eframe::egui;

const ARROW_BUTTON: egui::Vec2 = egui::vec2(22.0, 16.0);
const ARROW: egui::Vec2 = egui::vec2(9.0, 6.0);

/// The order of the categories, highest priority first.
pub struct CategoryOrder {
    /// The order until the user changes it.
    default: Vec<String>,
    order: Vec<String>,
}

impl CategoryOrder {
    pub fn new(default: Vec<String>) -> Self {
        Self {
            order: default.clone(),
            default,
        }
    }

    /// Starts again from `default`. If that is what it started from, the user's changes stay.
    pub fn use_default(&mut self, default: Vec<String>) {
        if self.default != default {
            *self = Self::new(default);
        }
    }

    /// Forgets what the user has changed.
    pub fn reset(&mut self) {
        self.order.clone_from(&self.default);
    }

    /// The new order, or `None` if it is the same as at first.
    pub fn changed(&self) -> Option<Vec<String>> {
        (self.order != self.default).then(|| self.order.clone())
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    /// Draws the list under `title`, with arrows to move a category up or down.
    pub fn draw(&mut self, ui: &mut egui::Ui, title: &str) {
        ui.strong(title);
        let last = self.order.len().saturating_sub(1);
        let mut swap = None;
        for (row, category) in self.order.iter().enumerate() {
            ui.horizontal(|ui| {
                if arrow_button(ui, row > 0, Direction::Up) {
                    swap = Some((row, row - 1));
                }
                if arrow_button(ui, row < last, Direction::Down) {
                    swap = Some((row, row + 1));
                }
                ui.label(category);
            });
        }
        if let Some((a, b)) = swap {
            self.order.swap(a, b);
        }
        let reset = egui::Button::new("Reset order");
        if ui.add_enabled(self.order != self.default, reset).clicked() {
            self.reset();
        }
    }
}

#[derive(Clone, Copy)]
enum Direction {
    Up,
    Down,
}

/// A small button with an arrow. Returns whether it was clicked. The arrow is drawn, because the
/// fonts that come with the toolkit don't have one.
fn arrow_button(ui: &mut egui::Ui, enabled: bool, direction: Direction) -> bool {
    let (rotation, hint) = match direction {
        Direction::Up => (std::f32::consts::PI, "Move up"),
        Direction::Down => (0.0, "Move down"),
    };
    ui.add_enabled_ui(enabled, |ui| {
        let button = ui.add(egui::Button::new("").min_size(ARROW_BUTTON));
        let color = ui.style().interact(&button).text_color();
        let area = egui::Rect::from_center_size(button.rect.center(), ARROW);
        ui.painter()
            .add(egui::Shape::rotated_triangle(area, rotation, color));
        button.on_hover_text(hint).clicked()
    })
    .inner
}
