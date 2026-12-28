//! Whole days, planned from the weekly targets, the shape of the day and what is already done.

use std::collections::HashMap;

use chrono::NaiveDate;
use lifescheduler_core::config::{Config, DEFAULT_CONFIG_TOML};
use lifescheduler_core::day::DayType;
use lifescheduler_core::planner::fill::fill_slots;
use lifescheduler_core::planner::template::{SectionKind, day_skeleton};
use lifescheduler_core::planner::{AnytimeBlock, Block, BlockKind, Plan};
use lifescheduler_core::targets::daily_targets;
use lifescheduler_core::time::ClockTime;

/// December 2026: the 21st is a Monday.
const MONDAY: u32 = 21;
const WEDNESDAY: u32 = 23;
const THURSDAY: u32 = 24;
const FRIDAY: u32 = 25;
const SATURDAY: u32 = 26;
const SUNDAY: u32 = 27;

const STEP: &str = "block_step_minutes      = 15";
const MAX: &str = "block_max_minutes       = 90";

/// The weekly targets of the default config, in minutes.
const WHOLE_WEEK: [(&str, f64); 6] = [
    ("Projects", 720.0),
    ("LeetCode", 240.0),
    ("Job prep", 120.0),
    ("English", 90.0),
    ("Japanese", 60.0),
    ("Hindi", 60.0),
];

/// What five workdays leave done when the targets are followed exactly: 5 of 12 parts.
const ON_TRACK_FOR_SATURDAY: [(&str, f64); 6] = [
    ("Projects", 300.0),
    ("LeetCode", 100.0),
    ("Job prep", 50.0),
    ("English", 37.5),
    ("Japanese", 25.0),
    ("Hindi", 25.0),
];

/// One day to plan. The work of a workday is over, unless `working` is set.
struct Case<'a> {
    config: Config,
    day: u32,
    day_type: DayType,
    start: &'a str,
    working: bool,
    /// Minutes per category from the start of the week up to yesterday.
    before: &'a [(&'a str, f64)],
    /// Minutes per category today.
    today: &'a [(&'a str, f64)],
    order: &'a [&'a str],
}

impl<'a> Case<'a> {
    fn new(day: u32, day_type: DayType, start: &'a str) -> Self {
        Self {
            config: Config::built_in(),
            day,
            day_type,
            start,
            working: false,
            before: &[],
            today: &[],
            order: &[],
        }
    }

    fn workday(day: u32, start: &'a str) -> Self {
        Self::new(day, DayType::Workday, start)
    }

    fn weekend(day: u32, start: &'a str) -> Self {
        Self::new(day, DayType::Weekend, start)
    }

    fn plan(&self) -> Plan {
        let date = NaiveDate::from_ymd_opt(2026, 12, self.day).expect("a valid date");
        let start = ClockTime::parse(self.start).expect("a valid HH:MM");
        let order: Vec<String> = self.order.iter().map(|name| name.to_string()).collect();
        fill_slots(
            &self.config,
            &day_skeleton(&self.config, self.day_type, start, !self.working),
            &daily_targets(&self.config, date, self.day_type, &seconds(self.before)),
            &seconds(self.today),
            &order,
        )
    }

    fn blocks(&self) -> Vec<String> {
        self.plan().blocks.iter().map(describe).collect()
    }
}

fn seconds(minutes: &[(&str, f64)]) -> HashMap<String, i64> {
    minutes
        .iter()
        .map(|&(name, minutes)| (name.to_string(), (minutes * 60.0) as i64))
        .collect()
}

fn describe(block: &Block) -> String {
    let kind = match &block.kind {
        BlockKind::Fixed(name) => format!("[{name}]"),
        BlockKind::Work => "[work]".to_string(),
        BlockKind::Allowance(name) => format!("[{name}]"),
        BlockKind::Task(name) => name.clone(),
        BlockKind::Free => "free".to_string(),
    };
    format!("{}-{} {kind}", block.from, block.until)
}

