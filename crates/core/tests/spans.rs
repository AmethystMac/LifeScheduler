use std::time::Duration;

use chrono::{FixedOffset, NaiveDate, TimeZone};
use lifescheduler_core::activity::{AWAY, Activity, ActivityState, Sample, WORK};
use lifescheduler_core::classify::UNCATEGORIZED;
use lifescheduler_core::config::{Config, DEFAULT_CONFIG_TOML};
use lifescheduler_core::spans::{DEVICE_OFF, Span, SpanBuilder};
use lifescheduler_core::time::ClockTime;

const INTERVAL: i64 = 2;
const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;

/// UTC+1.
fn tz() -> FixedOffset {
    FixedOffset::east_opt(3600).expect("a valid offset")
}

fn builder() -> SpanBuilder<FixedOffset> {
    SpanBuilder::new(tz(), 2, ClockTime::parse("04:00").expect("a valid HH:MM"))
}

fn december(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, day).expect("a valid day")
}

/// Local time on a day of December 2026, in UTC Unix seconds.
fn at(day: u32, hour: u32, minute: u32) -> i64 {
    tz().with_ymd_and_hms(2026, 12, day, hour, minute, 0)
        .unwrap()
        .timestamp()
}

/// What the PC shows and how it is judged, repeated for as long as nothing changes.
#[derive(Clone, Copy)]
struct Scene {
    exe: &'static str,
    title: &'static str,
    locked: bool,
    activity: Activity<'static>,
}

fn active(exe: &'static str, title: &'static str, category: &'static str) -> Scene {
    Scene {
        exe,
        title,
        locked: false,
        activity: Activity {
            state: ActivityState::Active,
            category,
            rule: Some("a rule"),
            since: None,
        },
    }
}

fn coding() -> Scene {
    active("Code.exe", "main.rs", "Projects")
}

fn leetcode() -> Scene {
    active("firefox.exe", "Two Sum - LeetCode", "LeetCode")
}

/// The window from `scene`, now judged as `state`/`category` because of no input since `since`.
fn idle(scene: Scene, state: ActivityState, category: &'static str, since: i64) -> Scene {
    Scene {
        activity: Activity {
            state,
            category,
            rule: None,
            since: Some(since),
        },
        ..scene
    }
}

fn away(scene: Scene, since: i64) -> Scene {
    idle(scene, ActivityState::Away, AWAY, since)
}

fn push(builder: &mut SpanBuilder<FixedOffset>, at: i64, scene: Scene) -> Vec<Span> {
    let sample = Sample {
        at,
        exe: Some(scene.exe.to_string()),
        title: Some(scene.title.to_string()),
        idle_for: Duration::ZERO, // already judged: only `since` matters here
        fullscreen: false,
        video_playing: false,
        locked: scene.locked,
    };
    builder.push(&sample, &scene.activity)
}

/// Samples every 2 s from `from` up to and including `to`; returns the spans that closed.
fn feed(builder: &mut SpanBuilder<FixedOffset>, from: i64, to: i64, scene: Scene) -> Vec<Span> {
    let mut closed = Vec::new();
    let mut now = from;
    while now <= to {
        closed.extend(push(builder, now, scene));
        now += INTERVAL;
    }
    closed
}

fn range(span: &Span) -> (i64, i64) {
    (span.start_at, span.end_at)
}

/// Everything that must hold for any list of spans covering `from..to`.
fn assert_covers(spans: &[Span], from: i64, to: i64) {
    assert_eq!(spans.first().map(|s| s.start_at), Some(from));
    assert_eq!(spans.last().map(|s| s.end_at), Some(to));
    for pair in spans.windows(2) {
        assert_eq!(
            pair[0].end_at, pair[1].start_at,
            "hole or overlap: {pair:?}"
        );
    }
    for span in spans {
        assert!(span.start_at < span.end_at, "empty span: {span:?}");
    }
    let total: i64 = spans.iter().map(|s| s.end_at - s.start_at).sum();
    assert_eq!(total, to - from);
}

#[test]
fn identical_samples_merge_into_one_span() {
    let (start, end) = (at(26, 20, 0), at(26, 20, 10));
    let mut b = builder();
    assert_eq!(feed(&mut b, start, end, coding()), []);
    let expected = Span {
        logical_date: december(26),
        start_at: start,
        end_at: end,
        state: ActivityState::Active,
        category: "Projects".to_string(),
        exe: Some("Code.exe".to_string()),
        title: Some("main.rs".to_string()),
        rule: Some("a rule".to_string()),
    };
    assert_eq!(b.open(), Some(&expected));
    assert_eq!(b.finish(), Some(expected));
}

