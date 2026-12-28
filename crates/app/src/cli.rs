//! Command-line arguments: which mode the exe starts in.

use anyhow::bail;

const UI_FLAG: &str = "--ui";

/// How `lifescheduler.exe` was asked to run.
#[derive(Debug, PartialEq, Eq)]
pub enum Mode {
    /// The always-on tray process (no arguments).
    Daemon,
    /// `--probe`: log what the activity probes see every few seconds, for checking them by hand.
    Probe,
    /// `--ui [page]`: show the window until it is closed, on this page or on the one it had when
    /// it was last open.
    Ui(Option<Page>),
}

/// A page of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    /// The plan of today and what happened so far.
    Today,
    /// Where the user starts the day.
    StartDay,
    /// Where the user ends the workday.
    EndWorkday,
}

impl Page {
    /// Every page, in the order the window offers them.
    pub const ALL: [Page; 3] = [Page::Today, Page::StartDay, Page::EndWorkday];

    /// The word for this page on the command line and in the file with the window's state.
    pub fn name(self) -> &'static str {
        match self {
            Page::Today => "today",
            Page::StartDay => "start-day",
            Page::EndWorkday => "end-workday",
        }
    }

    /// The page called `name`, if there is one.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|page| page.name() == name)
    }
}

/// The arguments that make the exe show the window, on `page` or as it was.
pub fn ui_args(page: Option<Page>) -> Vec<&'static str> {
    [UI_FLAG].into_iter().chain(page.map(Page::name)).collect()
}

/// Parses the arguments after the program name.
pub fn parse<I>(args: I) -> anyhow::Result<Mode>
where
    I: IntoIterator<Item = String>,
{
    let args: Vec<String> = args.into_iter().collect();
    match args.as_slice() {
        [] => Ok(Mode::Daemon),
        [flag] if flag == "--probe" => Ok(Mode::Probe),
        [flag, extra, ..] if flag == "--probe" => {
            bail!("unexpected argument after --probe: {extra}")
        }
        [flag] if flag == UI_FLAG => Ok(Mode::Ui(None)),
        [flag, name] if flag == UI_FLAG => match Page::from_name(name) {
            Some(page) => Ok(Mode::Ui(Some(page))),
            None => bail!("unknown page after --ui: {name}"),
        },
        [flag, _, extra, ..] if flag == UI_FLAG => {
            bail!("unexpected argument after the page: {extra}")
        }
        [other, ..] => bail!("unknown argument: {other}"),
    }
}

#[cfg(test)]
mod tests {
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
}
