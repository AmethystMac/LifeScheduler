//! Days that don't go as planned: late starts, meetings and work that ends early or late.

use std::collections::HashMap;

use chrono::NaiveDate;
use lifescheduler_core::config::{Config, DEFAULT_CONFIG_TOML};
use lifescheduler_core::day::DayType;
use lifescheduler_core::planner::replan::{Today, plan_day, replan};
use lifescheduler_core::planner::{AnytimeBlock, Block, BlockKind, Plan, PlanReason};
use lifescheduler_core::targets::daily_targets;
use lifescheduler_core::time::ClockTime;

/// December 2026: the 21st is a Monday.
const MONDAY: u32 = 21;
const WEDNESDAY: u32 = 23;
const SATURDAY: u32 = 26;

/// What five workdays leave done when the targets are followed exactly, in minutes.
const ON_TRACK_FOR_SATURDAY: [(&str, f64); 6] = [
    ("Projects", 300.0),
    ("LeetCode", 100.0),
    ("Job prep", 50.0),
    ("English", 37.5),
    ("Japanese", 25.0),
    ("Hindi", 25.0),
];

const EVERY_REASON: [PlanReason; 4] = [
    PlanReason::WorkModeOff,
    PlanReason::WorkEnd,
    PlanReason::ConfigReload,
    PlanReason::Manual,
];

/// A day at the moment it is planned. On a Monday, Projects needs 60 minutes, LeetCode 20,
/// Job prep 10, English 7.5 and Japanese and Hindi 5 each.
#[derive(Clone)]
struct Case<'a> {
    config: Config,
    day: u32,
    day_type: DayType,
    working: bool,
    /// Minutes per category from the start of the week up to yesterday.
    before: &'a [(&'a str, f64)],
    /// Minutes per category today.
    done: &'a [(&'a str, f64)],
    /// Minutes of Games since the time for them began.
    games: f64,
    order: &'a [&'a str],
}

impl<'a> Case<'a> {
    fn new(day: u32, day_type: DayType) -> Self {
        Self {
            config: Config::built_in(),
            day,
            day_type,
            working: false,
            before: &[],
            done: &[],
            games: 0.0,
            order: &[],
        }
    }

    /// The evening of a Monday whose work is over.
    fn monday() -> Self {
        Self::new(MONDAY, DayType::Workday)
    }

    fn with_done(self, done: &'a [(&'a str, f64)]) -> Self {
        Self { done, ..self }
    }

    fn with_games(self, games: f64) -> Self {
        Self { games, ..self }
    }

    fn with<T>(&self, use_day: impl FnOnce(&Today) -> T) -> T {
        let date = NaiveDate::from_ymd_opt(2026, 12, self.day).expect("a valid date");
        let targets = daily_targets(&self.config, date, self.day_type, &seconds(self.before));
        let order: Vec<String> = self.order.iter().map(|name| name.to_string()).collect();
        use_day(&Today {
            config: &self.config,
            day_type: self.day_type,
            work_ended: !self.working,
            targets: &targets,
            done_today: &seconds(self.done),
            allowance_used: &seconds(&[("Games", self.games)]),
            order: &order,
        })
    }

    fn plan(&self, start: &str) -> Plan {
        self.with(|today| plan_day(today, time(start)))
    }

    fn try_replan(&self, now: &str, previous: &Plan, reason: PlanReason) -> Option<Plan> {
        self.with(|today| replan(today, time(now), previous, reason))
    }

    fn replan(&self, now: &str, previous: &Plan, reason: PlanReason) -> Plan {
        self.try_replan(now, previous, reason)
            .expect("it is not too late to plan")
    }
}

fn time(text: &str) -> ClockTime {
    ClockTime::parse(text).expect("a valid HH:MM")
}

fn seconds(minutes: &[(&str, f64)]) -> HashMap<String, i64> {
    minutes
        .iter()
        .map(|&(name, minutes)| (name.to_string(), (minutes * 60.0) as i64))
        .collect()
}

