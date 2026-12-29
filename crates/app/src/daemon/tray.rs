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
    /// Show the page that ends the workday.
    EndWorkday,
    /// Turn Work Mode on, or off if it is on.
    WorkMode,
    /// Plan the rest of the day again.
    Replan,
    ReloadConfig,
    OpenConfigFile,
    /// Start the app at login, or no longer.
    StartWithWindows,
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

    /// Offers *End workday…* in the menu, or takes it away.
    pub fn offer_end_workday(&mut self, offer: bool) -> anyhow::Result<()> {
        self.menu.offer_end_workday(offer)
    }

    /// Puts the check mark at *Work Mode*, or takes it away.
    pub fn show_work_mode(&self, on: bool) {
        self.menu.show_work_mode(on);
    }

    /// Puts the check mark at *Start with Windows*, or takes it away.
    pub fn show_start_with_windows(&self, on: bool) {
        self.menu.show_start_with_windows(on);
    }

    /// Lets the user choose *Replan from now*, or greys it out.
    pub fn allow_replan(&self, allow: bool) {
        self.menu.allow_replan(allow);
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
    start_day: OptionalItem,
    /// Only in the menu while a workday is going on.
    end_workday: OptionalItem,
    work_mode: CheckMenuItem,
    /// Greyed out while there is no plan to change.
    replan: MenuItem,
    start_with_windows: CheckMenuItem,
}

/// Where the next step of the day goes, *Start day…* or *End workday…*: right after *Open Today*.
const NEXT_STEP_POSITION: usize = 1;
/// Where *Work Mode* goes while there is no next step: also after *Open Today*.
const WORK_MODE_POSITION: usize = 1;

/// A menu item for the next step of the day, which isn't always in the menu.
struct OptionalItem {
    item: MenuItem,
    is_offered: bool,
}

impl OptionalItem {
    fn new(label: &str) -> Self {
        Self {
            item: MenuItem::new(label, true, None),
            is_offered: false,
        }
    }

    /// Puts the item into `menu`, or takes it out.
    fn offer(&mut self, menu: &Menu, offer: bool) -> anyhow::Result<()> {
        if offer == self.is_offered {
            return Ok(());
        }
        // Also if it fails, so that it is tried once per change and not after every message.
        self.is_offered = offer;
        if offer {
            menu.insert(&self.item, NEXT_STEP_POSITION)
        } else {
            menu.remove(&self.item)
        }
        .context("changing the tray menu")
    }
}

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
        let replan = MenuItem::new("Replan from now", false, None);
        menu.insert(&replan, WORK_MODE_POSITION + 1)
            .context("adding Replan from now to the tray menu")?;
        choices.push((replan.id().clone(), TrayChoice::Replan));
        let start_day = OptionalItem::new("Start day…");
        choices.push((start_day.item.id().clone(), TrayChoice::StartDay));
        let end_workday = OptionalItem::new("End workday…");
        choices.push((end_workday.item.id().clone(), TrayChoice::EndWorkday));
        let start_with_windows = CheckMenuItem::new("Start with Windows", true, false, None);
        let before_quit = menu.items().len() - 1;
        menu.insert(&start_with_windows, before_quit)
            .context("adding Start with Windows to the tray menu")?;
        choices.push((
            start_with_windows.id().clone(),
            TrayChoice::StartWithWindows,
        ));
        Ok(Self {
            menu,
            choices,
            start_day,
            end_workday,
            work_mode,
            replan,
            start_with_windows,
        })
    }

    fn show_work_mode(&self, on: bool) {
        show_check_mark(&self.work_mode, on);
    }

    fn show_start_with_windows(&self, on: bool) {
        show_check_mark(&self.start_with_windows, on);
    }

    fn allow_replan(&self, allow: bool) {
        if self.replan.is_enabled() != allow {
            self.replan.set_enabled(allow);
        }
    }

    fn offer_start_day(&mut self, offer: bool) -> anyhow::Result<()> {
        self.start_day.offer(&self.menu, offer)
    }

    fn offer_end_workday(&mut self, offer: bool) -> anyhow::Result<()> {
        self.end_workday.offer(&self.menu, offer)
    }
}

/// Windows flips the check mark by itself on every click, so what counts is what is shown and not
/// what was asked for last.
fn show_check_mark(item: &CheckMenuItem, on: bool) {
    if item.is_checked() != on {
        item.set_checked(on);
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
#[path = "tests/tray.rs"]
mod tests;
