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
        "Replan from now",
        "Reload config",
        "Open config file",
        "Start with Windows",
        "Quit",
    ];
    let with = [
        "Open Today",
        "Start day…",
        "Work Mode",
        "Replan from now",
        "Reload config",
        "Open config file",
        "Start with Windows",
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
fn end_workday_is_in_the_menu_only_while_it_is_offered() {
    let with = |step: Option<&'static str>| {
        let mut expected = vec!["Open Today"];
        expected.extend(step);
        expected.extend([
            "Work Mode",
            "Replan from now",
            "Reload config",
            "Open config file",
            "Start with Windows",
            "Quit",
        ]);
        expected
    };
    let mut menu = TrayMenu::new().unwrap();
    for (start, end, expected) in [
        (true, false, with(Some("Start day…"))),
        (false, true, with(Some("End workday…"))),
        (false, true, with(Some("End workday…"))),
        (false, false, with(None)),
        (false, true, with(Some("End workday…"))),
        (true, false, with(Some("Start day…"))),
    ] {
        menu.offer_start_day(start).unwrap();
        menu.offer_end_workday(end).unwrap();
        assert_eq!(labels(&menu), expected);
    }
}

#[test]
fn choosing_end_workday_is_understood() {
    let mut menu = TrayMenu::new().unwrap();
    menu.offer_end_workday(true).unwrap();
    let id = menu.menu.items()[1].id().clone();
    let mut chosen = [id].into_iter();
    assert_eq!(
        next_choice(std::iter::empty(), &mut chosen, &menu.choices),
        Some(TrayChoice::EndWorkday)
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
fn replan_is_greyed_out_until_it_is_allowed() {
    let menu = TrayMenu::new().unwrap();
    let item = menu.menu.items()[2].as_menuitem_unchecked().clone();
    assert_eq!(item.text(), "Replan from now");
    assert!(!item.is_enabled());
    for allow in [true, true, false] {
        menu.allow_replan(allow);
        assert_eq!(item.is_enabled(), allow);
    }
}

#[test]
fn choosing_replan_is_understood() {
    let menu = TrayMenu::new().unwrap();
    let mut chosen = [menu.menu.items()[2].id().clone()].into_iter();
    assert_eq!(
        next_choice(std::iter::empty(), &mut chosen, &menu.choices),
        Some(TrayChoice::Replan)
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
fn choosing_start_with_windows_is_understood() {
    let menu = TrayMenu::new().unwrap();
    let mut chosen = [menu.start_with_windows.id().clone()].into_iter();
    assert_eq!(
        next_choice(std::iter::empty(), &mut chosen, &menu.choices),
        Some(TrayChoice::StartWithWindows)
    );
}

#[test]
fn the_check_mark_at_start_with_windows_is_right_even_after_a_click_flipped_it() {
    let menu = TrayMenu::new().unwrap();
    for (flipped, on) in [(true, true), (false, true), (false, false), (true, false)] {
        menu.start_with_windows.set_checked(flipped);
        menu.show_start_with_windows(on);
        assert_eq!(menu.start_with_windows.is_checked(), on, "to {flipped}");
        assert!(!menu.work_mode.is_checked());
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