#[test]
fn a_title_change_starts_a_new_span() {
    let (start, change) = (at(26, 20, 0), at(26, 20, 10));
    let mut b = builder();
    feed(&mut b, start, change - INTERVAL, coding());
    let closed = push(&mut b, change, active("Code.exe", "lib.rs", "Projects"));
    assert_eq!(closed.len(), 1);
    assert_eq!(range(&closed[0]), (start, change));
    assert_eq!(closed[0].title.as_deref(), Some("main.rs"));

    feed(
        &mut b,
        change + INTERVAL,
        change + MINUTE,
        active("Code.exe", "lib.rs", "Projects"),
    );
    let last = b.finish().unwrap();
    assert_eq!(range(&last), (change, change + MINUTE));
    assert_eq!(last.title.as_deref(), Some("lib.rs"));
}

#[test]
fn a_change_of_exe_category_state_or_rule_starts_a_new_span() {
    let base = coding();
    let mut other_state = base;
    other_state.activity.state = ActivityState::IdleCounted;
    let mut other_rule = base;
    other_rule.activity.rule = Some("another rule");
    for changed in [
        active("notepad.exe", "main.rs", "Projects"),
        active("Code.exe", "main.rs", "LeetCode"),
        other_state,
        other_rule,
    ] {
        let start = at(26, 20, 0);
        let mut b = builder();
        push(&mut b, start, base);
        let closed = push(&mut b, start + INTERVAL, changed);
        assert_eq!(closed.len(), 1);
        assert_eq!(range(&closed[0]), (start, start + INTERVAL));
    }
}

#[test]
fn a_span_that_has_not_lasted_yet_is_not_reported() {
    let mut b = builder();
    assert_eq!(b.open(), None);
    push(&mut b, at(26, 20, 0), coding());
    assert_eq!(b.open(), None);
    assert_eq!(b.finish(), None);
    assert_eq!(builder().finish(), None);
}

#[test]
fn time_before_0400_belongs_to_the_previous_day() {
    let mut b = builder();
    feed(&mut b, at(27, 2, 0), at(27, 2, 5), coding());
    assert_eq!(b.finish().unwrap().logical_date, december(26));
}

#[test]
fn span_crossing_0400_is_split() {
    let (start, cut, end) = (at(27, 3, 30), at(27, 4, 0), at(27, 4, 30));
    let mut b = builder();
    // Samples on odd seconds, so none falls exactly on the boundary.
    let mut spans = feed(&mut b, start + 1, end + 1, coding());
    spans.extend(b.finish());
    assert_eq!(spans.len(), 2);
    assert_eq!(range(&spans[0]), (start + 1, cut));
    assert_eq!(range(&spans[1]), (cut, end + 1));
    assert_eq!(spans[0].logical_date, december(26));
    assert_eq!(spans[1].logical_date, december(27));
    assert_eq!(spans[0].title, spans[1].title);
}

#[test]
fn a_change_exactly_at_0400_leaves_no_empty_span() {
    let cut = at(27, 4, 0);
    let mut b = builder();
    let mut spans = feed(&mut b, cut - MINUTE, cut - INTERVAL, coding());
    spans.extend(feed(&mut b, cut, cut + MINUTE, leetcode()));
    spans.extend(b.finish());
    assert_eq!(spans.len(), 2);
    assert_covers(&spans, cut - MINUTE, cut + MINUTE);
    assert_eq!(spans[0].logical_date, december(26));
    assert_eq!(spans[1].logical_date, december(27));
}

#[test]
fn a_three_hour_gap_is_one_device_off_span() {
    let (start, off, on) = (at(26, 17, 0), at(26, 18, 0), at(26, 21, 0));
    let mut b = builder();
    let mut spans = feed(&mut b, start, off, coding());
    spans.extend(feed(&mut b, on, on + MINUTE, coding()));
    spans.extend(b.finish());
    assert_covers(&spans, start, on + MINUTE);
    assert_eq!(spans.len(), 3);
    assert_eq!(
        spans[1],
        Span {
            logical_date: december(26),
            start_at: off,
            end_at: on,
            state: ActivityState::DeviceOff,
            category: DEVICE_OFF.to_string(),
            exe: None,
            title: None,
            rule: None,
        }
    );
}

