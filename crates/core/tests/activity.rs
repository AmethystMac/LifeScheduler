use std::time::Duration;

use lifescheduler_core::activity::{
    AWAY, Activity, ActivityState, Context, Sample, WORK, evaluate,
};
use lifescheduler_core::classify::UNCATEGORIZED;
use lifescheduler_core::config::{Config, DEFAULT_CONFIG_TOML};
use lifescheduler_core::day::DayType;
use lifescheduler_core::time::ClockTime;

/// Any fixed moment; only differences from it matter.
const AT: i64 = 1_800_000_000;

fn config() -> Config {
    Config::from_toml_str(DEFAULT_CONFIG_TOML).expect("the default config is valid")
}

fn time(text: &str) -> ClockTime {
    ClockTime::parse(text).expect("a valid HH:MM in the test")
}

/// Someone at the keyboard in `exe` with `title`: no idle time, nothing special.
fn sample(exe: Option<&str>, title: Option<&str>) -> Sample {
    Sample {
        at: AT,
        exe: exe.map(str::to_string),
        title: title.map(str::to_string),
        idle_for: Duration::ZERO,
        fullscreen: false,
        video_playing: false,
        locked: false,
    }
}

fn idle(mut sample: Sample, minutes: u64) -> Sample {
    sample.idle_for = Duration::from_secs(minutes * 60);
    sample
}

/// The evening of a workday at 21:30, Work Mode off.
fn evening() -> Context {
    Context {
        work_mode: false,
        day_type: Some(DayType::Workday),
        local_time: time("21:30"),
        work_ended: true,
    }
}

/// A workday at `at`, not ended yet.
fn workday(at: &str) -> Context {
    Context {
        work_mode: false,
        day_type: Some(DayType::Workday),
        local_time: time(at),
        work_ended: false,
    }
}

fn vscode() -> Sample {
    sample(
        Some("Code.exe"),
        Some("main.rs - LifeScheduler - Visual Studio Code"),
    )
}

fn assert_state(got: &Activity<'_>, state: ActivityState, category: &str) {
    assert_eq!(got.state, state, "{got:?}");
    assert_eq!(got.category, category, "{got:?}");
}

// --- Active -------------------------------------------------------------------------------

#[test]
fn active_sample_uses_the_classifier() {
    let config = config();
    let got = evaluate(&vscode(), &evening(), &config);
    assert_state(&got, ActivityState::Active, "Projects");
    assert_eq!(got.rule, Some("Projects apps"));
    assert_eq!(got.since, None);
}

#[test]
fn active_unmatched_window_is_uncategorized() {
    let config = config();
    let got = evaluate(
        &sample(Some("firefox.exe"), Some("Weather — Mozilla Firefox")),
        &evening(),
        &config,
    );
    assert_state(&got, ActivityState::Active, UNCATEGORIZED);
    assert_eq!(got.rule, None);
}

#[test]
fn idle_just_under_the_threshold_is_still_active() {
    let config = config();
    let mut s = vscode();
    s.idle_for = Duration::from_secs(5 * 60 - 1);
    let got = evaluate(&s, &evening(), &config);
    assert_state(&got, ActivityState::Active, "Projects");
}

// --- Plain idle -----------------------------------------------------------------------------

#[test]
fn idle_at_the_threshold_is_away_back_dated_to_the_last_input() {
    let config = config();
    let got = evaluate(&idle(vscode(), 5), &evening(), &config);
    assert_state(&got, ActivityState::Away, AWAY);
    assert_eq!(got.rule, None);
    assert_eq!(got.since, Some(AT - 5 * 60));
}

#[test]
fn idle_threshold_comes_from_the_config() {
    let text = DEFAULT_CONFIG_TOML.replacen(
        "idle_threshold_minutes  = 5",
        "idle_threshold_minutes  = 10",
        1,
    );
    assert_ne!(text, DEFAULT_CONFIG_TOML, "the threshold line was found");
    let config = Config::from_toml_str(&text).unwrap();
    let got = evaluate(&idle(vscode(), 9), &evening(), &config);
    assert_state(&got, ActivityState::Active, "Projects");
    let got = evaluate(&idle(vscode(), 10), &evening(), &config);
    assert_state(&got, ActivityState::Away, AWAY);
}

#[test]
fn idle_with_audio_only_is_away() {
    let config = config();
    // Spotify playing music doesn't ask Windows to keep the display on.
    let got = evaluate(
        &idle(sample(Some("Spotify.exe"), Some("Spotify Premium")), 10),
        &evening(),
        &config,
    );
    assert_state(&got, ActivityState::Away, AWAY);
}