fn blocks(plan: &Plan) -> Vec<String> {
    plan.blocks.iter().map(Block::to_string).collect()
}

/// The default config with one piece of text replaced.
fn default_with(from: &str, to: &str) -> Config {
    assert_eq!(DEFAULT_CONFIG_TOML.matches(from).count(), 1, "{from:?}");
    Config::from_toml_str(&DEFAULT_CONFIG_TOML.replace(from, to)).expect("a valid config")
}

const FINAL_NUDGE: &str = "bedtime_final_nudge     = \"00:00\"";

// --- The first plan ---

#[test]
fn an_evening_started_on_time_ends_at_bedtime() {
    assert_eq!(
        blocks(&Case::monday().plan("18:30")),
        [
            "18:30-19:00 English",
            "19:00-20:00 LeetCode",
            "20:00-21:00 dinner",
            "21:00-22:00 Games",
            "22:00-23:30 Projects",
        ]
    );
}

#[test]
fn a_late_start_alone_never_goes_past_bedtime() {
    assert_eq!(
        blocks(&Case::monday().plan("19:15")),
        [
            "19:15-20:00 LeetCode",
            "20:00-21:00 dinner",
            "21:00-22:00 Games",
            "22:00-23:30 Projects",
        ]
    );
    assert_eq!(
        blocks(&Case::monday().plan("22:15")),
        ["22:15-23:15 Games", "23:15-23:30 Projects"]
    );
}

#[test]
fn a_start_with_time_for_games_only_has_games_only() {
    assert_eq!(blocks(&Case::monday().plan("22:45")), ["22:45-23:30 Games"]);
}

#[test]
fn a_day_started_after_bedtime_has_no_plan() {
    for start in ["23:30", "23:45", "01:00"] {
        assert_eq!(Case::monday().plan(start), Plan::default(), "{start}");
    }
}

// --- Work Mode ---

#[test]
fn after_a_late_start_and_a_meeting_the_most_important_task_comes_first() {
    let first = Case::monday().plan("19:15");
    // The meeting was from 19:15 to 20:30, so nothing is done yet.
    let second = Case::monday().replan("20:30", &first, PlanReason::WorkModeOff);
    assert_eq!(
        blocks(&second),
        [
            "19:15-20:00 LeetCode",
            "20:00-21:00 dinner",
            "21:00-22:00 Games",
            "22:00-23:30 Projects",
            // It still needs 20 minutes. English doesn't fit any more.
            "23:30-00:00 LeetCode",
        ]
    );
}

#[test]
fn a_meeting_over_games_moves_them() {
    let first = Case::monday().plan("18:30");
    let done = [("English", 30.0), ("LeetCode", 60.0)];
    let case = Case::monday().with_done(&done);
    assert_eq!(
        blocks(&case.replan("22:00", &first, PlanReason::WorkModeOff))[2..],
        [
            "20:00-21:00 dinner",
            // Planned but not played, then the real ones.
            "21:00-22:00 Games",
            "22:00-23:00 Games",
            // Projects needs an hour.
            "23:00-00:00 Projects",
        ]
    );
}

#[test]
fn when_only_games_fit_there_are_only_games() {
    let first = Case::monday().plan("18:30");
    let last = |now| {
        let plan = Case::monday().replan(now, &first, PlanReason::WorkModeOff);
        blocks(&plan)[4..].to_vec()
    };
    assert_eq!(last("23:00")[1..], ["23:00-00:00 Games"]);
    assert_eq!(
        last("23:10")[1..],
        ["23:10-23:15 free", "23:15-00:00 Games"]
    );
    assert_eq!(
        last("22:45")[1..],
        ["22:45-23:45 Games", "23:45-00:00 Projects"]
    );
}

#[test]
fn the_minutes_after_work_mode_are_free_until_the_next_quarter() {
    let first = Case::monday().plan("18:30");
    let case = Case::monday().with_done(&[("English", 30.0)]);
    assert_eq!(
        blocks(&case.replan("19:10", &first, PlanReason::WorkModeOff))[..4],
        [
            "18:30-19:00 English",
            "19:00-19:10 LeetCode",
            "19:10-19:15 free",
            "19:15-20:00 LeetCode",
        ]
    );
}

