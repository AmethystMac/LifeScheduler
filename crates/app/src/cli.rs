//! Command-line arguments: which mode the exe starts in.

use anyhow::bail;

/// How `lifescheduler.exe` was asked to run.
#[derive(Debug, PartialEq, Eq)]
pub enum Mode {
    /// The always-on tray process (no arguments).
    Daemon,
}

/// Parses the arguments after the program name.
pub fn parse<I>(args: I) -> anyhow::Result<Mode>
where
    I: IntoIterator<Item = String>,
{
    let args: Vec<String> = args.into_iter().collect();
    match args.as_slice() {
        [] => Ok(Mode::Daemon),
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
    fn unknown_argument_is_an_error_that_names_it() {
        let err = parse(args(&["--bogus"])).unwrap_err();
        assert!(err.to_string().contains("--bogus"), "{err}");
    }
}
