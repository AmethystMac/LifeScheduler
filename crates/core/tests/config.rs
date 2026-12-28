use std::collections::HashSet;

use lifescheduler_core::config::{CategoryKind, Config, DEFAULT_CONFIG_TOML};

/// A small valid config. Tests change one thing in it and check the reported line.
const BASE: &str = r##"
[settings]
sample_interval_seconds = 2
idle_threshold_minutes = 5
day_boundary = "04:00"
week_starts_on = "Monday"
bedtime = "23:30"
bedtime_final_nudge = "00:00"
block_step_minutes = 15
block_max_minutes = 90

[fixed]
dinner = { start = "20:00", end = "21:00" }

[wfh]
work_start = "11:00"
work_end_prompt = "18:00"
work_end_reprompt_minutes = 30

[work_mode]
still_working_reminder_minutes = 60

[[category]]
name = "Projects"
kind = "productive"
weekly_target_hours = 12
color = "#4E79A7"

[[category]]
name = "English"
kind = "productive"
group = "Languages"
weekly_target_hours = 1.5
color = "#59A14F"

[[category]]
name = "Games"
kind = "allowance"
daily_minutes = { workday = 60, weekend = 120 }
color = "#E15759"

[priority]
default = ["Projects", "English"]

[[template.workday]]
until = "19:00"
slot = { prefer_group = "Languages" }

[[template.workday]]
from = "21:00"
until = "22:00"
allowance = "Games"

[[template.workday]]
from = "22:00"
slot = { prefer = "Projects" }

[[rule]]
category = "Projects"
exe = ["Code.exe"]
"##;

/// 1-based line of the first line in `text` that contains `needle`.
fn line_of(text: &str, needle: &str) -> usize {
    text.lines()
        .position(|line| line.contains(needle))
        .unwrap_or_else(|| panic!("{needle:?} not found"))
        + 1
}

fn replace_once(text: &str, from: &str, to: &str) -> String {
    assert!(text.contains(from), "{from:?} not found");
    text.replacen(from, to, 1)
}

/// Parses `text`, expects exactly one problem, and returns its line and message.
fn single_problem(text: &str) -> (Option<usize>, String) {
    let err = Config::from_toml_str(text).expect_err("config should be rejected");
    assert_eq!(err.problems.len(), 1, "{err}");
    let problem = &err.problems[0];
    (problem.line, problem.message.clone())
}

#[test]
fn base_config_is_valid() {
    let config = Config::from_toml_str(BASE).unwrap();
    assert_eq!(config.categories.len(), 3);
    assert_eq!(config.settings.bedtime.to_string(), "23:30");
}

/// A default category: name, kind, group, weekly hours, and minutes on a workday, on the weekend
/// and on a day off.
type DefaultCategory<'a> = (
    &'a str,
    CategoryKind,
    Option<&'a str>,
    Option<f64>,
    Option<[u32; 3]>,
);

#[test]
fn the_default_categories_have_their_kinds_groups_and_targets() {
    use CategoryKind::{Allowance, Passive, Productive};
    let languages = Some("Languages");
    let config = Config::from_toml_str(DEFAULT_CONFIG_TOML).unwrap();
    let categories: Vec<DefaultCategory> = config
        .categories
        .iter()
        .map(|c| {
            let minutes = c.daily_minutes.as_ref();
            (
                c.name.as_ref().as_str(),
                c.kind,
                c.group.as_deref(),
                c.weekly_target_hours,
                minutes.map(|m| [m.workday, m.weekend, m.day_off]),
            )
        })
        .collect();
    assert_eq!(
        categories,
        [
            ("Projects", Productive, None, Some(12.0), None),
            ("LeetCode", Productive, None, Some(4.0), None),
            ("Job prep", Productive, None, Some(2.0), None),
            ("English", Productive, languages, Some(1.5), None),
            ("Japanese", Productive, languages, Some(1.0), None),
            ("Hindi", Productive, languages, Some(1.0), None),
            ("Games", Allowance, None, None, Some([60, 120, 0])),
            ("Entertainment", Passive, None, None, None),
            ("Finance", Passive, None, None, None),
        ]
    );
    assert!(config.categories.iter().all(|c| c.enabled));
}

#[test]
fn the_default_config_has_a_template_for_every_day_type() {
    let templates = Config::built_in().templates;
    assert!(!templates.workday.is_empty());
    assert!(!templates.weekend.is_empty());
    assert!(!templates.day_off.is_empty());
}

#[test]
fn every_default_category_has_a_colour_of_its_own() {
    let mut seen = HashSet::new();
    for category in Config::built_in().categories {
        let color = category.color.to_uppercase();
        let digits = color.strip_prefix('#').unwrap_or_default();
        assert!(
            digits.len() == 6 && digits.chars().all(|c| c.is_ascii_hexdigit()),
            "{color} is not #RRGGBB"
        );
        assert!(seen.insert(color.clone()), "{color} is used twice");
    }
}

