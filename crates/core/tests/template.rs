use lifescheduler_core::config::{Config, DEFAULT_CONFIG_TOML};
use lifescheduler_core::day::DayType;
use lifescheduler_core::planner::template::{
    AnytimeTask, Preference, Section, SectionKind, Skeleton, allowance_starts, day_skeleton,
};
use lifescheduler_core::time::ClockTime;

const LUNCH: &str = r#"lunch  = { start = "12:30", end = "13:30" }"#;
const DINNER: &str = r#"dinner = { start = "20:00", end = "21:00" }"#;
const BEDTIME: &str = r#"bedtime                 = "23:30""#;
const GAMES: &str = "daily_minutes = { workday = 60, weekend = 120 }";

/// Whether the work of a workday is over.
const WORKING: bool = false;
const WORK_DONE: bool = true;

fn time(text: &str) -> ClockTime {
    ClockTime::parse(text).expect("a valid HH:MM")
}

/// The default config with one piece of text replaced.
fn default_with(from: &str, to: &str) -> Config {
    assert_eq!(
        DEFAULT_CONFIG_TOML.matches(from).count(),
        1,
        "{from:?} must occur exactly once in the default config"
    );
    Config::from_toml_str(&DEFAULT_CONFIG_TOML.replace(from, to)).expect("a valid config")
}

/// The default config with other templates.
fn with_templates(templates: &str) -> Config {
    let start = DEFAULT_CONFIG_TOML
        .find("[[template.")
        .expect("the default config has templates");
    let end = DEFAULT_CONFIG_TOML
        .find("[[rule]]")
        .expect("the default config has rules");
    let text = format!(
        "{}{templates}\n{}",
        &DEFAULT_CONFIG_TOML[..start],
        &DEFAULT_CONFIG_TOML[end..]
    );
    Config::from_toml_str(&text).expect("a valid config")
}

fn describe(section: &Section) -> String {
    let kind = match &section.kind {
        SectionKind::Fixed(name) => name.clone(),
        SectionKind::Work => "work".to_string(),
        SectionKind::Allowance(name) => format!("allowance {name}"),
        SectionKind::Slot(Preference::Priority) => "slot".to_string(),
        SectionKind::Slot(Preference::Category(name)) => format!("slot for {name}"),
        SectionKind::Slot(Preference::Group(name)) => format!("slot for group {name}"),
        SectionKind::Free => "free".to_string(),
    };
    format!("{}-{} {kind}", section.from, section.until)
}

fn sections(config: &Config, day_type: DayType, start: &str, work_ended: bool) -> Vec<String> {
    day_skeleton(config, day_type, time(start), work_ended)
        .sections
        .iter()
        .map(describe)
        .collect()
}

fn workday(start: &str, work_ended: bool) -> Vec<String> {
    sections(&Config::built_in(), DayType::Workday, start, work_ended)
}

fn weekend(start: &str) -> Vec<String> {
    sections(&Config::built_in(), DayType::Weekend, start, WORKING)
}

fn day_off(start: &str) -> Vec<String> {
    sections(&Config::built_in(), DayType::DayOff, start, WORKING)
}

// --- The ideal day of each type ---

#[test]
fn a_workday_is_free_until_work_and_has_an_evening() {
    assert_eq!(
        workday("08:00", WORKING),
        [
            "08:00-11:00 free",
            "11:00-12:30 work",
            "12:30-13:30 lunch",
            "13:30-18:00 work",
            "18:00-18:30 slot",
            "18:30-19:00 slot for group Languages",
            "19:00-20:00 slot for LeetCode",
            "20:00-21:00 dinner",
            "21:00-22:00 allowance Games",
            "22:00-23:30 slot for Projects",
        ]
    );
}

#[test]
fn a_workday_started_after_work_is_only_the_evening() {
    assert_eq!(
        workday("18:30", WORK_DONE),
        [
            "18:30-19:00 slot for group Languages",
            "19:00-20:00 slot for LeetCode",
            "20:00-21:00 dinner",
            "21:00-22:00 allowance Games",
            "22:00-23:30 slot for Projects",
        ]
    );
}

#[test]
fn a_weekend_is_full_of_slots_around_the_meals_and_games() {
    assert_eq!(
        weekend("09:00"),
        [
            "09:00-12:30 slot",
            "12:30-13:30 lunch",
            "13:30-20:00 slot",
            "20:00-21:00 dinner",
            "21:00-23:00 allowance Games",
            "23:00-23:30 slot for group Languages",
        ]
    );
}

