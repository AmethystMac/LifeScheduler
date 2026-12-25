//! `--probe`: a throwaway mode for checking the activity probes by hand. Every 2 s it appends
//! one line with everything the probes see to `probe.log` in the app folder. Window titles are
//! personal, so the file stays on this PC. Stop it with `Stop-Process -Name lifescheduler`.

use std::fmt::Display;
use std::fs::OpenOptions;
use std::io::Write;
use std::time::{Duration, SystemTime};

use anyhow::Context;
use tracing::info;

use crate::logging;
use crate::paths::AppPaths;
use crate::platform::windows::foreground::{self, Foreground};
use crate::platform::windows::{clock, idle, media, session};

/// Time between two lines.
const INTERVAL: Duration = Duration::from_secs(2);

/// Everything the probes report at one moment. A probe that fails keeps its error message so
/// the line still shows the other probes.
#[derive(Debug, Clone)]
pub struct Reading {
    /// Local time of day, `HH:MM:SS`.
    pub time: String,
    pub window: Option<Foreground>,
    pub idle: Result<Duration, String>,
    pub fullscreen_rect: Result<bool, String>,
    pub notification: Result<String, String>,
    pub execution_state: Result<u32, String>,
    pub locked: Result<Option<bool>, String>,
}

/// One log line for `reading`. The title comes last because it can contain anything.
pub fn format_line(reading: &Reading) -> String {
    let (exe, class, title) = match &reading.window {
        Some(w) => (
            match &w.exe {
                Ok(name) => name.clone(),
                Err(why) => format!("?({why})"),
            },
            format!("{:?}", w.class),
            format!("{:?}", w.title),
        ),
        None => ("-".to_owned(), "-".to_owned(), "-".to_owned()),
    };
    let idle = field(&reading.idle, |d| format!("{}s", d.as_secs()));
    let fullscreen = field(&reading.fullscreen_rect, |&b| yes_no(b).to_owned());
    let quns = field(&reading.notification, Clone::clone);
    let (display, exec) = match &reading.execution_state {
        Ok(state) => (
            yes_no(media::display_required(*state)).to_owned(),
            format!("0x{state:08X}"),
        ),
        Err(e) => (format!("err({e})"), "-".to_owned()),
    };
    let locked = field(&reading.locked, |l| match l {
        Some(b) => yes_no(*b).to_owned(),
        None => "?".to_owned(),
    });
    format!(
        "{} exe={exe} idle={idle} fs_rect={fullscreen} quns={quns} disp_req={display} \
         exec={exec} locked={locked} class={class} title={title}",
        reading.time
    )
}

fn field<T, E: Display>(value: &Result<T, E>, show: impl Fn(&T) -> String) -> String {
    match value {
        Ok(v) => show(v),
        Err(e) => format!("err({e})"),
    }
}

fn yes_no(b: bool) -> &'static str {
    if b { "yes" } else { "no" }
}

/// How long the probe was not running, when the time since the previous line is more than
/// twice the interval (sleep, hibernate, or the process being paused).
pub fn gap(previous: SystemTime, now: SystemTime, interval: Duration) -> Option<Duration> {
    let elapsed = now.duration_since(previous).ok()?;
    (elapsed > interval * 2).then_some(elapsed)
}

/// The line written for a gap found by [`gap`].
pub fn format_gap(gap: Duration) -> String {
    let secs = gap.as_secs();
    format!(
        "--- gap of {}h {:02}m {:02}s (sleep, hibernate or paused) ---",
        secs / 3600,
        secs / 60 % 60,
        secs % 60
    )
}

/// Asks every probe once.
fn read_all() -> Reading {
    let window = foreground::read();
    let fullscreen_rect = match &window {
        Some(w) => media::window_is_fullscreen(w.hwnd, &w.class).map_err(|e| e.to_string()),
        None => Ok(false),
    };
    Reading {
        time: clock::local_time_of_day(),
        window,
        idle: idle::idle_for().map_err(|e| e.to_string()),
        fullscreen_rect,
        notification: media::notification_state().map_err(|e| e.to_string()),
        execution_state: media::system_execution_state().map_err(|e| e.to_string()),
        locked: session::is_locked().map_err(|e| e.to_string()),
    }
}

