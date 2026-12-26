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
    /// `--ui <view>`: show one window until it is closed.
    Ui(View),
}

/// A window the exe can show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    /// What happened today so far.
    Today,
}

impl View {
    /// The word for this window on the command line.
    fn name(self) -> &'static str {
        match self {
            View::Today => "today",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        [View::Today].into_iter().find(|view| view.name() == name)
    }

    /// The arguments that make the exe show this window.
    pub fn args(self) -> [&'static str; 2] {
        [UI_FLAG, self.name()]
    }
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
        [flag] if flag == UI_FLAG => bail!("--ui needs the name of a window, e.g. --ui today"),
        [flag, name] if flag == UI_FLAG => match View::from_name(name) {
            Some(view) => Ok(Mode::Ui(view)),
            None => bail!("unknown window after --ui: {name}"),
        },
        [flag, _, extra, ..] if flag == UI_FLAG => {
            bail!("unexpected argument after the window name: {extra}")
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
    fn ui_flag_with_a_view_starts_that_window() {
        assert_eq!(
            parse(args(&["--ui", "today"])).unwrap(),
            Mode::Ui(View::Today)
        );
    }

    #[test]
    fn the_arguments_of_a_view_start_that_view() {
        assert_eq!(
            parse(args(&View::Today.args())).unwrap(),
            Mode::Ui(View::Today)
        );
    }

    #[test]
    fn a_missing_or_unknown_view_is_an_error_that_says_what_is_wrong() {
        for (list, part) in [
            (&["--ui"][..], "--ui needs"),
            (&["--ui", "tomorrow"], "tomorrow"),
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
