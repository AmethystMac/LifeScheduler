//! Tray icon and its menu.

use anyhow::Context;
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::icon;

const ICON_SIZE: u32 = 32;
const APP_NAME: &str = "LifeScheduler";
/// Windows shows at most this many UTF-16 units of a tooltip.
const TOOLTIP_MAX: usize = 127;

/// The tooltip text: the app's name, plus what is wrong with the config, if anything.
pub fn tooltip(config_problem: Option<&str>) -> String {
    let Some(problem) = config_problem else {
        return APP_NAME.to_owned();
    };
    let problem = problem.split_whitespace().collect::<Vec<_>>().join(" ");
    let text = format!("{APP_NAME} — config error, {problem}");
    if text.encode_utf16().count() <= TOOLTIP_MAX {
        return text;
    }
    let mut room = TOOLTIP_MAX - 1; // for the "…"
    let mut cut: String = text
        .chars()
        .take_while(|c| {
            let fits = c.len_utf16() <= room;
            room = room.saturating_sub(c.len_utf16());
            fits
        })
        .collect();
    cut.push('…');
    cut
}

/// What the user can ask for with the tray icon and its menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayChoice {
    /// Show the window as it was.
    OpenWindow,
    OpenToday,
    ReloadConfig,
    OpenConfigFile,
    Quit,
}

/// The tray icon. Dropping it removes the icon from the notification area.
pub struct Tray {
    icon: TrayIcon,
    choices: Vec<(MenuId, TrayChoice)>,
}

impl Tray {
    /// Creates the icon with `tooltip` and its menu.
    /// Must be called on the thread that runs the message loop.
    pub fn new(tooltip: &str) -> anyhow::Result<Self> {
        let menu = Menu::new();
        let mut choices = Vec::new();
        for (label, choice) in [
            ("Open Today", TrayChoice::OpenToday),
            ("Reload config", TrayChoice::ReloadConfig),
            ("Open config file", TrayChoice::OpenConfigFile),
            ("Quit", TrayChoice::Quit),
        ] {
            let item = MenuItem::new(label, true, None);
            menu.append(&item)
                .with_context(|| format!("adding {label} to the tray menu"))?;
            choices.push((item.id().clone(), choice));
        }

        let image = Icon::from_rgba(icon::circle_rgba(ICON_SIZE), ICON_SIZE, ICON_SIZE)
            .context("building the tray icon image")?;
        let icon = TrayIconBuilder::new()
            .with_icon(image)
            .with_tooltip(tooltip)
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .build()
            .context("creating the tray icon")?;

        Ok(Self { icon, choices })
    }

    /// The next choice that hasn't been handled yet.
    pub fn next_choice(&self) -> Option<TrayChoice> {
        next_choice(
            TrayIconEvent::receiver().try_iter(),
            MenuEvent::receiver().try_iter().map(|event| event.id),
            &self.choices,
        )
    }

    /// Replaces the text shown when the mouse is over the icon.
    pub fn set_tooltip(&self, tooltip: &str) -> anyhow::Result<()> {
        self.icon
            .set_tooltip(Some(tooltip))
            .context("changing the tray tooltip")
    }
}

/// Takes events from the icon and the menu until one of them means something.
fn next_choice(
    mut icon_events: impl Iterator<Item = TrayIconEvent>,
    mut menu_events: impl Iterator<Item = MenuId>,
    choices: &[(MenuId, TrayChoice)],
) -> Option<TrayChoice> {
    // Most icon events only say that the mouse is over it; they must not hold up the menu.
    if icon_events.any(|event| is_left_click(&event)) {
        return Some(TrayChoice::OpenWindow);
    }
    menu_events.find_map(|chosen| {
        choices
            .iter()
            .find(|(id, _)| *id == chosen)
            .map(|&(_, choice)| choice)
    })
}

/// Whether the left button was let go on the icon.
fn is_left_click(event: &TrayIconEvent) -> bool {
    matches!(
        event,
        TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        }
    )
}

#[cfg(test)]
mod tests {
    use tray_icon::dpi::PhysicalPosition;
    use tray_icon::{Rect, TrayIconId};

    use super::*;

    fn click(button: MouseButton, button_state: MouseButtonState) -> TrayIconEvent {
        TrayIconEvent::Click {
            id: TrayIconId::new("test"),
            position: PhysicalPosition::default(),
            rect: Rect::default(),
            button,
            button_state,
        }
    }

    fn mouse_move() -> TrayIconEvent {
        TrayIconEvent::Move {
            id: TrayIconId::new("test"),
            position: PhysicalPosition::default(),
            rect: Rect::default(),
        }
    }

    /// Every choice made by these events, in the order they are handled.
    fn choices(icon_events: Vec<TrayIconEvent>, menu_events: &[&str]) -> Vec<TrayChoice> {
        let items = [
            (MenuId::new("today"), TrayChoice::OpenToday),
            (MenuId::new("quit"), TrayChoice::Quit),
        ];
        let mut icon_events = icon_events.into_iter();
        let mut menu_events = menu_events.iter().map(MenuId::new);
        std::iter::from_fn(|| next_choice(&mut icon_events, &mut menu_events, &items)).collect()
    }

    #[test]
    fn a_left_click_opens_the_window_once() {
        assert_eq!(
            choices(
                vec![
                    mouse_move(),
                    click(MouseButton::Left, MouseButtonState::Down),
                    click(MouseButton::Left, MouseButtonState::Up),
                    mouse_move(),
                ],
                &[]
            ),
            [TrayChoice::OpenWindow]
        );
    }

    #[test]
    fn other_buttons_and_moving_the_mouse_do_not_open_the_window() {
        assert_eq!(
            choices(
                vec![
                    mouse_move(),
                    click(MouseButton::Right, MouseButtonState::Down),
                    click(MouseButton::Right, MouseButtonState::Up),
                    click(MouseButton::Middle, MouseButtonState::Up),
                ],
                &[]
            ),
            []
        );
    }

    #[test]
    fn a_menu_choice_is_found_behind_mouse_movement() {
        assert_eq!(
            choices(vec![mouse_move(), mouse_move()], &["today", "quit"]),
            [TrayChoice::OpenToday, TrayChoice::Quit]
        );
    }

    #[test]
    fn an_unknown_menu_item_does_not_hide_the_next_one() {
        assert_eq!(choices(vec![], &["bogus", "quit"]), [TrayChoice::Quit]);
    }

    #[test]
    fn the_tooltip_is_just_the_name_when_the_config_is_fine() {
        assert_eq!(tooltip(None), "LifeScheduler");
    }

    #[test]
    fn the_tooltip_names_the_config_problem() {
        assert_eq!(
            tooltip(Some("line 288: unknown category")),
            "LifeScheduler — config error, line 288: unknown category"
        );
    }

    #[test]
    fn a_long_problem_is_cut_to_what_windows_can_show() {
        // Each emoji takes two UTF-16 units; cutting one in half would show garbage.
        for problem in [
            "x".repeat(300),
            "🎮".repeat(300),
            format!("x{}", "🎮".repeat(300)),
        ] {
            let text = tooltip(Some(&problem));
            let units = text.encode_utf16().count();
            assert!((TOOLTIP_MAX - 1..=TOOLTIP_MAX).contains(&units), "{units}");
            assert!(text.ends_with('…'), "{text}");
        }
    }

    #[test]
    fn a_problem_over_several_lines_is_shown_on_one() {
        assert_eq!(
            tooltip(Some("line 3: bad\n  value")),
            "LifeScheduler — config error, line 3: bad value"
        );
    }
}