// --- The end of work ---

#[test]
fn a_task_done_during_work_makes_room_for_others_in_the_evening() {
    let morning = Case {
        working: true,
        ..Case::monday()
    }
    .plan("09:45");
    let evening = Case::monday().with_done(&[("LeetCode", 45.0)]);
    assert_eq!(
        blocks(&evening.replan("18:10", &morning, PlanReason::WorkEnd)),
        [
            "09:45-11:00 free",
            "11:00-12:30 work",
            "12:30-13:30 lunch",
            "13:30-18:00 work",
            "18:00-18:10 Projects",
            "18:10-18:15 free",
            "18:15-18:30 Projects",
            "18:30-19:00 English",
            "19:00-20:00 Projects",
            "20:00-21:00 dinner",
            "21:00-22:00 Games",
            "22:00-23:30 Job prep",
        ]
    );
}

#[test]
fn work_that_ends_early_is_cut_off_there() {
    let morning = Case {
        working: true,
        ..Case::monday()
    }
    .plan("11:00");
    assert_eq!(
        blocks(&Case::monday().replan("16:00", &morning, PlanReason::WorkEnd))[2..5],
        [
            "13:30-16:00 work",
            "16:00-17:00 Projects",
            "17:00-17:30 LeetCode"
        ]
    );
}

#[test]
fn work_mode_during_work_changes_nothing() {
    let working = Case {
        working: true,
        ..Case::monday()
    };
    let first = working.plan("09:45");
    assert_eq!(
        working.replan("15:07", &first, PlanReason::WorkModeOff),
        first
    );
}

// --- Games ---

#[test]
fn games_played_since_their_time_began_are_taken_off() {
    let first = Case::monday().plan("18:30");
    let done = [("English", 30.0), ("LeetCode", 60.0)];
    let games_after = |now, played, reason| -> Vec<String> {
        let case = Case::monday().with_done(&done).with_games(played);
        let plan = case.replan(now, &first, reason);
        blocks(&plan)
            .into_iter()
            .filter(|block| block.ends_with("Games"))
            .collect()
    };
    // Tracking is never exact to the second, and that must not cost or give a quarter hour.
    for played in [20.0, 19.5, 18.0] {
        assert_eq!(
            games_after("21:20", played, PlanReason::Manual),
            ["21:00-22:00 Games"],
            "{played} minutes"
        );
    }
    assert_eq!(
        games_after("21:30", 0.0, PlanReason::WorkModeOff),
        ["21:00-21:30 Games", "21:30-22:30 Games"]
    );
    assert_eq!(
        games_after("22:00", 30.0, PlanReason::WorkModeOff),
        ["21:00-22:00 Games", "22:00-22:30 Games"]
    );
    assert_eq!(
        games_after("22:00", 57.0, PlanReason::WorkModeOff),
        ["21:00-22:00 Games"]
    );
    assert_eq!(
        games_after("22:00", 200.0, PlanReason::WorkModeOff),
        ["21:00-22:00 Games"]
    );
}

#[test]
fn games_played_before_their_time_do_not_count() {
    let first = Case::monday().plan("18:30");
    let case = Case::monday().with_done(&[("Games", 40.0)]);
    let plan = case.replan("18:30", &first, PlanReason::Manual);
    assert!(blocks(&plan).contains(&"21:00-22:00 Games".to_string()));
}

// --- After bedtime ---

#[test]
fn the_time_after_bedtime_is_only_as_long_as_what_is_missing_needs() {
    let first = Case::monday().plan("19:15");
    let after_dinner = |done: &[(&str, f64)]| {
        let plan = Case::monday()
            .with_done(done)
            .replan("20:30", &first, PlanReason::WorkModeOff);
        blocks(&plan)[4..].to_vec()
    };
    assert_eq!(
        after_dinner(&[("LeetCode", 15.0)]),
        ["23:30-23:45 LeetCode", "23:45-00:00 English"]
    );
    assert_eq!(after_dinner(&[("LeetCode", 20.0)]), ["23:30-23:45 English"]);
    assert!(after_dinner(&[("LeetCode", 20.0), ("English", 7.5)]).is_empty());
}