#[test]
fn only_a_gap_longer_than_two_intervals_is_device_off() {
    let start = at(26, 20, 0);
    let mut b = builder();
    push(&mut b, start, coding());
    assert_eq!(push(&mut b, start + 2 * INTERVAL, coding()), []);

    let closed = push(&mut b, start + 4 * INTERVAL + 1, coding());
    assert_eq!(closed.len(), 2);
    assert_eq!(closed[1].state, ActivityState::DeviceOff);
    assert_eq!(
        range(&closed[1]),
        (start + 2 * INTERVAL, start + 4 * INTERVAL + 1)
    );
}

#[test]
fn a_gap_over_several_days_is_split_at_every_0400() {
    let (off, on) = (at(26, 23, 0), at(28, 9, 0));
    let mut b = builder();
    push(&mut b, off, coding());
    let spans = push(&mut b, on, coding());
    assert_covers(&spans, off, on);
    let dates: Vec<_> = spans.iter().map(|s| s.logical_date).collect();
    assert_eq!(dates, [december(26), december(27), december(28)]);
    assert!(spans.iter().all(|s| s.state == ActivityState::DeviceOff));
}

#[test]
fn going_idle_ends_the_active_span_at_the_last_input() {
    let (start, last_input) = (at(26, 20, 0), at(26, 20, 10));
    let noticed = last_input + 5 * MINUTE;
    let mut b = builder();
    assert_eq!(feed(&mut b, start, noticed - INTERVAL, coding()), []);
    let mut spans = feed(
        &mut b,
        noticed,
        noticed + MINUTE,
        away(coding(), last_input),
    );
    spans.extend(b.finish());
    assert_covers(&spans, start, noticed + MINUTE);
    assert_eq!(spans.len(), 2);
    assert_eq!(range(&spans[0]), (start, last_input));
    assert_eq!(spans[1].state, ActivityState::Away);
}

#[test]
fn a_last_input_after_the_previous_sample_is_used_as_is() {
    // Locking the PC: the key press lands between two samples.
    let start = at(26, 20, 0);
    let mut b = builder();
    feed(&mut b, start, start + 10, coding());
    let closed = push(&mut b, start + 12, away(coding(), start + 11));
    assert_eq!(closed.len(), 1);
    assert_eq!(range(&closed[0]), (start, start + 11));
}

#[test]
fn going_idle_across_0400_puts_each_part_on_its_day() {
    let (start, last_input, cut) = (at(27, 3, 0), at(27, 3, 58), at(27, 4, 0));
    let noticed = last_input + 5 * MINUTE;
    let mut b = builder();
    let mut spans = feed(&mut b, start, noticed - INTERVAL, coding());
    spans.extend(feed(
        &mut b,
        noticed,
        noticed + MINUTE,
        away(coding(), last_input),
    ));
    spans.extend(b.finish());
    assert_covers(&spans, start, noticed + MINUTE);
    // The part before 04:00 was already closed as active; only the rest can become Away.
    assert_eq!(range(&spans[0]), (start, cut));
    assert_eq!(spans[0].state, ActivityState::Active);
    assert_eq!(range(&spans[1]), (cut, noticed + MINUTE));
    assert_eq!(spans[1].state, ActivityState::Away);
    assert_eq!(spans[1].logical_date, december(27));
}

#[test]
fn back_dating_never_changes_closed_spans() {
    // The title changed by itself after the last input, so the open span is all idle.
    let (start, last_input, change) = (at(26, 20, 0), at(26, 20, 1), at(26, 20, 3));
    let noticed = last_input + 5 * MINUTE;
    let mut b = builder();
    let mut spans = feed(&mut b, start, change - INTERVAL, coding());
    spans.extend(feed(&mut b, change, noticed - INTERVAL, leetcode()));
    assert_eq!(spans.len(), 1);
    spans.extend(push(&mut b, noticed, away(leetcode(), last_input)));
    spans.extend(b.finish());
    assert_covers(&spans, start, noticed);
    assert_eq!(spans.len(), 2);
    assert_eq!(range(&spans[1]), (change, noticed));
    assert_eq!(spans[1].state, ActivityState::Away);
}