#[test]
fn every_section_of_the_default_config_starts_with_a_comment() {
    let lines: Vec<&str> = DEFAULT_CONFIG_TOML.lines().collect();
    let mut seen = HashSet::new();
    for (index, line) in lines.iter().enumerate() {
        // Only the first of several entries like `[[category]]` needs one.
        if !line.starts_with('[') || !seen.insert(line) {
            continue;
        }
        let explained = lines[..index]
            .iter()
            .rev()
            .take_while(|above| above.starts_with('#'))
            .any(|above| above.contains(char::is_alphabetic));
        assert!(explained, "{line} on line {} has no comment", index + 1);
    }
    assert_eq!(seen.len(), 10, "{seen:?}");
}

#[test]
fn unknown_category_in_rule_reports_its_line() {
    let text = replace_once(BASE, r#"category = "Projects""#, r#"category = "Nope""#);
    let (line, message) = single_problem(&text);
    assert_eq!(line, Some(line_of(&text, r#"category = "Nope""#)));
    assert!(message.contains("Nope"), "{message}");
}

#[test]
fn unknown_category_in_priority_reports_its_line() {
    let text = replace_once(
        BASE,
        r#"default = ["Projects", "English"]"#,
        r#"default = ["Projects", "Englsh"]"#,
    );
    let (line, message) = single_problem(&text);
    assert_eq!(line, Some(line_of(&text, "Englsh")));
    assert!(message.contains("Englsh"), "{message}");
}

#[test]
fn unknown_category_in_template_slot_reports_its_line() {
    let text = replace_once(
        BASE,
        r#"slot = { prefer = "Projects" }"#,
        r#"slot = { prefer = "LeetCode" }"#,
    );
    let (line, message) = single_problem(&text);
    assert_eq!(line, Some(line_of(&text, r#"prefer = "LeetCode""#)));
    assert!(message.contains("LeetCode"), "{message}");
}

#[test]
fn unknown_group_in_template_slot_reports_its_line() {
    let text = replace_once(
        BASE,
        r#"prefer_group = "Languages""#,
        r#"prefer_group = "Sports""#,
    );
    let (line, message) = single_problem(&text);
    assert_eq!(line, Some(line_of(&text, "Sports")));
    assert!(message.contains("Sports"), "{message}");
}

#[test]
fn bad_hhmm_reports_its_line() {
    let text = replace_once(BASE, r#"bedtime = "23:30""#, r#"bedtime = "25:00""#);
    let (line, message) = single_problem(&text);
    assert_eq!(line, Some(line_of(&text, r#"bedtime = "25:00""#)));
    assert!(message.contains("25:00"), "{message}");
}

#[test]
fn hhmm_without_leading_zero_is_rejected() {
    let text = replace_once(BASE, r#"work_start = "11:00""#, r#"work_start = "9:00""#);
    let (line, _) = single_problem(&text);
    assert_eq!(line, Some(line_of(&text, r#"work_start = "9:00""#)));
}

#[test]
fn the_workday_ends_at_21_00_unless_the_config_says_otherwise() {
    // BASE is like a config file from before there was such a setting.
    let latest = |text: &str| {
        let config = Config::from_toml_str(text).unwrap();
        config.wfh.work_end_latest.to_string()
    };
    assert_eq!(latest(BASE), "21:00");
    assert_eq!(latest(DEFAULT_CONFIG_TOML), "21:00");
    let with = |time: &str| {
        let line = format!("[wfh]\nwork_end_latest = \"{time}\"");
        replace_once(BASE, "[wfh]", &line)
    };
    assert_eq!(latest(&with("22:30")), "22:30");
    let text = with("24:30");
    let (line, message) = single_problem(&text);
    assert_eq!(line, Some(line_of(&text, "24:30")));
    assert!(message.contains("24:30"), "{message}");
}

#[test]
fn by_default_the_end_of_the_workday_is_asked_for_every_hour_from_18_00() {
    let wfh = Config::built_in().wfh;
    assert_eq!(wfh.work_end_prompt.to_string(), "18:00");
    assert_eq!(wfh.work_end_reprompt_minutes, 60);
}

#[test]
fn overlapping_template_entries_report_the_later_entry() {
    let text = replace_once(
        BASE,
        "from = \"21:00\"\nuntil = \"22:00\"",
        "from = \"21:00\"\nuntil = \"22:30\"",
    );
    let (line, message) = single_problem(&text);
    assert_eq!(line, Some(line_of(&text, r#"from = "22:00""#)));
    assert!(message.contains("overlap"), "{message}");
}

#[test]
fn template_entry_that_ends_before_it_starts_is_rejected() {
    let text = replace_once(
        BASE,
        "from = \"21:00\"\nuntil = \"22:00\"",
        "from = \"21:00\"\nuntil = \"20:30\"",
    );
    let (line, _) = single_problem(&text);
    assert_eq!(line, Some(line_of(&text, r#"from = "21:00""#)));
}

#[test]
fn template_times_after_midnight_belong_to_the_same_day() {
    // 23:30–00:30 crosses midnight but stays before the 04:00 day boundary.
    let text = replace_once(
        BASE,
        "from = \"22:00\"\nslot = { prefer = \"Projects\" }",
        "from = \"23:30\"\nuntil = \"00:30\"\nslot = { prefer = \"Projects\" }",
    );
    Config::from_toml_str(&text).unwrap();
}

#[test]
fn template_entry_needs_exactly_one_kind() {
    let text = replace_once(
        BASE,
        r#"allowance = "Games""#,
        "allowance = \"Games\"\nfree = true",
    );
    let (line, message) = single_problem(&text);
    assert_eq!(line, Some(line_of(&text, r#"from = "21:00""#)));
    assert!(message.contains("exactly one"), "{message}");
}

// --- Tasks for any time of the day ---

/// BASE with a day off that has one entry with these lines.
fn with_day_off_entry(lines: &str) -> String {
    let entry = format!("[[template.day_off]]\n{lines}\n\n[[rule]]");
    replace_once(BASE, "[[rule]]", &entry)
}

#[test]
fn a_slot_can_have_a_length_instead_of_a_time() {
    Config::from_toml_str(&with_day_off_entry("minutes = 60\nslot = {}")).unwrap();
}

#[test]
fn a_task_for_any_time_can_stand_between_entries_with_times() {
    let text = with_day_off_entry(
        "from = \"14:00\"\nuntil = \"15:00\"\nslot = {}\n\n\
         [[template.day_off]]\nminutes = 60\nslot = {}\n\n\
         [[template.day_off]]\nfrom = \"15:00\"\nfree = true",
    );
    Config::from_toml_str(&text).unwrap();
}

#[test]
fn a_length_and_a_time_do_not_go_together() {
    for time in [r#"from = "14:00""#, r#"until = "15:00""#] {
        let text = with_day_off_entry(&format!("{time}\nminutes = 45\nslot = {{}}"));
        let (line, message) = single_problem(&text);
        assert_eq!(line, Some(line_of(&text, "minutes = 45")));
        assert!(message.contains("`from`"), "{message}");
    }
}

#[test]
fn only_a_slot_can_have_a_length() {
    let text = with_day_off_entry("minutes = 45\nfree = true");
    let (line, message) = single_problem(&text);
    assert_eq!(line, Some(line_of(&text, "minutes = 45")));
    assert!(message.contains("`slot`"), "{message}");
}

#[test]
fn a_task_of_no_length_or_longer_than_a_day_is_rejected() {
    for minutes in ["minutes = 0", "minutes = 1441"] {
        let text = with_day_off_entry(&format!("{minutes}\nslot = {{}}"));
        let (line, _) = single_problem(&text);
        assert_eq!(line, Some(line_of(&text, minutes)));
    }
}

// --- Files from before home and office days were one day type ---

/// BASE as it was written then: two templates, and four amounts for an allowance.
fn old_file() -> String {
    let text = replace_once(
        BASE,
        "{ workday = 60, weekend = 120 }",
        "{ wfh = 60, evening = 45, weekend = 120, day_off = 90 }",
    )
    .replace("[[template.workday]]", "[[template.evening]]");
    let wfh = "[[template.wfh]]\nfrom = \"11:00\"\nuntil = \"18:00\"\nwork = true\n\n[[rule]]";
    replace_once(&text, "[[rule]]", wfh)
}

#[test]
fn the_old_work_from_home_template_is_the_one_of_a_workday() {
    let config = Config::from_toml_str(&old_file()).unwrap();
    assert_eq!(config.templates.workday.len(), 1);
    assert!(config.templates.workday[0].get_ref().work);
    let games = config
        .categories
        .iter()
        .find(|c| c.name.as_ref() == "Games");
    let minutes = games.and_then(|c| c.daily_minutes.as_ref()).unwrap();
    assert_eq!(
        (minutes.workday, minutes.weekend, minutes.day_off),
        (60, 120, 90)
    );
}

#[test]
fn an_old_evening_template_counts_if_it_is_the_only_one() {
    let text = BASE.replace("[[template.workday]]", "[[template.evening]]");
    let config = Config::from_toml_str(&text).unwrap();
    assert_eq!(config.templates.workday.len(), 3);
}

#[test]
fn a_problem_in_an_old_template_reports_its_line() {
    let text = replace_once(&old_file(), "work = true", "slot = { prefer = \"Nope\" }");
    let (line, _) = single_problem(&text);
    assert_eq!(line, Some(line_of(&text, "Nope")));
}

#[test]
fn an_old_and_a_new_workday_template_are_too_many() {
    let both = "[[template.wfh]]\nfree = true\n\n[[rule]]";
    let (line, message) = single_problem(&replace_once(BASE, "[[rule]]", both));
    assert!(line.is_some());
    assert!(message.contains("workday"), "{message}");
}

#[test]
fn an_allowance_without_an_amount_for_a_day_off_has_none() {
    let config = Config::from_toml_str(BASE).unwrap();
    let games = config
        .categories
        .iter()
        .find(|c| c.name.as_ref() == "Games");
    let minutes = games.and_then(|c| c.daily_minutes.as_ref()).unwrap();
    assert_eq!(minutes.day_off, 0);
}

#[test]
fn rule_without_a_matcher_reports_its_line() {
    let text = replace_once(
        BASE,
        "category = \"Projects\"\nexe = [\"Code.exe\"]",
        "category = \"Projects\"",
    );
    let (line, message) = single_problem(&text);
    assert_eq!(line, Some(line_of(&text, r#"category = "Projects""#)));
    assert!(message.contains("matcher"), "{message}");
}

#[test]
fn duplicate_category_name_is_rejected() {
    let text = replace_once(
        BASE,
        "[priority]",
        "[[category]]\nname = \"Projects\"\nkind = \"passive\"\ncolor = \"#000000\"\n\n[priority]",
    );
    let (line, message) = single_problem(&text);
    let second = text
        .lines()
        .enumerate()
        .filter(|(_, l)| l.contains(r#"name = "Projects""#))
        .nth(1)
        .map(|(i, _)| i + 1);
    assert_eq!(line, second);
    assert!(message.contains("Projects"), "{message}");
}

#[test]
fn category_cannot_use_a_built_in_name() {
    let text = replace_once(BASE, r#"name = "English""#, r#"name = "Away""#);
    let err = Config::from_toml_str(&text).unwrap_err();
    let first = &err.problems[0];
    assert_eq!(first.line, Some(line_of(&text, r#"name = "Away""#)));
    assert!(first.message.contains("built-in"), "{}", first.message);
}

#[test]
fn every_problem_is_reported_at_once() {
    let text = replace_once(BASE, r#"category = "Projects""#, r#"category = "Nope""#);
    let text = replace_once(
        &text,
        r#"default = ["Projects", "English"]"#,
        r#"default = ["Projects", "Englsh"]"#,
    );
    let err = Config::from_toml_str(&text).unwrap_err();
    assert_eq!(err.problems.len(), 2, "{err}");
}

#[test]
fn toml_syntax_error_reports_its_line() {
    let text = replace_once(BASE, "block_step_minutes = 15", "block_step_minutes = ");
    let (line, _) = single_problem(&text);
    assert_eq!(line, Some(line_of(&text, "block_step_minutes =")));
}

#[test]
fn error_display_names_the_line() {
    let text = replace_once(BASE, r#"bedtime = "23:30""#, r#"bedtime = "25:00""#);
    let err = Config::from_toml_str(&text).unwrap_err();
    let shown = err.to_string();
    assert!(
        shown.contains(&format!("line {}", line_of(&text, "bedtime = "))),
        "{shown}"
    );
}

#[test]
fn the_planning_order_is_the_priority_list_without_what_is_never_planned() {
    // Games, Entertainment and Finance have no weekly target.
    assert_eq!(
        Config::built_in().planning_order(),
        [
            "Projects", "LeetCode", "Job prep", "English", "Japanese", "Hindi"
        ]
    );
}

#[test]
fn a_disabled_category_is_not_in_the_planning_order() {
    let text = replace_once(
        BASE,
        "weekly_target_hours = 1.5",
        "weekly_target_hours = 1.5\nenabled = false",
    );
    let config = Config::from_toml_str(&text).unwrap();
    assert_eq!(config.planning_order(), ["Projects"]);
}

#[test]
fn categories_missing_from_the_priority_list_are_planned_last() {
    for (priority, expected) in [
        (r#"["English"]"#, ["English", "Projects"]),
        ("[]", ["Projects", "English"]),
        (
            r#"["Games", "English", "Projects", "English"]"#,
            ["English", "Projects"],
        ),
    ] {
        let text = BASE.replace(r#"["Projects", "English"]"#, priority);
        let config = Config::from_toml_str(&text).unwrap();
        assert_eq!(config.planning_order(), expected, "{priority}");
    }
}