#[test]
fn a_day_off_is_free_with_one_task_for_any_time() {
    assert_eq!(
        day_off("09:00"),
        [
            "09:00-12:30 free",
            "12:30-13:30 lunch",
            "13:30-20:00 free",
            "20:00-21:00 dinner",
            "21:00-23:30 free",
        ]
    );
    let task = AnytimeTask {
        minutes: 60,
        preference: Preference::Priority,
    };
    let skeleton = day_skeleton(&Config::built_in(), DayType::DayOff, time("09:00"), WORKING);
    assert_eq!(skeleton.anytime, [task]);
}

#[test]
fn only_a_day_off_has_a_task_for_any_time() {
    for day_type in [DayType::Workday, DayType::Weekend] {
        let skeleton = day_skeleton(&Config::built_in(), day_type, time("09:00"), WORKING);
        assert!(!skeleton.sections.is_empty());
        assert_eq!(skeleton.anytime, []);
    }
}

// --- Starting later ---

#[test]
fn a_late_start_clips_the_first_slot_to_the_next_quarter() {
    let evening = workday("19:10", WORK_DONE);
    assert_eq!(
        evening[..3],
        [
            "19:10-19:15 free",
            "19:15-20:00 slot for LeetCode",
            "20:00-21:00 dinner",
        ]
    );
}

#[test]
fn a_start_on_the_quarter_wastes_nothing() {
    assert_eq!(
        workday("19:15", WORK_DONE)[0],
        "19:15-20:00 slot for LeetCode"
    );
}

#[test]
fn less_than_a_quarter_of_a_slot_is_free_time() {
    assert_eq!(
        workday("19:50", WORK_DONE)[..2],
        ["19:50-20:00 free", "20:00-21:00 dinner"]
    );
}

#[test]
fn work_and_meals_begin_at_the_exact_start() {
    assert_eq!(workday("14:07", WORKING)[0], "14:07-18:00 work");
    assert_eq!(weekend("12:41")[0], "12:41-13:30 lunch");
    assert_eq!(workday("20:20", WORK_DONE)[0], "20:20-21:00 dinner");
}

#[test]
fn a_start_during_games_moves_them_so_that_they_keep_their_length() {
    assert_eq!(
        workday("21:20", WORK_DONE),
        [
            "21:20-21:30 free",
            "21:30-22:30 allowance Games",
            "22:30-23:30 slot for Projects",
        ]
    );
}

#[test]
fn a_start_after_games_still_begins_with_them() {
    assert_eq!(
        workday("22:15", WORK_DONE),
        [
            "22:15-23:15 allowance Games",
            "23:15-23:30 slot for Projects",
        ]
    );
    assert_eq!(workday("22:45", WORK_DONE), ["22:45-23:30 allowance Games"]);
}

#[test]
fn moved_games_go_around_a_meal() {
    let config = with_templates(
        "[[template.weekend]]\nfrom = \"19:00\"\nuntil = \"20:00\"\nallowance = \"Games\"\n\
         [[template.weekend]]\nfrom = \"21:00\"\nslot = {}",
    );
    assert_eq!(
        sections(&config, DayType::Weekend, "19:30", WORKING),
        [
            "19:30-20:00 allowance Games",
            "20:00-21:00 dinner",
            "21:00-21:30 allowance Games",
            "21:30-23:30 slot",
        ]
    );
}

#[test]
fn the_time_for_games_begins_where_the_template_first_mentions_them() {
    let starts = |config: &Config, day_type| -> Vec<String> {
        allowance_starts(config, day_type)
            .iter()
            .map(|(name, from)| format!("{name} {from}"))
            .collect()
    };
    let config = Config::built_in();
    assert_eq!(starts(&config, DayType::Workday), ["Games 21:00"]);
    assert_eq!(starts(&config, DayType::Weekend), ["Games 21:00"]);
    assert!(starts(&config, DayType::DayOff).is_empty());

    let twice = with_templates(
        "[[template.weekend]]\nfrom = \"14:00\"\nuntil = \"15:30\"\nallowance = \"Games\"\n\
         [[template.weekend]]\nfrom = \"21:00\"\nallowance = \"Games\"",
    );
    assert_eq!(starts(&twice, DayType::Weekend), ["Games 14:00"]);
    let all_day = with_templates("[[template.weekend]]\nallowance = \"Games\"");
    assert_eq!(starts(&all_day, DayType::Weekend), ["Games 04:00"]);
}