/// The default config with some pieces of text replaced.
fn default_with(changes: &[(&str, &str)]) -> Config {
    let mut text = DEFAULT_CONFIG_TOML.to_string();
    for (from, to) in changes {
        assert_eq!(
            text.matches(from).count(),
            1,
            "{from:?} must occur exactly once in the config"
        );
        text = text.replace(from, to);
    }
    Config::from_toml_str(&text).expect("a valid config")
}

// --- The ideal evening ---

#[test]
fn an_evening_started_on_time_is_the_ideal_evening() {
    assert_eq!(
        Case::workday(MONDAY, "18:30").blocks(),
        [
            "18:30-19:00 English",
            "19:00-20:00 LeetCode",
            "20:00-21:00 [dinner]",
            "21:00-22:00 [Games]",
            "22:00-23:30 Projects",
        ]
    );
}

#[test]
fn a_task_done_during_work_makes_room_for_others_in_the_evening() {
    let case = Case {
        today: &[("LeetCode", 45.0)],
        ..Case::workday(MONDAY, "18:10")
    };
    assert_eq!(
        case.blocks(),
        [
            "18:10-18:15 free",
            "18:15-18:30 Projects",
            "18:30-19:00 English",
            // LeetCode is met, so its slot goes to the first category that needs time.
            "19:00-20:00 Projects",
            "20:00-21:00 [dinner]",
            "21:00-22:00 [Games]",
            // Projects is met now too.
            "22:00-23:30 Job prep",
        ]
    );
}

#[test]
fn work_and_the_free_morning_stay_as_they_are() {
    let case = Case {
        working: true,
        ..Case::workday(MONDAY, "09:45")
    };
    assert_eq!(
        case.blocks()[..5],
        [
            "09:45-11:00 free",
            "11:00-12:30 [work]",
            "12:30-13:30 [lunch]",
            "13:30-18:00 [work]",
            "18:00-18:30 Projects",
        ]
    );
}

// --- One language per evening ---

#[test]
fn following_the_plan_moves_on_to_the_next_language_during_the_week() {
    let mut before: HashMap<&str, f64> = HashMap::new();
    let mut languages = Vec::new();
    for day in MONDAY..=FRIDAY {
        let done: Vec<(&str, f64)> = before.iter().map(|(&name, &done)| (name, done)).collect();
        let plan = Case {
            before: &done,
            ..Case::workday(day, "18:30")
        }
        .plan();
        let BlockKind::Task(language) = &plan.blocks[0].kind else {
            panic!("no language on day {day}: {plan:?}");
        };
        let (name, _) = WHOLE_WEEK
            .into_iter()
            .find(|(name, _)| name == language)
            .expect("a category of the config");
        *before.entry(name).or_default() += 30.0;
        languages.push(name);
    }
    assert_eq!(
        languages,
        ["English", "English", "English", "Japanese", "Japanese"]
    );
}

#[test]
fn the_language_slot_goes_to_another_task_when_no_language_needs_time_today() {
    let case = Case {
        today: &[("English", 30.0), ("Japanese", 30.0), ("Hindi", 30.0)],
        ..Case::workday(MONDAY, "18:30")
    };
    assert_eq!(case.blocks()[0], "18:30-19:00 Projects");
}

// --- The order of the day ---

#[test]
fn the_order_of_the_day_decides_slots_without_a_preference() {
    let config_order = Case::workday(MONDAY, "18:00");
    assert_eq!(config_order.blocks()[0], "18:00-18:30 Projects");

    let leetcode_first = Case {
        order: &["LeetCode"],
        ..Case::workday(MONDAY, "18:00")
    };
    assert_eq!(
        leetcode_first.blocks(),
        [
            "18:00-18:30 LeetCode",
            "18:30-19:00 English",
            // Its need of 20 minutes is met already. The rest follow in the config's order.
            "19:00-20:00 Projects",
            "20:00-21:00 [dinner]",
            "21:00-22:00 [Games]",
            "22:00-23:30 Job prep",
        ]
    );
}