#[test]
fn the_order_of_the_day_also_counts_after_bedtime() {
    let first = Case::monday().plan("19:15");
    let case = Case {
        order: &["English"],
        ..Case::monday()
    };
    assert_eq!(
        blocks(&case.replan("20:30", &first, PlanReason::WorkModeOff))[4..],
        ["23:30-23:45 English", "23:45-00:00 LeetCode"]
    );
}

#[test]
fn an_evening_that_is_on_track_still_ends_at_bedtime() {
    let first = Case::monday().plan("18:30");
    // Job prep, Japanese and Hindi still need time, but were never part of this evening.
    let done = [("English", 30.0), ("LeetCode", 60.0)];
    let case = Case::monday().with_done(&done).with_games(60.0);
    assert_eq!(case.replan("22:00", &first, PlanReason::Manual), first);
}

#[test]
fn the_final_nudge_is_the_latest_end() {
    let first = Case::monday().plan("19:15");
    for (nudge, expected) in [
        ("23:45", Some("23:30-23:45 LeetCode")),
        ("23:30", None),
        ("22:00", None),
    ] {
        let case = Case {
            config: default_with(FINAL_NUDGE, &format!("bedtime_final_nudge = \"{nudge}\"")),
            ..Case::monday()
        };
        let plan = blocks(&case.replan("20:30", &first, PlanReason::WorkModeOff));
        assert_eq!(plan.get(4).map(String::as_str), expected, "{nudge}");
    }
}

#[test]
fn what_is_planned_after_bedtime_survives_a_change_just_before_it() {
    let first = Case::monday().plan("19:15");
    let second = Case::monday().replan("20:30", &first, PlanReason::WorkModeOff);
    let case = Case::monday()
        .with_done(&[("Projects", 80.0)])
        .with_games(60.0);
    assert_eq!(case.replan("23:20", &second, PlanReason::Manual), second);
}

#[test]
fn from_bedtime_on_nothing_changes() {
    let first = Case::monday().plan("19:15");
    for now in ["23:30", "23:45", "00:30", "03:59"] {
        for reason in EVERY_REASON {
            assert_eq!(Case::monday().try_replan(now, &first, reason), None);
        }
    }
}

// --- The block that is going on ---

#[test]
fn asking_for_a_new_plan_does_not_chop_up_the_running_block() {
    let first = Case::monday().plan("18:30");
    let done = [("English", 30.0), ("LeetCode", 10.0)];
    let case = Case::monday().with_done(&done);
    for reason in [PlanReason::Manual, PlanReason::ConfigReload] {
        assert_eq!(case.replan("19:10", &first, reason), first);
    }
}

#[test]
fn a_running_block_whose_task_is_done_ends_at_the_next_quarter() {
    let first = Case::monday().plan("18:30");
    let done = [("English", 30.0), ("LeetCode", 25.0)];
    let case = Case::monday().with_done(&done);
    assert_eq!(
        blocks(&case.replan("19:20", &first, PlanReason::Manual))[..3],
        [
            "18:30-19:00 English",
            "19:00-19:30 LeetCode",
            "19:30-20:00 Projects",
        ]
    );
}

#[test]
fn a_running_block_does_not_grow_past_the_maximum() {
    let saturday = Case {
        before: &ON_TRACK_FOR_SATURDAY,
        ..Case::new(SATURDAY, DayType::Weekend)
    };
    let first = saturday.plan("09:00");
    let case = saturday.with_done(&[("Projects", 40.0)]);
    assert_eq!(
        blocks(&case.replan("09:40", &first, PlanReason::Manual))[..4],
        [
            "09:00-09:45 Projects",
            "09:45-11:15 Projects",
            "11:15-12:30 Projects",
            "12:30-13:30 lunch",
        ]
    );
}