/// Appends a line every [`INTERVAL`] until the process is stopped.
pub fn run() -> anyhow::Result<()> {
    let paths = AppPaths::resolve()?;
    paths.create_dirs()?;
    let _log_guard = logging::init(&paths.log_dir)?;
    let path = paths.root.join("probe.log");
    info!(path = %path.display(), "probe mode started");

    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .with_context(|| format!("opening {}", path.display()))?;
    writeln!(
        file,
        "# probe started at {} (pid {})",
        clock::local_time_of_day(),
        std::process::id()
    )?;

    let mut previous: Option<SystemTime> = None;
    loop {
        let now = SystemTime::now();
        if let Some(missed) = previous.and_then(|p| gap(p, now, INTERVAL)) {
            writeln!(file, "{}", format_gap(missed))?;
        }
        writeln!(file, "{}", format_line(&read_all()))?;
        // Flushed every line so the file can be watched live and nothing is lost on a kill.
        file.flush()?;
        previous = Some(now);
        std::thread::sleep(INTERVAL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::windows::foreground::ExeError;
    use ::windows::Win32::Foundation::HWND;

    fn firefox_reading() -> Reading {
        Reading {
            time: "21:04:05".into(),
            window: Some(Foreground {
                hwnd: HWND::default(),
                title: "Lofi \"beats\" – YouTube — Mozilla Firefox".into(),
                class: "MozillaWindowClass".into(),
                exe: Ok("firefox.exe".into()),
            }),
            idle: Ok(Duration::from_millis(3_400)),
            fullscreen_rect: Ok(true),
            notification: Ok("busy".into()),
            execution_state: Ok(0x8000_0003),
            locked: Ok(Some(false)),
        }
    }

    #[test]
    fn line_lists_every_probe_with_the_title_last() {
        assert_eq!(
            format_line(&firefox_reading()),
            "21:04:05 exe=firefox.exe idle=3s fs_rect=yes quns=busy disp_req=yes \
             exec=0x80000003 locked=no class=\"MozillaWindowClass\" \
             title=\"Lofi \\\"beats\\\" – YouTube — Mozilla Firefox\""
        );
    }

    #[test]
    fn blocked_exe_shows_why() {
        let mut reading = firefox_reading();
        if let Some(window) = reading.window.as_mut() {
            window.exe = Err(ExeError {
                step: "OpenProcess",
                code: 0x8007_0005_u32 as i32,
            });
        }
        let line = format_line(&reading);
        assert!(
            line.contains("exe=?(OpenProcess failed (0x80070005))"),
            "{line}"
        );
    }

    #[test]
    fn no_foreground_window_shows_dashes() {
        let mut reading = firefox_reading();
        reading.window = None;
        reading.fullscreen_rect = Ok(false);
        let line = format_line(&reading);
        assert!(line.contains("exe=- "), "{line}");
        assert!(line.contains("fs_rect=no "), "{line}");
        assert!(line.ends_with("class=- title=-"), "{line}");
    }

    #[test]
    fn failed_probes_show_their_error_and_the_rest_still_print() {
        let mut reading = firefox_reading();
        reading.idle = Err("no input info".into());
        reading.execution_state = Err("power call failed".into());
        reading.locked = Ok(None);
        let line = format_line(&reading);
        assert!(line.contains("idle=err(no input info)"), "{line}");
        assert!(
            line.contains("disp_req=err(power call failed) exec=-"),
            "{line}"
        );
        assert!(line.contains("locked=?"), "{line}");
        assert!(line.contains("exe=firefox.exe"), "{line}");
    }

    #[test]
    fn normal_tick_is_not_a_gap() {
        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        assert_eq!(gap(t0, t0 + Duration::from_secs(2), INTERVAL), None);
        assert_eq!(gap(t0, t0 + Duration::from_secs(4), INTERVAL), None);
    }

    #[test]
    fn hibernate_shows_as_a_gap() {
        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let three_hours = Duration::from_secs(3 * 3600);
        assert_eq!(gap(t0, t0 + three_hours, INTERVAL), Some(three_hours));
    }

    #[test]
    fn clock_going_backwards_is_not_a_gap() {
        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        assert_eq!(gap(t0, t0 - Duration::from_secs(60), INTERVAL), None);
    }

    #[test]
    fn gap_line_gives_hours_minutes_seconds() {
        assert_eq!(
            format_gap(Duration::from_secs(3 * 3600 + 5 * 60 + 7)),
            "--- gap of 3h 05m 07s (sleep, hibernate or paused) ---"
        );
    }
}
