//! Tray icon and its menu.

use anyhow::Context;
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem};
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
    /// Show the page that starts the day.
    StartDay,
    /// Turn Work Mode on, or off if it is on.
    WorkMode,
    ReloadConfig,
    OpenConfigFile,
    Quit,
}

/// The tray icon. Dropping it removes the icon from the notification area.
pub struct Tray {
    icon: TrayIcon,
    menu: TrayMenu,
}

impl Tray {
    /// Creates the icon with `tooltip` and its menu.
    /// Must be called on the thread that runs the message loop.
    pub fn new(tooltip: &str) -> anyhow::Result<Self> {
        let menu = TrayMenu::new()?;
        let image = Icon::from_rgba(icon::circle_rgba(ICON_SIZE), ICON_SIZE, ICON_SIZE)
            .context("building the tray icon image")?;
        let icon = TrayIconBuilder::new()
            .with_icon(image)
            .with_tooltip(tooltip)
            .with_menu(Box::new(menu.menu.clone()))
            .with_menu_on_left_click(false)
            .build()
            .context("creating the tray icon")?;

        Ok(Self { icon, menu })
    }

    /// The next choice that hasn't been handled yet.
    pub fn next_choice(&self) -> Option<TrayChoice> {
        next_choice(
            TrayIconEvent::receiver().try_iter(),
            MenuEvent::receiver().try_iter().map(|event| event.id),
            &self.menu.choices,
        )
    }

    /// Offers *Start day…* in the menu, or takes it away.
    pub fn offer_start_day(&mut self, offer: bool) -> anyhow::Result<()> {
        self.menu.offer_start_day(offer)
    }

    /// Puts the check mark at *Work Mode*, or takes it away.
    pub fn show_work_mode(&self, on: bool) {
        self.menu.show_work_mode(on);
    }

    /// Replaces the text shown when the mouse is over the icon.
    pub fn set_tooltip(&self, tooltip: &str) -> anyhow::Result<()> {
        self.icon
            .set_tooltip(Some(tooltip))
            .context("changing the tray tooltip")
    }
}

/// The menu of the tray icon.
struct TrayMenu {
    menu: Menu,
    choices: Vec<(MenuId, TrayChoice)>,
    /// Only in the menu while there is a day to start.
    start_day: MenuItem,
    offers_start_day: bool,
    work_mode: CheckMenuItem,
}

/// Where *Start day…* goes: right after *Open Today*.
const START_DAY_POSITION: usize = 1;
/// Where *Work Mode* goes while *Start day…* isn't there: also after *Open Today*.
const WORK_MODE_POSITION: usize = 1;

impl TrayMenu {
    fn new() -> anyhow::Result<Self> {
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
        let work_mode = CheckMenuItem::new("Work Mode", true, false, None);
        menu.insert(&work_mode, WORK_MODE_POSITION)
            .context("adding Work Mode to the tray menu")?;
        choices.push((work_mode.id().clone(), TrayChoice::WorkMode));
        let start_day = MenuItem::new("Start day…", true, None);
        choices.push((start_day.id().clone(), TrayChoice::StartDay));
        Ok(Self {
            menu,
            choices,
            start_day,
            offers_start_day: false,
            work_mode,
        })
    }

    /// Windows flips the check mark by itself on every click, so what counts is what is shown and
    /// not what was asked for last.
    fn show_work_mode(&self, on: bool) {
        if self.work_mode.is_checked() != on {
            self.work_mode.set_checked(on);
        }
    }

    fn offer_start_day(&mut self, offer: bool) -> anyhow::Result<()> {
        if offer == self.offers_start_day {
            return Ok(());
        }
        // Also if it fails, so that it is tried once per change and not after every message.
        self.offers_start_day = offer;
        if offer {
            self.menu.insert(&self.start_day, START_DAY_POSITION)
        } else {
            self.menu.remove(&self.start_day)
        }
        .context("changing the tray menu")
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

    fn labels(menu: &TrayMenu) -> Vec<String> {
        let items = menu.menu.items();
        items
            .iter()
            .map(|item| match item.as_check_menuitem() {
                Some(item) => item.text(),
                None => item.as_menuitem_unchecked().text(),
            })
            .collect()
    }

    #[test]
    fn start_day_is_in_the_menu_only_while_it_is_offered() {
        let without = [
            "Open Today",
            "Work Mode",
            "Reload config",
            "Open config file",
            "Quit",
        ];
        let with = [
            "Open Today",
            "Start day…",
            "Work Mode",
            "Reload config",
            "Open config file",
            "Quit",
        ];
        let mut menu = TrayMenu::new().unwrap();
        assert_eq!(labels(&menu), without);
        // Being told the same twice must not add it twice.
        for (offer, expected) in [
            (true, &with[..]),
            (true, &with),
            (false, &without),
            (false, &without),
            (true, &with),
        ] {
            menu.offer_start_day(offer).unwrap();
            assert_eq!(labels(&menu), expected);
        }
    }

    #[test]
    fn choosing_start_day_is_understood() {
        let mut menu = TrayMenu::new().unwrap();
        menu.offer_start_day(true).unwrap();
        let id = menu.menu.items()[1].id().clone();
        let mut chosen = [id].into_iter();
        assert_eq!(
            next_choice(std::iter::empty(), &mut chosen, &menu.choices),
            Some(TrayChoice::StartDay)
        );
    }

    #[test]
    fn choosing_work_mode_is_understood() {
        let menu = TrayMenu::new().unwrap();
        let mut chosen = [menu.work_mode.id().clone()].into_iter();
        assert_eq!(
            next_choice(std::iter::empty(), &mut chosen, &menu.choices),
            Some(TrayChoice::WorkMode)
        );
    }

    #[test]
    fn the_check_mark_shows_what_it_is_told_even_after_a_click_flipped_it() {
        let menu = TrayMenu::new().unwrap();
        assert!(!menu.work_mode.is_checked());
        for (flipped, on) in [(true, true), (false, true), (false, false), (true, false)] {
            menu.work_mode.set_checked(flipped);
            menu.show_work_mode(on);
            assert_eq!(menu.work_mode.is_checked(), on, "flipped to {flipped}");
        }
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
