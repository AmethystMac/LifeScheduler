use super::*;

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

#[test]
fn no_arguments_starts_the_daemon() {
    assert_eq!(parse(args(&[])).unwrap(), Mode::Daemon);
}

#[test]
fn ui_flag_with_a_page_starts_the_window_on_it() {
    assert_eq!(
        parse(args(&["--ui", "today"])).unwrap(),
        Mode::Ui(Some(Page::Today))
    );
    assert_eq!(
        parse(args(&["--ui", "start-day"])).unwrap(),
        Mode::Ui(Some(Page::StartDay))
    );
    assert_eq!(
        parse(args(&["--ui", "end-workday"])).unwrap(),
        Mode::Ui(Some(Page::EndWorkday))
    );
}

#[test]
fn ui_flag_alone_starts_the_window_as_it_was() {
    assert_eq!(parse(args(&["--ui"])).unwrap(), Mode::Ui(None));
}

#[test]
fn the_arguments_for_a_page_start_that_page() {
    for page in Page::ALL.into_iter().map(Some).chain([None]) {
        assert_eq!(parse(args(&ui_args(page))).unwrap(), Mode::Ui(page));
    }
}

#[test]
fn an_unknown_page_is_an_error_that_says_what_is_wrong() {
    for (list, part) in [
        (&["--ui", "tomorrow"][..], "tomorrow"),
        (&["--ui", "Today"], "Today"),
        (&["--ui", "today", "extra"], "extra"),
    ] {
        let message = parse(args(list)).unwrap_err().to_string();
        assert!(message.contains(part), "{list:?}: {message}");
    }
}

#[test]
fn probe_flag_starts_the_probe_mode() {
    assert_eq!(parse(args(&["--probe"])).unwrap(), Mode::Probe);
}

#[test]
fn probe_flag_with_extra_arguments_is_an_error() {
    let err = parse(args(&["--probe", "extra"])).unwrap_err();
    assert!(err.to_string().contains("extra"), "{err}");
}

#[test]
fn unknown_argument_is_an_error_that_names_it() {
    let err = parse(args(&["--bogus"])).unwrap_err();
    assert!(err.to_string().contains("--bogus"), "{err}");
}
