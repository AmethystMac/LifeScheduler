//! Command-line arguments: which mode the exe starts in.

use anyhow::bail;

/// How `lifescheduler.exe` was asked to run.
#[derive(Debug, PartialEq, Eq)]
pub enum Mode {
    /// The always-on tray process (no arguments).
    Daemon,
    /// `--probe`: log what the activity probes see every few seconds, for checking them by hand.
    Probe,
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
