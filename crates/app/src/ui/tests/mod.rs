use super::*;

/// Runs `claim` with 3 tries. The lock is free from try `free_from` on and the other window
/// can be found from try `window_from` on (1-based). Returns whether this process got the
/// lock, and how many times it asked for the lock and for the window.
fn claimed(free_from: u32, window_from: u32) -> (bool, u32, u32) {
    let (mut asked, mut looked) = (0, 0);
    let lock = claim(
        3,
        Duration::ZERO,
        || {
            asked += 1;
            Ok((asked >= free_from).then_some(()))
        },
        || {
            looked += 1;
            looked >= window_from
        },
    )
    .unwrap();
    (lock.is_some(), asked, looked)
}

/// The state to open with when the file holds `text`, or doesn't exist.
fn opened(test: &str, text: Option<&str>, page: Option<Page>) -> WindowState {
    let name = format!("lifescheduler-open-{test}-{}.toml", std::process::id());
    let file = std::env::temp_dir().join(name);
    let _ = std::fs::remove_file(&file);
    if let Some(text) = text {
        std::fs::write(&file, text).unwrap();
    }
    let state = state_to_open(&file, page);
    let _ = std::fs::remove_file(&file);
    state
}

#[test]
fn the_window_opens_as_it_was_left() {
    let text = "page = \"today\"\nmaximized = true\nwidth = 500.0\nheight = 600.0";
    for page in [None, Some(Page::Today)] {
        let state = opened("left", Some(text), page);
        assert_eq!(state.page, Page::Today);
        assert_eq!((state.maximized, state.size), (true, [500.0, 600.0]));
    }
}

#[test]
fn a_missing_or_broken_state_file_never_stops_the_window() {
    for (test, text) in [("missing", None), ("broken", Some("page = = ["))] {
        assert_eq!(opened(test, text, None), WindowState::default(), "{test}");
    }
}

#[test]
fn a_window_left_on_a_screen_that_is_gone_opens_within_reach() {
    let text = "x = 90000.0\ny = 90000.0\nscale = 1.0";
    let position = opened("gone", Some(text), None).position.unwrap();
    assert!(
        position.x < 90_000.0 && position.y < 90_000.0,
        "{position:?}"
    );
}

#[test]
fn a_page_with_nothing_left_to_do_leads_to_today() {
    for (page, steps, expected) in [
        (Page::StartDay, TO_START, Page::StartDay),
        (Page::StartDay, WORKING, Page::Today),
        (Page::StartDay, NOTHING, Page::Today),
        (Page::EndWorkday, TO_START, Page::Today),
        (Page::EndWorkday, WORKING, Page::EndWorkday),
        (Page::EndWorkday, NOTHING, Page::Today),
        (Page::Today, TO_START, Page::Today),
        (Page::Today, WORKING, Page::Today),
    ] {
        assert_eq!(page_to_show(page, steps), expected, "{page:?}, {steps:?}");
    }
}

const TO_START: NextSteps = NextSteps {
    start_day: true,
    end_workday: false,
};
const WORKING: NextSteps = NextSteps {
    start_day: false,
    end_workday: true,
};
const NOTHING: NextSteps = NextSteps {
    start_day: false,
    end_workday: false,
};

#[test]
fn the_page_buttons_change_the_page_and_are_only_there_while_there_is_something_to_do() {
    let texts = |steps| drawing::texts(|ui| page_buttons(ui, &mut { Page::Today }, steps));
    assert_eq!(texts(TO_START), ["Today", "Start day"]);
    assert_eq!(texts(WORKING), ["Today", "End workday"]);
    assert_eq!(texts(NOTHING), ["Today"]);
    let mut page = Page::Today;
    for (label, steps, expected) in [
        ("Start day", TO_START, Page::StartDay),
        ("Today", TO_START, Page::Today),
        ("End workday", WORKING, Page::EndWorkday),
    ] {
        drawing::click(label, 0, |ui| page_buttons(ui, &mut page, steps));
        assert_eq!(page, expected);
    }
}

const NEVER: u32 = u32::MAX;

#[test]
fn the_first_process_shows_the_window() {
    assert_eq!(claimed(1, NEVER), (true, 1, 0));
}

#[test]
fn a_second_process_brings_the_open_window_to_the_front_and_ends() {
    assert_eq!(claimed(NEVER, 1), (false, 1, 1));
}

#[test]
fn a_window_that_is_just_closing_is_replaced_by_a_new_one() {
    assert_eq!(claimed(3, NEVER), (true, 3, 2));
}

#[test]
fn a_window_that_is_just_opening_is_waited_for() {
    assert_eq!(claimed(NEVER, 2), (false, 2, 2));
}

#[test]
fn waiting_ends_when_nothing_happens() {
    assert_eq!(claimed(NEVER, NEVER), (false, 3, 3));
}

#[test]
fn a_lock_that_cannot_be_checked_is_an_error() {
    let result = claim::<()>(3, Duration::ZERO, || anyhow::bail!("no lock"), || true);
    assert_eq!(result.unwrap_err().to_string(), "no lock");
}