#[test]
fn a_day_started_after_bedtime_is_empty() {
    for start in ["23:30", "23:45", "00:30", "03:59"] {
        for day_type in [DayType::Workday, DayType::Weekend, DayType::DayOff] {
            let skeleton = day_skeleton(&Config::built_in(), day_type, time(start), WORK_DONE);
            assert_eq!(skeleton, Skeleton::default(), "{day_type:?} at {start}");
        }
    }
    assert_eq!(day_off("23:20"), ["23:20-23:30 free"]);
}

// --- The end of work ---

#[test]
fn work_that_ended_early_makes_room_for_tasks() {
    assert_eq!(
        workday("17:00", WORK_DONE)[..3],
        [
            "17:00-18:30 slot",
            "18:30-19:00 slot for group Languages",
            "19:00-20:00 slot for LeetCode",
        ]
    );
    assert_eq!(
        workday("12:00", WORK_DONE)[..3],
        ["12:00-12:30 slot", "12:30-13:30 lunch", "13:30-18:30 slot"]
    );
}

#[test]
fn work_that_ended_between_two_quarters_leaves_a_few_free_minutes() {
    assert_eq!(
        workday("18:10", WORK_DONE)[..3],
        [
            "18:10-18:15 free",
            "18:15-18:30 slot",
            "18:30-19:00 slot for group Languages",
        ]
    );
}

#[test]
fn after_the_usual_end_of_work_it_makes_no_difference_whether_it_has_ended() {
    assert_eq!(workday("18:40", WORKING), workday("18:40", WORK_DONE));
    assert_eq!(
        workday("18:40", WORKING)[1],
        "18:45-19:00 slot for group Languages"
    );
}

// --- Bedtime ---

#[test]
fn nothing_is_planned_after_bedtime() {
    let config = with_templates(
        "[[template.weekend]]\nfrom = \"22:00\"\nuntil = \"01:00\"\nslot = {}\n\
         [[template.weekend]]\nfrom = \"01:00\"\nuntil = \"02:00\"\nallowance = \"Games\"",
    );
    assert_eq!(
        sections(&config, DayType::Weekend, "21:00", WORKING),
        ["21:00-22:00 free", "22:00-23:30 slot"]
    );
}