#[test]
fn back_dating_does_not_reach_into_a_sleep() {
    let (start, off, on) = (at(26, 20, 0), at(26, 20, 30), at(26, 21, 30));
    let mut b = builder();
    let mut spans = feed(&mut b, start, off, coding());
    // Windows counts the time asleep as idle time.
    spans.extend(feed(&mut b, on, on + MINUTE, away(coding(), off)));
    spans.extend(b.finish());
    assert_covers(&spans, start, on + MINUTE);
    let states: Vec<_> = spans.iter().map(|s| s.state).collect();
    assert_eq!(
        states,
        [
            ActivityState::Active,
            ActivityState::DeviceOff,
            ActivityState::Away
        ]
    );
    assert_eq!(range(&spans[1]), (off, on));
}

#[test]
fn a_film_that_ends_stays_counted() {
    // Both verdicts carry the same last input, from before the film.
    let (start, last_input) = (at(26, 20, 0), at(26, 20, 1));
    let (noticed, film_ends) = (at(26, 20, 6), at(26, 22, 0));
    let film = idle(
        active("firefox.exe", "A film", "Entertainment"),
        ActivityState::IdleCounted,
        "Entertainment",
        last_input,
    );
    let mut b = builder();
    let mut spans = feed(&mut b, start, noticed - INTERVAL, coding());
    spans.extend(feed(&mut b, noticed, film_ends - INTERVAL, film));
    spans.extend(feed(
        &mut b,
        film_ends,
        film_ends + MINUTE,
        away(coding(), last_input),
    ));
    spans.extend(b.finish());
    assert_covers(&spans, start, film_ends + MINUTE);
    assert_eq!(spans.len(), 3);
    assert_eq!(range(&spans[1]), (last_input, film_ends));
    assert_eq!(spans[1].category, "Entertainment");
    assert_eq!(spans[2].state, ActivityState::Away);
}

#[test]
fn work_mode_time_is_not_turned_into_away_when_it_ends() {
    let (start, off) = (at(26, 20, 0), at(26, 21, 0));
    let work_mode = Scene {
        activity: Activity {
            state: ActivityState::WorkMode,
            category: WORK,
            rule: None,
            since: None,
        },
        ..coding()
    };
    let mut b = builder();
    feed(&mut b, start, off - INTERVAL, work_mode);
    let closed = push(&mut b, off, away(coding(), start));
    assert_eq!(closed.len(), 1);
    assert_eq!(range(&closed[0]), (start, off));
    assert_eq!(closed[0].state, ActivityState::WorkMode);
}

#[test]
fn away_and_work_mode_ignore_the_window() {
    for state in [ActivityState::Away, ActivityState::WorkMode] {
        let start = at(26, 20, 0);
        let mut b = builder();
        push(&mut b, start, idle(coding(), state, AWAY, start));
        let closed = push(
            &mut b,
            start + INTERVAL,
            idle(leetcode(), state, AWAY, start),
        );
        assert_eq!(closed, []);
        let span = b.finish().unwrap();
        assert_eq!((span.exe, span.title), (None, None));
    }
}

#[test]
fn a_locked_screen_during_working_hours_ignores_the_window() {
    let start = at(26, 14, 0);
    let locked = |scene| Scene {
        locked: true,
        ..idle(scene, ActivityState::IdleCounted, WORK, start)
    };
    let mut b = builder();
    push(&mut b, start, locked(coding()));
    assert_eq!(push(&mut b, start + INTERVAL, locked(leetcode())), []);
    let span = b.finish().unwrap();
    assert_eq!(span.category, WORK);
    assert_eq!((span.exe, span.title), (None, None));
}

#[test]
fn a_sample_that_is_not_newer_is_ignored() {
    let start = at(26, 20, 0);
    let mut b = builder();
    feed(&mut b, start, start + MINUTE, coding());
    assert_eq!(push(&mut b, start + MINUTE, leetcode()), []);
    assert_eq!(push(&mut b, start + 10, leetcode()), []);
    let span = b.finish().unwrap();
    assert_eq!(range(&span), (start, start + MINUTE));
    assert_eq!(span.category, "Projects");
}