#[test]
fn idle_before_the_day_has_started_is_away() {
    let config = config();
    let context = Context {
        day_type: None,
        local_time: time("15:00"),
        ..evening()
    };
    let got = evaluate(&idle(vscode(), 10), &context, &config);
    assert_state(&got, ActivityState::Away, AWAY);
}

#[test]
fn idle_on_an_evening_day_in_the_afternoon_is_away() {
    let config = config();
    let context = Context {
        local_time: time("14:00"),
        ..evening()
    };
    let got = evaluate(&idle(vscode(), 10), &context, &config);
    assert_state(&got, ActivityState::Away, AWAY);
}

// --- Idle but counted: full-screen and video ------------------------------------------------

#[test]
fn idle_with_a_full_screen_game_keeps_the_game() {
    let config = config();
    // Controller play doesn't count as input, and the game's exe may be unreadable.
    let mut s = idle(sample(None, Some("Genshin Impact")), 20);
    s.fullscreen = true;
    let got = evaluate(&s, &evening(), &config);
    assert_state(&got, ActivityState::IdleCounted, "Games");
    assert_eq!(got.rule, Some("Genshin by title"));
    assert_eq!(got.since, Some(AT - 20 * 60));
}

#[test]
fn idle_full_screen_with_no_matching_rule_is_uncategorized() {
    let config = config();
    let mut s = idle(sample(Some("mystery.exe"), Some("Mystery")), 10);
    s.fullscreen = true;
    let got = evaluate(&s, &evening(), &config);
    assert_state(&got, ActivityState::IdleCounted, UNCATEGORIZED);
}

#[test]
fn idle_with_a_browser_video_is_entertainment() {
    let config = config();
    let mut s = idle(
        sample(
            Some("firefox.exe"),
            Some("Cats - YouTube — Mozilla Firefox"),
        ),
        10,
    );
    s.video_playing = true;
    let got = evaluate(&s, &evening(), &config);
    assert_state(&got, ActivityState::IdleCounted, "Entertainment");
    assert_eq!(got.rule, Some("Entertainment browser"));
    assert_eq!(got.since, Some(AT - 10 * 60));
}

#[test]
fn idle_with_a_video_on_an_unmatched_page_is_entertainment() {
    let config = config();
    let mut s = idle(
        sample(
            Some("firefox.exe"),
            Some("Some video site — Mozilla Firefox"),
        ),
        10,
    );
    s.video_playing = true;
    let got = evaluate(&s, &evening(), &config);
    assert_state(&got, ActivityState::IdleCounted, "Entertainment");
    assert_eq!(got.rule, None);
}

#[test]
fn idle_with_a_video_on_a_matched_page_keeps_that_category() {
    let config = config();
    let mut s = idle(
        sample(Some("firefox.exe"), Some("Two Sum explained - LeetCode")),
        10,
    );
    s.video_playing = true;
    let got = evaluate(&s, &evening(), &config);
    assert_state(&got, ActivityState::IdleCounted, "LeetCode");
}

#[test]
fn full_screen_video_with_no_matching_rule_is_entertainment() {
    let config = config();
    let mut s = idle(sample(Some("vlc.exe"), Some("holiday.mp4")), 10);
    s.fullscreen = true;
    s.video_playing = true;
    let got = evaluate(&s, &evening(), &config);
    assert_state(&got, ActivityState::IdleCounted, "Entertainment");
}

#[test]
fn video_fallback_is_uncategorized_when_the_config_has_no_entertainment() {
    let text = DEFAULT_CONFIG_TOML.replace("\"Entertainment\"", "\"Fun\"");
    let config = Config::from_toml_str(&text).unwrap();
    let mut s = idle(sample(Some("vlc.exe"), Some("holiday.mp4")), 10);
    s.video_playing = true;
    let got = evaluate(&s, &evening(), &config);
    assert_state(&got, ActivityState::IdleCounted, UNCATEGORIZED);
}

// --- Idle on workdays -----------------------------------------------------------------------

#[test]
fn workday_idle_before_work_start_is_away() {
    let config = config();
    let got = evaluate(&idle(vscode(), 10), &workday("10:59"), &config);
    assert_state(&got, ActivityState::Away, AWAY);
}

#[test]
fn workday_idle_from_work_start_is_work() {
    let config = config();
    let got = evaluate(&idle(vscode(), 10), &workday("11:00"), &config);
    assert_state(&got, ActivityState::IdleCounted, WORK);
    assert_eq!(got.rule, None);
    assert_eq!(got.since, Some(AT - 10 * 60));
}

