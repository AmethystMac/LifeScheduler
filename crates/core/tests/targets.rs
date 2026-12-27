use std::collections::HashMap;

use chrono::NaiveDate;
use lifescheduler_core::config::{Config, DEFAULT_CONFIG_TOML, Weekday};
use lifescheduler_core::day::{DayType, suggest_day_type};
use lifescheduler_core::targets::{DailyTarget, capacity_minutes, daily_targets, week_start};

const MINUTE: i64 = 60;
const HOUR: i64 = 3600;

/// December 2026: the 21st is a Monday.
const MONDAY: u32 = 21;
const WEDNESDAY: u32 = 23;
const THURSDAY: u32 = 24;
const SATURDAY: u32 = 26;
const SUNDAY: u32 = 27;

fn december(day: u32) -> NaiveDate {
    date(2026, 12, day)
}

fn date(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).expect("a valid date")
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

fn without_templates() -> Config {
    let templates = DEFAULT_CONFIG_TOML
        .find("[[template.")
        .expect("the default config has templates");
    let rules = DEFAULT_CONFIG_TOML
        .find("[[rule]]")
        .expect("the default config has rules");
    let text = format!(
        "{}{}",
        &DEFAULT_CONFIG_TOML[..templates],
        &DEFAULT_CONFIG_TOML[rules..]
    );
    Config::from_toml_str(&text).expect("a valid config")
}

fn done(entries: &[(&str, i64)]) -> HashMap<String, i64> {
    entries
        .iter()
        .map(|&(name, seconds)| (name.to_string(), seconds))
        .collect()
}

/// The targets of a day of its usual type, with the default config.
fn targets_on(day: u32, done_before: &[(&str, i64)]) -> Vec<DailyTarget> {
    let date = december(day);
    daily_targets(
        &Config::built_in(),
        date,
        suggest_day_type(date),
        &done(done_before),
    )
}

fn target<'a>(targets: &'a [DailyTarget], category: &str) -> &'a DailyTarget {
    targets
        .iter()
        .find(|t| t.category == category)
        .unwrap_or_else(|| panic!("no target for {category}"))
}

fn today(targets: &[DailyTarget], category: &str) -> i64 {
    target(targets, category).today_seconds
}

// --- Task time of a day ---

#[test]
fn capacity_is_the_slot_time_of_the_template() {
    let config = Config::built_in();
    // 18:30–20:00 and 22:00–23:30.
    assert_eq!(capacity_minutes(&config, DayType::Workday), 180);
    // 09:00–12:30, 13:30–20:00 and 23:00–23:30.
    assert_eq!(capacity_minutes(&config, DayType::Weekend), 630);
    assert_eq!(capacity_minutes(&config, DayType::DayOff), 60);
}

#[test]
fn only_a_day_off_has_free_time_by_default() {
    let templates = Config::built_in().templates;
    assert!(templates.day_off.iter().any(|e| e.get_ref().free));
    for template in [&templates.evening, &templates.wfh, &templates.weekend] {
        assert!(template.iter().all(|e| !e.get_ref().free));
    }
}

#[test]
fn fixed_blocks_inside_a_slot_are_not_task_time() {
    let config = default_with(
        r#"lunch  = { start = "12:30", end = "13:30" }"#,
        r#"lunch  = { start = "12:30", end = "14:00" }"#,
    );
    // Half an hour of the slot from 13:30 is lunch now.
    assert_eq!(capacity_minutes(&config, DayType::DayOff), 30);
    assert_eq!(capacity_minutes(&config, DayType::Weekend), 600);
}

#[test]
fn overlapping_fixed_blocks_are_left_out_only_once() {
    let config = default_with(
        r#"lunch  = { start = "12:30", end = "13:30" }"#,
        "lunch = { start = \"12:30\", end = \"14:00\" }\n\
         walk = { start = \"13:45\", end = \"14:15\" }",
    );
    assert_eq!(capacity_minutes(&config, DayType::DayOff), 15);
}

#[test]
fn a_slot_until_bedtime_follows_the_configured_bedtime() {
    let config = default_with(
        r#"bedtime                 = "23:30""#,
        r#"bedtime                 = "00:30""#,
    );
    assert_eq!(capacity_minutes(&config, DayType::Workday), 240);
}

// --- Today's share ---

#[test]
fn monday_with_nothing_done_gets_its_share_of_the_week() {
    // 180 of the week's 5 × 180 + 2 × 630 minutes: a twelfth.
    let targets = targets_on(MONDAY, &[]);
    assert_eq!(
        targets[0],
        DailyTarget {
            category: "Projects".to_string(),
            today_seconds: HOUR,
            left_this_week_seconds: 12 * HOUR,
        }
    );
    assert_eq!(today(&targets, "LeetCode"), 20 * MINUTE);
    assert_eq!(today(&targets, "English"), 7 * MINUTE + 30);
}

#[test]
fn targets_come_in_planning_order_without_disabled_categories() {
    let targets = targets_on(MONDAY, &[]);
    let names: Vec<&str> = targets.iter().map(|t| t.category.as_str()).collect();
    assert_eq!(
        names,
        [
            "Projects", "LeetCode", "Job prep", "English", "Japanese", "Hindi"
        ]
    );
}

#[test]
fn saturday_on_track_gets_a_bigger_share_than_a_weekday() {
    let targets = targets_on(SATURDAY, &[("Projects", 5 * HOUR)]);
    assert_eq!(today(&targets, "Projects"), 3 * HOUR + 30 * MINUTE);
}

#[test]
fn saturday_with_a_backlog_gets_even_more() {
    let targets = targets_on(SATURDAY, &[("Projects", 2 * HOUR)]);
    assert_eq!(today(&targets, "Projects"), 5 * HOUR);
    assert_eq!(
        target(&targets, "Projects").left_this_week_seconds,
        10 * HOUR
    );
}