#[test]
fn a_whole_evening_adds_up_to_wall_time() {
    let (start, end) = (at(26, 19, 0), at(27, 9, 0));
    let mut b = builder();
    let mut spans = Vec::new();
    let mut scene = |from: i64, to: i64, scene: Scene| {
        spans.extend(feed(&mut b, from, to, scene));
    };
    scene(start, at(26, 20, 0) - INTERVAL, coding());
    scene(at(26, 20, 0), at(26, 21, 5) - INTERVAL, leetcode());
    scene(
        at(26, 21, 5),
        at(26, 22, 0) - INTERVAL,
        away(leetcode(), at(26, 21, 0)),
    );
    scene(at(26, 22, 0), at(26, 23, 0), coding());
    // Asleep for an hour, then up past 04:00, then asleep until the morning.
    scene(at(27, 0, 0), at(27, 4, 30), coding());
    scene(at(27, 8, 0), end, leetcode());
    spans.extend(b.finish());

    assert_covers(&spans, start, end);
    let hours = |state: ActivityState| -> i64 {
        spans
            .iter()
            .filter(|s| s.state == state)
            .map(|s| s.end_at - s.start_at)
            .sum()
    };
    assert_eq!(hours(ActivityState::Away), HOUR);
    assert_eq!(hours(ActivityState::DeviceOff), 4 * HOUR + 30 * MINUTE);
    assert_eq!(hours(ActivityState::Active), 8 * HOUR + 30 * MINUTE);
    let cut = at(27, 4, 0);
    for span in &spans {
        let expected = if span.start_at < cut { 26 } else { 27 };
        assert_eq!(span.logical_date, december(expected));
        assert!(span.end_at <= cut || span.start_at >= cut, "{span:?}");
    }
}

#[test]
fn time_since_an_earlier_run_is_device_off() {
    let (stopped, started) = (at(26, 18, 0), at(26, 20, 0));
    let mut b = builder().continuing_from(stopped);
    let mut spans = feed(&mut b, started, started + MINUTE, coding());
    spans.extend(b.finish());
    assert_covers(&spans, stopped, started + MINUTE);
    assert_eq!(spans.len(), 2);
    assert_eq!(spans[0].state, ActivityState::DeviceOff);
    assert_eq!(spans[0].category, DEVICE_OFF);
    assert_eq!(range(&spans[0]), (stopped, started));
    assert_eq!(spans[1].category, "Projects");
}

#[test]
fn a_quick_restart_is_device_off_only_until_the_first_sample() {
    let stopped = at(26, 20, 0);
    let mut b = builder().continuing_from(stopped);
    let mut spans = feed(&mut b, stopped + 3, stopped + 3 + MINUTE, coding());
    spans.extend(b.finish());
    assert_covers(&spans, stopped, stopped + 3 + MINUTE);
    assert_eq!(range(&spans[0]), (stopped, stopped + 3));
    assert_eq!(spans[0].state, ActivityState::DeviceOff);
}

#[test]
fn time_since_an_earlier_run_is_split_at_every_day_boundary() {
    let (stopped, started) = (at(24, 23, 0), at(26, 9, 0));
    let mut b = builder().continuing_from(stopped);
    let spans = push(&mut b, started, coding());
    assert_covers(&spans, stopped, started);
    let dates: Vec<_> = spans.iter().map(|s| s.logical_date).collect();
    assert_eq!(dates, [december(24), december(25), december(26)]);
    assert!(spans.iter().all(|s| s.state == ActivityState::DeviceOff));
}

#[test]
fn idle_time_never_reaches_back_into_an_earlier_run() {
    let (stopped, started) = (at(26, 18, 0), at(26, 20, 0));
    let mut b = builder().continuing_from(stopped);
    // The last input was before the app stopped.
    let spans = push(&mut b, started, away(coding(), stopped - HOUR));
    assert_eq!(
        spans.iter().map(range).collect::<Vec<_>>(),
        [(stopped, started)]
    );
    assert_eq!(spans[0].state, ActivityState::DeviceOff);
}

#[test]
fn nothing_is_open_before_the_first_sample_after_an_earlier_run() {
    let b = builder().continuing_from(at(26, 18, 0));
    assert_eq!(b.open(), None);
    assert_eq!(b.finish(), None);
}

