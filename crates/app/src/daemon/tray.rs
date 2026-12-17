//! Tray icon and its menu.

use anyhow::Context;
use tray_icon::menu::{Menu, MenuId, MenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

use super::icon;

const ICON_SIZE: u32 = 32;

/// The tray icon. Dropping it removes the icon from the notification area.
pub struct Tray {
    _icon: TrayIcon,
    quit_id: MenuId,
}

impl Tray {
    /// Creates the icon with `tooltip` and a menu that holds only *Quit*.
    /// Must be called on the thread that runs the message loop.
    pub fn new(tooltip: &str) -> anyhow::Result<Self> {
        let quit = MenuItem::new("Quit", true, None);
        let menu = Menu::new();
        menu.append(&quit).context("adding Quit to the tray menu")?;

        let image = Icon::from_rgba(icon::circle_rgba(ICON_SIZE), ICON_SIZE, ICON_SIZE)
            .context("building the tray icon image")?;
        let tray_icon = TrayIconBuilder::new()
            .with_icon(image)
            .with_tooltip(tooltip)
            .with_menu(Box::new(menu))
            .build()
            .context("creating the tray icon")?;

        Ok(Self {
            _icon: tray_icon,
            quit_id: quit.id().clone(),
        })
    }

    /// Id of the *Quit* menu item, to match against menu events.
    pub fn quit_id(&self) -> &MenuId {
        &self.quit_id
    }
}