#[test]
fn time_the_old_plan_did_not_cover_was_free() {
    // Like after a config whose bedtime was at 22:00.
    let mut early = Case::monday().plan("21:00");
    early.blocks.truncate(1);
    assert_eq!(blocks(&early), ["21:00-22:00 Games"]);
    let case = Case::monday().with_games(60.0);
    assert_eq!(
        blocks(&case.replan("22:30", &early, PlanReason::ConfigReload))[..3],
        [
            "21:00-22:00 Games",
            "22:00-22:30 free",
            "22:30-23:30 Projects",
        ]
    );
}

// --- Days off ---

#[test]
fn a_day_off_keeps_its_one_task() {
    let an_hour_of = |category: &str| {
        vec![AnytimeBlock {
            category: category.to_string(),
            minutes: 60,
        }]
    };
    let day_off = Case::new(WEDNESDAY, DayType::DayOff);
    let first = day_off.plan("09:00");
    assert_eq!(first.anytime, an_hour_of("Projects"));

    // Enough for today, so a new choice would be another task.
    let case = day_off.clone().with_done(&[("Projects", 600.0)]);
    assert_eq!(case.replan("15:05", &first, PlanReason::Manual), first);

    let without_projects = Case {
        config: default_with(
            "weekly_target_hours = 12",
            "weekly_target_hours = 12\nenabled = false",
        ),
        ..day_off
    };
    let second = without_projects.replan("15:05", &first, PlanReason::ConfigReload);
    assert_eq!(second.anytime, an_hour_of("LeetCode"));
}

// --- Any day ---

#[test]
fn a_new_plan_always_covers_the_day_and_never_cuts_games() {
    let boundary = Config::built_in().settings.day_boundary;
    let minute_of = |time: ClockTime| u32::from(time.minutes_into_day(boundary));
    let bedtime = minute_of(time("23:30"));
    let latest = minute_of(time("00:00"));
    let games_begin = minute_of(time("21:00"));
    let clock = |minute: u32| {
        let minute = u16::try_from(minute).expect("a minute of the day");
        ClockTime::from_minutes_into_day(minute, boundary).to_string()
    };
    for start in (minute_of(time("10:00"))..bedtime).step_by(97) {
        let first = Case::monday().plan(&clock(start));
        // Every 7th minute is enough to meet each minute of a quarter hour.
        for now in (start..bedtime).step_by(7) {
            for reason in EVERY_REASON {
                let plan = Case::monday().replan(&clock(now), &first, reason);
                let context = format!(
                    "{start} {now} {reason:?} {}: {:?}",
                    clock(now),
                    blocks(&plan)
                );
                let times: Vec<(u32, u32)> = plan
                    .blocks
                    .iter()
                    .map(|b| (minute_of(b.from), minute_of(b.until)))
                    .collect();
                assert_eq!(times.first().map(|t| t.0), Some(start), "{context}");
                let end = times.last().map(|t| t.1).unwrap_or(0);
                assert!((bedtime..=latest).contains(&end), "{context}");
                assert!(times.iter().all(|t| t.0 < t.1), "{context}");
                assert!(times.windows(2).all(|t| t[0].1 == t[1].0), "{context}");

                let mut games = 0;
                for (block, (from, until)) in plan.blocks.iter().zip(times) {
                    match block.kind {
                        BlockKind::Task(_) => {
                            assert!(until - from <= 90, "{context}");
                            assert!(from < now || from % 15 == 0, "{context}");
                            assert!(until <= now || until % 15 == 0, "{context}");
                        }
                        BlockKind::Allowance(_) => games += until - from.max(now).min(until),
                        _ => {}
                    }
                }
                if now < games_begin || reason == PlanReason::WorkModeOff {
                    let open = latest - now.next_multiple_of(15);
                    assert_eq!(games, open.min(60), "{context}");
                }
            }
        }
    }
}