#[test]
fn idle_after_the_workday_ended_is_away() {
    let config = config();
    let context = Context {
        work_ended: true,
        ..workday("18:30")
    };
    let got = evaluate(&idle(vscode(), 10), &context, &config);
    assert_state(&got, ActivityState::Away, AWAY);
}

#[test]
fn workday_idle_after_midnight_is_work_until_the_workday_is_ended() {
    let config = config();
    // 02:00 belongs to the same logical day as the 11:00 start.
    let got = evaluate(&idle(vscode(), 10), &workday("02:00"), &config);
    assert_state(&got, ActivityState::IdleCounted, WORK);
}

#[test]
fn workday_active_during_work_hours_uses_the_classifier() {
    let config = config();
    let got = evaluate(&vscode(), &workday("15:00"), &config);
    assert_state(&got, ActivityState::Active, "Projects");
}

#[test]
fn workday_idle_with_a_full_screen_game_keeps_the_game() {
    let config = config();
    let mut s = idle(sample(None, Some("Genshin Impact")), 10);
    s.fullscreen = true;
    let got = evaluate(&s, &workday("15:00"), &config);
    assert_state(&got, ActivityState::IdleCounted, "Games");
}

// --- Locked ---------------------------------------------------------------------------------

#[test]
fn locked_is_away() {
    let config = config();
    let mut s = vscode();
    s.locked = true;
    let got = evaluate(&s, &evening(), &config);
    assert_state(&got, ActivityState::Away, AWAY);
    assert_eq!(got.rule, None);
}

#[test]
fn locked_beats_full_screen_and_video() {
    let config = config();
    // The lock screen itself looks full-screen.
    let mut s = sample(Some("LockApp.exe"), None);
    s.locked = true;
    s.fullscreen = true;
    s.video_playing = true;
    let got = evaluate(&s, &evening(), &config);
    assert_state(&got, ActivityState::Away, AWAY);
}

#[test]
fn locked_during_work_hours_is_work() {
    let config = config();
    let mut s = vscode();
    s.locked = true;
    let got = evaluate(&s, &workday("15:00"), &config);
    assert_state(&got, ActivityState::IdleCounted, WORK);
}

#[test]
fn locked_after_the_workday_ended_is_away() {
    let config = config();
    let mut s = vscode();
    s.locked = true;
    let context = Context {
        work_ended: true,
        ..workday("19:00")
    };
    let got = evaluate(&s, &context, &config);
    assert_state(&got, ActivityState::Away, AWAY);
}

#[test]
fn locked_is_back_dated_to_the_last_input() {
    let config = config();
    let mut s = idle(vscode(), 3);
    s.locked = true;
    let got = evaluate(&s, &evening(), &config);
    assert_eq!(got.since, Some(AT - 3 * 60));
}

// --- Work Mode ------------------------------------------------------------------------------

#[test]
fn work_mode_makes_active_time_work() {
    let config = config();
    let context = Context {
        work_mode: true,
        ..evening()
    };
    let got = evaluate(
        &sample(Some("Spotify.exe"), Some("Spotify Premium")),
        &context,
        &config,
    );
    assert_state(&got, ActivityState::WorkMode, WORK);
    assert_eq!(got.rule, None);
    assert_eq!(got.since, None);
}

#[test]
fn work_mode_makes_idle_time_work() {
    let config = config();
    let context = Context {
        work_mode: true,
        ..evening()
    };
    let got = evaluate(&idle(vscode(), 30), &context, &config);
    assert_state(&got, ActivityState::WorkMode, WORK);
}

#[test]
fn work_mode_beats_a_locked_screen() {
    let config = config();
    // The PC auto-locks during a meeting on the work laptop; that time is still Work.
    let context = Context {
        work_mode: true,
        ..evening()
    };
    let mut s = idle(vscode(), 15);
    s.locked = true;
    let got = evaluate(&s, &context, &config);
    assert_state(&got, ActivityState::WorkMode, WORK);
}

#[test]
fn work_mode_beats_a_full_screen_game() {
    let config = config();
    let context = Context {
        work_mode: true,
        ..evening()
    };
    let mut s = idle(sample(None, Some("Genshin Impact")), 10);
    s.fullscreen = true;
    let got = evaluate(&s, &context, &config);
    assert_state(&got, ActivityState::WorkMode, WORK);
}