#[test]
fn the_last_day_of_the_week_gets_everything_that_is_left() {
    let targets = targets_on(SUNDAY, &[("Projects", HOUR)]);
    assert_eq!(today(&targets, "Projects"), 11 * HOUR);
}

#[test]
fn a_met_weekly_target_leaves_nothing_for_today() {
    let targets = targets_on(THURSDAY, &[("LeetCode", 4 * HOUR)]);
    assert_eq!(today(&targets, "LeetCode"), 0);
    assert_eq!(target(&targets, "LeetCode").left_this_week_seconds, 0);
}

#[test]
fn doing_more_than_the_weekly_target_never_goes_negative() {
    let targets = targets_on(THURSDAY, &[("LeetCode", 9 * HOUR)]);
    assert_eq!(today(&targets, "LeetCode"), 0);
    assert_eq!(target(&targets, "LeetCode").left_this_week_seconds, 0);
    // The extra hours are not taken from another category.
    assert_eq!(
        target(&targets, "Projects").left_this_week_seconds,
        12 * HOUR
    );
}

#[test]
fn time_in_categories_without_a_target_changes_nothing() {
    assert_eq!(
        targets_on(THURSDAY, &[("Games", 9 * HOUR), ("Work", 30 * HOUR)]),
        targets_on(THURSDAY, &[])
    );
}

#[test]
fn a_day_off_gets_less_and_the_next_day_gets_more() {
    let config = Config::built_in();
    let projects = |day, day_type, done_before: i64| {
        let done = done(&[("Projects", done_before)]);
        today(
            &daily_targets(&config, december(day), day_type, &done),
            "Projects",
        )
    };

    let workday = projects(WEDNESDAY, DayType::Workday, 0);
    let day_off = projects(WEDNESDAY, DayType::DayOff, 0);
    assert_eq!(workday, 72 * MINUTE);
    // 60 of 60 + 2 × 180 + 2 × 630 minutes.
    assert_eq!(day_off, 1543);

    let after_workday = projects(THURSDAY, DayType::Workday, workday);
    let after_day_off = projects(THURSDAY, DayType::Workday, day_off);
    assert!(
        after_day_off > after_workday,
        "{after_day_off} > {after_workday}"
    );
}

#[test]
fn following_the_targets_every_day_meets_the_week_exactly() {
    let mut done_so_far: HashMap<String, i64> = HashMap::new();
    for day in MONDAY..=SUNDAY {
        // Wednesday is an unexpected day off, so the days after it have to make up for it.
        let day_type = if day == WEDNESDAY {
            DayType::DayOff
        } else {
            suggest_day_type(december(day))
        };
        for t in daily_targets(&Config::built_in(), december(day), day_type, &done_so_far) {
            *done_so_far.entry(t.category).or_default() += t.today_seconds;
        }
    }
    assert_eq!(
        done_so_far,
        done(&[
            ("Projects", 12 * HOUR),
            ("LeetCode", 4 * HOUR),
            ("Job prep", 2 * HOUR),
            ("English", HOUR + 30 * MINUTE),
            ("Japanese", HOUR),
            ("Hindi", HOUR),
        ])
    );
}

#[test]
fn a_productive_category_without_a_weekly_target_needs_nothing() {
    let config = default_with("weekly_target_hours = 12", "");
    let targets = daily_targets(&config, december(MONDAY), DayType::Workday, &done(&[]));
    assert_eq!(today(&targets, "Projects"), 0);
    assert_eq!(today(&targets, "LeetCode"), 20 * MINUTE);
}

#[test]
fn a_negative_weekly_target_counts_as_none() {
    let config = default_with("weekly_target_hours = 12", "weekly_target_hours = -12");
    let targets = daily_targets(&config, december(MONDAY), DayType::Workday, &done(&[]));
    assert_eq!(today(&targets, "Projects"), 0);
}

#[test]
fn without_any_slots_there_is_nothing_to_do_today() {
    let config = without_templates();
    for day_type in [DayType::Workday, DayType::Weekend, DayType::DayOff] {
        assert_eq!(capacity_minutes(&config, day_type), 0);
        let targets = daily_targets(&config, december(MONDAY), day_type, &done(&[]));
        assert_eq!(today(&targets, "Projects"), 0);
        assert_eq!(
            target(&targets, "Projects").left_this_week_seconds,
            12 * HOUR
        );
    }
}

// --- The week ---

#[test]
fn a_week_starts_on_monday() {
    for day in MONDAY..=SUNDAY {
        assert_eq!(
            week_start(december(day), Weekday::Monday),
            december(MONDAY),
            "December {day}"
        );
    }
    assert_eq!(
        week_start(december(SUNDAY + 1), Weekday::Monday),
        december(28)
    );
}

#[test]
fn a_week_can_span_new_year() {
    assert_eq!(
        week_start(date(2027, 1, 1), Weekday::Monday),
        december(28),
        "a Friday"
    );
}

#[test]
fn a_week_can_start_on_another_day() {
    assert_eq!(week_start(december(26), Weekday::Sunday), december(20));
    assert_eq!(week_start(december(27), Weekday::Sunday), december(27));
    assert_eq!(week_start(december(25), Weekday::Saturday), december(19));
}

#[test]
fn the_share_follows_the_configured_week_start() {
    let config = default_with(
        r#"week_starts_on          = "Monday""#,
        r#"week_starts_on          = "Sunday""#,
    );
    // Saturday is the last day of this week.
    let targets = daily_targets(&config, december(SATURDAY), DayType::Weekend, &done(&[]));
    assert_eq!(today(&targets, "Projects"), 12 * HOUR);
}