#[test]
fn the_order_of_the_day_decides_which_language_it_is() {
    let case = Case {
        order: &["Hindi", "Projects", "English"],
        ..Case::workday(MONDAY, "18:30")
    };
    assert_eq!(case.blocks()[0], "18:30-19:00 Hindi");
}

#[test]
fn unknown_names_in_the_order_are_ignored() {
    let case = Case {
        order: &["Gardening", "Games", "Japanese"],
        ..Case::workday(MONDAY, "18:30")
    };
    assert_eq!(case.blocks()[0], "18:30-19:00 Japanese");
}

// --- Weekends ---

#[test]
fn a_weekend_day_is_filled_by_need_and_then_works_ahead() {
    let case = Case {
        before: &ON_TRACK_FOR_SATURDAY,
        ..Case::weekend(SATURDAY, "09:00")
    };
    assert_eq!(
        case.blocks(),
        [
            // 210 minutes, in blocks of 90 at most.
            "09:00-10:30 Projects",
            "10:30-12:00 Projects",
            "12:00-12:30 Projects",
            "12:30-13:30 [lunch]",
            // 70, 35, 26, 18 and 18 minutes, rounded up.
            "13:30-14:45 LeetCode",
            "14:45-15:30 Job prep",
            "15:30-16:00 English",
            "16:00-16:30 Japanese",
            "16:30-17:00 Hindi",
            // Everything for today is planned, so this is ahead of Sunday.
            "17:00-18:30 Projects",
            "18:30-20:00 Projects",
            "20:00-21:00 [dinner]",
            "21:00-23:00 [Games]",
            "23:00-23:30 English",
        ]
    );
}

#[test]
fn a_need_that_does_not_fit_before_a_meal_continues_after_it() {
    let case = Case {
        before: &ON_TRACK_FOR_SATURDAY,
        ..Case::weekend(SATURDAY, "11:30")
    };
    assert_eq!(
        case.blocks()[..5],
        [
            "11:30-12:30 Projects",
            "12:30-13:30 [lunch]",
            "13:30-15:00 Projects",
            "15:00-16:00 Projects",
            "16:00-17:15 LeetCode",
        ]
    );
}

#[test]
fn time_is_free_once_the_week_is_done() {
    let case = Case {
        before: &[
            ("LeetCode", 220.0),
            ("Projects", 720.0),
            ("Job prep", 120.0),
            ("English", 90.0),
            ("Japanese", 60.0),
            ("Hindi", 60.0),
        ],
        ..Case::weekend(SUNDAY, "09:00")
    };
    assert_eq!(
        case.blocks(),
        [
            "09:00-09:30 LeetCode",
            "09:30-12:30 free",
            "12:30-13:30 [lunch]",
            "13:30-20:00 free",
            "20:00-21:00 [dinner]",
            "21:00-23:00 [Games]",
            "23:00-23:30 free",
        ]
    );
}

// --- Targets that are met ---

#[test]
fn when_today_is_done_slots_work_ahead_on_what_they_prefer() {
    let case = Case {
        today: &[
            ("Projects", 60.0),
            ("LeetCode", 20.0),
            ("Job prep", 10.0),
            ("English", 7.5),
            ("Japanese", 5.0),
            ("Hindi", 5.0),
        ],
        ..Case::workday(MONDAY, "18:30")
    };
    assert_eq!(
        case.blocks(),
        [
            "18:30-19:00 English",
            "19:00-20:00 LeetCode",
            "20:00-21:00 [dinner]",
            "21:00-22:00 [Games]",
            "22:00-23:30 Projects",
        ]
    );
}

