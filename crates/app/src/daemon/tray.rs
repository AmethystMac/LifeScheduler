//! Tray icon and its menu.

use anyhow::Context;
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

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

/// What the user can choose from the tray menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuChoice {
    OpenToday,
    ReloadConfig,
    OpenConfigFile,
    Quit,
}

/// The tray icon. Dropping it removes the icon from the notification area.
pub struct Tray {
    icon: TrayIcon,
    choices: Vec<(MenuId, MenuChoice)>,
}

impl Tray {
    /// Creates the icon with `tooltip` and its menu.
    /// Must be called on the thread that runs the message loop.
    pub fn new(tooltip: &str) -> anyhow::Result<Self> {
        let menu = Menu::new();
        let mut choices = Vec::new();
        for (label, choice) in [
            ("Open Today", MenuChoice::OpenToday),
            ("Reload config", MenuChoice::ReloadConfig),
            ("Open config file", MenuChoice::OpenConfigFile),
            ("Quit", MenuChoice::Quit),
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
            .build()
            .context("creating the tray icon")?;

        Ok(Self { icon, choices })
    }

    /// The next menu choice that hasn't been handled yet.
    pub fn next_choice(&self) -> Option<MenuChoice> {
        let event = MenuEvent::receiver().try_recv().ok()?;
        self.choices
            .iter()
            .find(|(id, _)| *id == event.id)
            .map(|&(_, choice)| choice)
    }

    /// Replaces the text shown when the mouse is over the icon.
    pub fn set_tooltip(&self, tooltip: &str) -> anyhow::Result<()> {
        self.icon
            .set_tooltip(Some(tooltip))
            .context("changing the tray tooltip")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