/// The default config with one more rule: Obsidian belongs to Projects.
fn config_with_obsidian() -> Config {
    let rule =
        "\n[[rule]]\nname = \"Obsidian\"\ncategory = \"Projects\"\nexe = [\"Obsidian.exe\"]\n";
    Config::from_toml_str(&format!("{DEFAULT_CONFIG_TOML}{rule}")).expect("a valid config")
}

fn obsidian(category: &'static str, rule: Option<&'static str>) -> Scene {
    let mut scene = active("Obsidian.exe", "Notes", category);
    scene.activity.rule = rule;
    scene
}

fn clock(text: &str) -> ClockTime {
    ClockTime::parse(text).expect("a valid HH:MM")
}

/// One minute in the window of `scene`.
fn span_of(scene: Scene) -> Span {
    let mut spans = builder();
    feed(&mut spans, at(17, 20, 0), at(17, 20, 1), scene);
    spans.finish().expect("a span of one minute")
}

#[test]
fn an_uncategorized_span_takes_the_category_and_rule_that_now_match() {
    let before = span_of(obsidian(UNCATEGORIZED, None));
    let mut span = before.clone();
    assert!(span.reclassify(config_with_obsidian().classifier()));
    let expected = Span {
        category: "Projects".to_string(),
        rule: Some("Obsidian".to_string()),
        ..before
    };
    assert_eq!(span, expected);
}

#[test]
fn an_uncategorized_span_that_still_matches_nothing_is_unchanged() {
    let before = span_of(obsidian(UNCATEGORIZED, None));
    let mut span = before.clone();
    assert!(!span.reclassify(Config::built_in().classifier()));
    assert_eq!(span, before);
}

#[test]
fn a_span_with_a_category_is_never_reclassified() {
    let rules = config_with_obsidian();
    for scene in [
        obsidian("Games", Some("old rule")),
        away(obsidian(UNCATEGORIZED, None), at(17, 20, 0)),
    ] {
        let before = span_of(scene);
        let mut span = before.clone();
        assert!(!span.reclassify(rules.classifier()));
        assert_eq!(span, before);
    }
}

#[test]
fn a_reclassified_open_span_keeps_growing_under_the_new_rule() {
    let t0 = at(17, 20, 0);
    let mut spans = builder();
    feed(&mut spans, t0, t0 + 10, obsidian(UNCATEGORIZED, None));
    spans.reclassify_open(config_with_obsidian().classifier());
    let closed = feed(
        &mut spans,
        t0 + 12,
        t0 + 20,
        obsidian("Projects", Some("Obsidian")),
    );
    assert_eq!(closed, []);
    let span = spans.finish().expect("an open span");
    assert_eq!(range(&span), (t0, t0 + 20));
    assert_eq!(span.category, "Projects");
}

#[test]
fn a_new_interval_changes_which_gaps_are_device_off() {
    let t0 = at(17, 20, 0);
    let mut spans = builder();
    feed(&mut spans, t0, t0 + 10, coding());
    assert_eq!(spans.reconfigure(10, clock("04:00")), None);
    assert_eq!(push(&mut spans, t0 + 30, coding()), []);
    assert_eq!(spans.reconfigure(2, clock("04:00")), None);
    let closed = push(&mut spans, t0 + 50, coding());
    assert_eq!(
        closed
            .iter()
            .map(|s| (range(s), s.state))
            .collect::<Vec<_>>(),
        [
            ((t0, t0 + 30), ActivityState::Active),
            ((t0 + 30, t0 + 50), ActivityState::DeviceOff),
        ]
    );
}

#[test]
fn moving_the_day_boundary_neither_loses_nor_doubles_time() {
    // The day has already begun under one of the two boundaries, but not under the other.
    for (minute_of_change, new, before, after) in [
        (at(18, 3, 30), "03:00", december(17), december(18)),
        (at(18, 4, 30), "05:00", december(18), december(17)),
    ] {
        let from = minute_of_change - 5 * MINUTE;
        let to = minute_of_change + 5 * MINUTE;
        let mut spans = builder();
        let mut all = feed(&mut spans, from, minute_of_change, coding());
        all.extend(spans.reconfigure(2, clock(new)));
        all.extend(feed(&mut spans, minute_of_change + INTERVAL, to, coding()));
        all.extend(spans.finish());
        assert_covers(&all, from, to);
        assert_eq!(
            all.iter().map(|s| s.logical_date).collect::<Vec<_>>(),
            [before, after],
            "boundary moved to {new}"
        );
    }
}