#[test]
fn a_slot_whose_category_is_done_for_the_week_works_ahead_on_another() {
    let case = Case {
        today: &[
            ("Projects", 60.0),
            ("LeetCode", 240.0),
            ("Job prep", 10.0),
            ("English", 7.5),
            ("Japanese", 5.0),
            ("Hindi", 5.0),
        ],
        ..Case::workday(MONDAY, "19:00")
    };
    assert_eq!(case.blocks()[0], "19:00-20:00 Projects");
}

#[test]
fn games_stay_when_every_weekly_target_is_met() {
    let case = Case {
        before: &WHOLE_WEEK,
        ..Case::workday(THURSDAY, "18:30")
    };
    assert_eq!(
        case.blocks(),
        [
            "18:30-20:00 free",
            "20:00-21:00 [dinner]",
            "21:00-22:00 [Games]",
            "22:00-23:30 free",
        ]
    );
}

// --- Block sizes ---

#[test]
fn neighbouring_blocks_of_one_category_are_joined_and_cut_at_the_maximum() {
    let case = Case {
        before: &[
            ("LeetCode", 240.0),
            ("English", 90.0),
            ("Japanese", 60.0),
            ("Hindi", 60.0),
        ],
        ..Case::workday(FRIDAY, "18:00")
    };
    // Three slots, all for Projects, which needs 90 minutes.
    assert_eq!(
        case.blocks(),
        [
            "18:00-19:30 Projects",
            "19:30-20:00 Projects",
            "20:00-21:00 [dinner]",
            "21:00-22:00 [Games]",
            "22:00-23:30 Job prep",
        ]
    );
}

#[test]
fn blocks_follow_the_configured_step_and_maximum() {
    let case = Case {
        config: default_with(&[
            (STEP, "block_step_minutes = 30"),
            (MAX, "block_max_minutes = 60"),
        ]),
        before: &ON_TRACK_FOR_SATURDAY,
        ..Case::weekend(SATURDAY, "11:00")
    };
    assert_eq!(
        case.blocks(),
        [
            "11:00-12:00 Projects",
            "12:00-12:30 Projects",
            "12:30-13:30 [lunch]",
            "13:30-14:30 Projects",
            "14:30-15:30 Projects",
            // 70 minutes become 90.
            "15:30-16:30 LeetCode",
            "16:30-17:00 LeetCode",
            "17:00-18:00 Job prep",
            "18:00-18:30 English",
            "18:30-19:00 Japanese",
            "19:00-19:30 Hindi",
            "19:30-20:00 Projects",
            "20:00-21:00 [dinner]",
            "21:00-23:00 [Games]",
            "23:00-23:30 English",
        ]
    );
}

#[test]
fn a_maximum_that_does_not_fit_the_step_is_rounded_down_to_it() {
    for (max, first) in [
        ("100", "22:00-23:30 Projects"),
        ("50", "22:00-22:45 Projects"),
        // Never shorter than one step.
        ("5", "22:00-22:15 Projects"),
        ("0", "22:00-22:15 Projects"),
    ] {
        let case = Case {
            config: default_with(&[(MAX, &format!("block_max_minutes = {max}"))]),
            ..Case::workday(MONDAY, "18:30")
        };
        let after_games = case.blocks().into_iter().find(|b| b.starts_with("22:00"));
        assert_eq!(after_games.as_deref(), Some(first), "maximum {max}");
    }
}

// --- Days off ---

#[test]
fn a_day_off_has_one_task_for_the_top_category() {
    let task = |order: &[&str], before: &[(&str, f64)]| {
        Case {
            order,
            before,
            ..Case::new(WEDNESDAY, DayType::DayOff, "09:00")
        }
        .plan()
        .anytime
    };
    let an_hour_of = |category: &str| {
        vec![AnytimeBlock {
            category: category.to_string(),
            minutes: 60,
        }]
    };
    assert_eq!(task(&[], &[]), an_hour_of("Projects"));
    assert_eq!(task(&["LeetCode"], &[]), an_hour_of("LeetCode"));
    assert_eq!(task(&[], &[("Projects", 720.0)]), an_hour_of("LeetCode"));
    assert_eq!(task(&[], &WHOLE_WEEK), []);
}