#[test]
fn a_meal_does_not_go_past_bedtime_either() {
    let config = default_with(DINNER, r#"dinner = { start = "23:00", end = "23:45" }"#);
    let evening = sections(&config, DayType::Workday, "21:00", WORK_DONE);
    assert_eq!(
        evening[1..],
        ["22:00-23:00 slot for Projects", "23:00-23:30 dinner"]
    );
}

#[test]
fn the_last_slot_follows_a_bedtime_after_midnight() {
    let config = default_with(BEDTIME, r#"bedtime                 = "00:30""#);
    let evening = sections(&config, DayType::Workday, "21:00", WORK_DONE);
    assert_eq!(evening[1..], ["22:00-00:30 slot for Projects"]);
    let evening = sections(&config, DayType::Workday, "00:05", WORK_DONE);
    assert_eq!(evening, ["00:05-00:15 free", "00:15-00:30 allowance Games"]);
}

// --- Fixed blocks ---

#[test]
fn a_moved_meal_wins_over_what_the_template_says() {
    let config = default_with(DINNER, r#"dinner = { start = "19:30", end = "20:30" }"#);
    assert_eq!(
        sections(&config, DayType::Workday, "19:00", WORK_DONE),
        [
            "19:00-19:30 slot for LeetCode",
            "19:30-20:30 dinner",
            "20:30-21:00 free",
            "21:00-22:00 allowance Games",
            "22:00-23:30 slot for Projects",
        ]
    );
}

#[test]
fn a_meal_at_odd_minutes_keeps_its_time_and_the_tasks_stay_on_quarters() {
    let config = default_with(LUNCH, r#"lunch  = { start = "12:40", end = "13:20" }"#);
    let config_day = sections(&config, DayType::Weekend, "12:00", WORKING);
    assert_eq!(
        config_day[..4],
        [
            "12:00-12:30 slot",
            "12:30-12:40 free",
            "12:40-13:20 lunch",
            "13:20-13:30 free",
        ]
    );

    let config = default_with(LUNCH, r#"lunch  = { start = "12:20", end = "13:40" }"#);
    let config_day = sections(&config, DayType::Weekend, "12:00", WORKING);
    assert_eq!(
        config_day[..5],
        [
            "12:00-12:15 slot",
            "12:15-12:20 free",
            "12:20-13:40 lunch",
            "13:40-13:45 free",
            "13:45-20:00 slot",
        ]
    );
}

#[test]
fn of_two_overlapping_fixed_blocks_the_earlier_one_is_finished_first() {
    let config = default_with(
        LUNCH,
        "lunch = { start = \"12:30\", end = \"14:00\" }\n\
         a_walk = { start = \"13:45\", end = \"14:15\" }",
    );
    assert_eq!(
        sections(&config, DayType::Weekend, "12:30", WORKING)[..3],
        [
            "12:30-14:00 lunch",
            "14:00-14:15 a_walk",
            "14:15-20:00 slot"
        ]
    );
}

#[test]
fn without_templates_there_are_only_meals_and_free_time() {
    let config = with_templates("");
    for day_type in [DayType::Workday, DayType::Weekend, DayType::DayOff] {
        assert_eq!(
            sections(&config, day_type, "12:00", WORKING),
            [
                "12:00-12:30 free",
                "12:30-13:30 lunch",
                "13:30-20:00 free",
                "20:00-21:00 dinner",
                "21:00-23:30 free",
            ]
        );
    }
}

// --- The allowance ---

#[test]
fn games_last_as_long_as_the_allowance_of_the_day() {
    let config = default_with(GAMES, "daily_minutes = { workday = 30, weekend = 90 }");
    assert_eq!(
        sections(&config, DayType::Workday, "21:00", WORK_DONE),
        [
            "21:00-21:30 allowance Games",
            "21:30-22:00 free",
            "22:00-23:30 slot for Projects",
        ]
    );
    assert_eq!(
        sections(&config, DayType::Weekend, "21:00", WORKING)[0],
        "21:00-22:30 allowance Games"
    );
}

#[test]
fn a_late_start_within_a_long_games_entry_still_leaves_the_whole_allowance() {
    let config = default_with(GAMES, "daily_minutes = { workday = 60, weekend = 60 }");
    assert_eq!(
        sections(&config, DayType::Weekend, "21:40", WORKING)[..2],
        ["21:40-21:45 free", "21:45-22:45 allowance Games"]
    );
}

#[test]
fn games_never_go_past_the_end_of_their_entry() {
    let config = default_with(GAMES, "daily_minutes = { workday = 180, weekend = 120 }");
    assert_eq!(
        sections(&config, DayType::Workday, "21:00", WORK_DONE)[0],
        "21:00-22:00 allowance Games"
    );
}

#[test]
fn an_allowance_between_two_quarters_is_rounded_up() {
    let config = default_with(GAMES, "daily_minutes = { workday = 40, weekend = 120 }");
    assert_eq!(
        sections(&config, DayType::Workday, "21:00", WORK_DONE)[0],
        "21:00-21:45 allowance Games"
    );
}

#[test]
fn two_games_entries_share_one_allowance() {
    let config = with_templates(
        "[[template.weekend]]\nfrom = \"14:00\"\nuntil = \"15:30\"\nallowance = \"Games\"\n\
         [[template.weekend]]\nfrom = \"21:00\"\nallowance = \"Games\"",
    );
    let games: Vec<String> = sections(&config, DayType::Weekend, "09:00", WORKING)
        .into_iter()
        .filter(|s| s.ends_with("Games"))
        .collect();
    assert_eq!(
        games,
        ["14:00-15:30 allowance Games", "21:00-21:30 allowance Games"]
    );
}

#[test]
fn without_an_allowance_the_time_is_free() {
    let free = "21:00-22:00 free";
    let none = default_with(GAMES, "daily_minutes = { workday = 0, weekend = 120 }");
    let no_amounts = default_with(GAMES, "");
    let disabled = default_with(GAMES, &format!("{GAMES}\nenabled = false"));
    for config in [none, no_amounts, disabled] {
        assert_eq!(
            sections(&config, DayType::Workday, "21:00", WORK_DONE)[0],
            free
        );
    }
}

// --- Config files ---

#[test]
fn a_task_for_any_time_can_prefer_a_category_or_a_group() {
    let config = with_templates(
        "[[template.weekend]]\nminutes = 45\nslot = { prefer = \"LeetCode\" }\n\
         [[template.weekend]]\nminutes = 30\nslot = { prefer_group = \"Languages\" }",
    );
    let skeleton = day_skeleton(&config, DayType::Weekend, time("09:00"), WORKING);
    assert_eq!(
        skeleton.anytime,
        [
            AnytimeTask {
                minutes: 45,
                preference: Preference::Category("LeetCode".to_string()),
            },
            AnytimeTask {
                minutes: 30,
                preference: Preference::Group("Languages".to_string()),
            },
        ]
    );
}

#[test]
fn an_old_config_file_keeps_its_own_shape() {
    let config = with_templates(
        "[[template.evening]]\nuntil = \"20:00\"\nslot = {}\n\
         [[template.wfh]]\nuntil = \"11:00\"\nslot = {}\n\
         [[template.wfh]]\nfrom = \"11:00\"\nuntil = \"18:00\"\nwork = true\n\
         [[template.wfh]]\nfrom = \"18:00\"\nuntil = \"19:00\"\nslot = { prefer_group = \"Languages\" }\n\
         [[template.day_off]]\nfrom = \"13:30\"\nuntil = \"14:30\"\nslot = {}",
    );
    assert_eq!(
        sections(&config, DayType::Workday, "09:45", WORKING)[..5],
        [
            "09:45-11:00 slot",
            "11:00-12:30 work",
            "12:30-13:30 lunch",
            "13:30-18:00 work",
            "18:00-19:00 slot for group Languages",
        ]
    );
    assert_eq!(
        sections(&config, DayType::DayOff, "13:30", WORKING)[0],
        "13:30-14:30 slot"
    );
}

#[test]
fn tasks_and_games_follow_the_configured_step() {
    let step = "block_step_minutes      = 15";
    let config = default_with(step, "block_step_minutes      = 30");
    assert_eq!(
        sections(&config, DayType::Workday, "19:10", WORK_DONE)[..2],
        ["19:10-19:30 free", "19:30-20:00 slot for LeetCode"]
    );
    // Nonsense, but it must not crash.
    let config = default_with(step, "block_step_minutes      = 0");
    assert_eq!(
        sections(&config, DayType::Workday, "19:10", WORK_DONE)[0],
        "19:10-20:00 slot for LeetCode"
    );
    let config = default_with(step, "block_step_minutes      = 4294967295");
    assert_eq!(
        sections(&config, DayType::Workday, "19:10", WORK_DONE)[0],
        "19:10-20:00 free"
    );
}

#[test]
fn an_absurdly_long_allowance_just_fills_its_entry() {
    let config = default_with(
        GAMES,
        "daily_minutes = { workday = 4294967295, weekend = 120 }",
    );
    assert_eq!(
        sections(&config, DayType::Workday, "21:00", WORK_DONE)[0],
        "21:00-22:00 allowance Games"
    );
}

// --- Whatever the start ---

#[test]
fn the_sections_always_cover_the_day_from_its_start_to_bedtime() {
    let config = default_with(LUNCH, r#"lunch  = { start = "12:20", end = "13:40" }"#);
    let boundary = config.settings.day_boundary;
    let bedtime = config.settings.bedtime;
    for minute in 0..bedtime.minutes_into_day(boundary) {
        let start = ClockTime::from_minutes_into_day(minute, boundary);
        for (day_type, work_ended) in [
            (DayType::Workday, WORKING),
            (DayType::Workday, WORK_DONE),
            (DayType::Weekend, WORKING),
            (DayType::DayOff, WORKING),
        ] {
            let sections = day_skeleton(&config, day_type, start, work_ended).sections;
            let case = format!("{day_type:?} at {start}: {sections:?}");
            assert_eq!(sections.first().map(|s| s.from), Some(start), "{case}");
            assert_eq!(sections.last().map(|s| s.until), Some(bedtime), "{case}");
            for pair in sections.windows(2) {
                assert_eq!(pair[0].until, pair[1].from, "{case}");
                assert_ne!(pair[0].kind, pair[1].kind, "{case}");
            }
            for section in &sections {
                let (from, until) = (section.from.minutes(), section.until.minutes());
                assert!(from < until, "{case}");
                if matches!(
                    section.kind,
                    SectionKind::Slot(_) | SectionKind::Allowance(_)
                ) {
                    assert_eq!((from % 15, until % 15), (0, 0), "{case}");
                }
            }
        }
    }
}
