use lifescheduler_core::config::{Config, DEFAULT_CONFIG_TOML};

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
daily_minutes = { wfh = 60, evening = 60, weekend = 120, day_off = 120 }
color = "#E15759"

[priority]
default = ["Projects", "English"]

[[template.evening]]
until = "19:00"
slot = { prefer_group = "Languages" }

[[template.evening]]
from = "21:00"
until = "22:00"
allowance = "Games"

[[template.evening]]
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

#[test]
fn default_config_parses_and_validates() {
    let config = Config::from_toml_str(DEFAULT_CONFIG_TOML).unwrap();
    for name in [
        "Projects",
        "LeetCode",
        "Job prep",
        "English",
        "Japanese",
        "Hindi",
        "German",
        "Games",
        "Entertainment",
    ] {
        assert!(
            config.categories.iter().any(|c| c.name.as_ref() == name),
            "missing category {name}"
        );
    }
    let german = config
        .categories
        .iter()
        .find(|c| c.name.as_ref() == "German")
        .unwrap();
    assert!(!german.enabled, "German is disabled by default");
    assert!(!config.templates.evening.is_empty());
    assert!(!config.templates.wfh.is_empty());
    assert!(!config.templates.weekend.is_empty());
    assert!(!config.templates.day_off.is_empty());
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
    // German is disabled; Games and Entertainment have no weekly target.
    assert_eq!(
        Config::built_in().planning_order(),
        [
            "Projects", "LeetCode", "Job prep", "English", "Japanese", "Hindi"
        ]
    );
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