#[test]
fn the_rest_of_a_day_off_is_free() {
    assert_eq!(
        Case::new(WEDNESDAY, DayType::DayOff, "09:00").blocks(),
        [
            "09:00-12:30 free",
            "12:30-13:30 [lunch]",
            "13:30-20:00 free",
            "20:00-21:00 [dinner]",
            "21:00-23:30 free",
        ]
    );
}

// --- Unusual days ---

#[test]
fn a_slot_that_prefers_a_disabled_category_goes_by_priority() {
    let case = Case {
        config: default_with(&[(
            "weekly_target_hours = 4",
            "weekly_target_hours = 4\nenabled = false",
        )]),
        ..Case::workday(MONDAY, "19:00")
    };
    assert_eq!(case.blocks()[0], "19:00-20:00 Projects");
}

#[test]
fn a_day_started_after_bedtime_has_no_plan() {
    assert_eq!(Case::workday(MONDAY, "23:30").plan(), Plan::default());
}

#[test]
fn a_plan_covers_the_day_without_changing_its_shape() {
    let boundary = Config::built_in().settings.day_boundary;
    let bedtime = Config::built_in().settings.bedtime;
    let minutes_of = |time: ClockTime| time.minutes_into_day(boundary);
    // Every 7th minute is enough to meet each minute of a quarter hour.
    for minute in (0..minutes_of(bedtime)).step_by(7) {
        let start = ClockTime::from_minutes_into_day(minute, boundary);
        let text = start.to_string();
        for (day_type, working) in [
            (DayType::Workday, true),
            (DayType::Workday, false),
            (DayType::Weekend, false),
            (DayType::DayOff, false),
        ] {
            let case = Case {
                working,
                before: &ON_TRACK_FOR_SATURDAY,
                ..Case::new(THURSDAY, day_type, &text)
            };
            let blocks = case.plan().blocks;
            let context = format!("{day_type:?} at {start}: {blocks:?}");

            assert_eq!(blocks.first().map(|b| b.from), Some(start), "{context}");
            assert_eq!(blocks.last().map(|b| b.until), Some(bedtime), "{context}");
            for pair in blocks.windows(2) {
                assert_eq!(pair[0].until, pair[1].from, "{context}");
                let length = minutes_of(pair[0].until) - minutes_of(pair[0].from);
                assert!(pair[0].kind != pair[1].kind || length == 90, "{context}");
            }
            for block in &blocks {
                let (from, until) = (minutes_of(block.from), minutes_of(block.until));
                assert!(from < until, "{context}");
                if matches!(block.kind, BlockKind::Task(_)) {
                    assert_eq!((from % 15, until % 15), (0, 0), "{context}");
                    assert!(until - from <= 90, "{context}");
                }
            }

            let kept: Vec<Block> = day_skeleton(&case.config, day_type, start, !working)
                .sections
                .into_iter()
                .filter_map(|section| {
                    let kind = match section.kind {
                        SectionKind::Fixed(name) => BlockKind::Fixed(name),
                        SectionKind::Work => BlockKind::Work,
                        SectionKind::Allowance(name) => BlockKind::Allowance(name),
                        SectionKind::Slot(_) | SectionKind::Free => return None,
                    };
                    let (from, until) = (section.from, section.until);
                    Some(Block { from, until, kind })
                })
                .collect();
            let planned: Vec<Block> = blocks
                .iter()
                .filter(|b| !matches!(b.kind, BlockKind::Task(_) | BlockKind::Free))
                .cloned()
                .collect();
            assert_eq!(planned, kept, "{context}");
        }
    }
}
