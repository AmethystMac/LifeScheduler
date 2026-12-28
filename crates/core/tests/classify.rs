use lifescheduler_core::classify::{Classification, UNCATEGORIZED};
use lifescheduler_core::config::{Config, DEFAULT_CONFIG_TOML};

fn default_config() -> Config {
    Config::from_toml_str(DEFAULT_CONFIG_TOML).expect("the default config is valid")
}

/// The default config with extra rules added after the starter rules.
fn default_config_with(extra_rules: &str) -> Config {
    Config::from_toml_str(&format!("{DEFAULT_CONFIG_TOML}\n{extra_rules}"))
        .expect("the extra rules are valid")
}

fn classify<'a>(config: &'a Config, exe: Option<&str>, title: Option<&str>) -> Classification<'a> {
    config.classifier().classify(exe, title)
}

#[test]
fn leetcode_rule_beats_projects_for_firefox() {
    let config = default_config();
    // "Google Search" alone would be Projects; the LeetCode rule comes first.
    let got = classify(
        &config,
        Some("firefox.exe"),
        Some("LeetCode two sum - Google Search — Mozilla Firefox"),
    );
    assert_eq!(got.category, "LeetCode");
}

#[test]
fn firefox_search_page_is_projects() {
    let config = default_config();
    let got = classify(
        &config,
        Some("firefox.exe"),
        Some("rust borrow checker - Google Search — Mozilla Firefox"),
    );
    assert_eq!(got.category, "Projects");
    assert_eq!(got.rule, Some("Projects browser"));
}

#[test]
fn genshin_is_matched_by_title_when_the_exe_is_unknown() {
    let config = default_config();
    let got = classify(&config, None, Some("Genshin Impact"));
    assert_eq!(got.category, "Games");
    assert_eq!(got.rule, Some("Genshin by title"));
}

#[test]
fn a_video_about_genshin_is_entertainment() {
    let config = default_config();
    let got = classify(
        &config,
        Some("firefox.exe"),
        Some("Genshin Impact 6.0 trailer - YouTube — Mozilla Firefox"),
    );
    assert_eq!(got.category, "Entertainment");
}

#[test]
fn notion_and_advent_of_code_are_projects() {
    let config = default_config();
    let got = classify(&config, Some("Notion.exe"), Some("Reading list"));
    assert_eq!(got.category, "Projects");
    assert_eq!(got.rule, Some("Projects apps"));
    let got = classify(
        &config,
        Some("firefox.exe"),
        Some("Day 5 - Advent of Code 2026 — Mozilla Firefox"),
    );
    assert_eq!(got.category, "Projects");
    assert_eq!(got.rule, Some("Projects browser"));
}

#[test]
fn value_research_is_finance_also_when_searched_for() {
    let config = default_config();
    for title in [
        "Best index funds | Value Research — Mozilla Firefox",
        // "Google Search" alone would be Projects.
        "value research - Google Search — Mozilla Firefox",
    ] {
        let got = classify(&config, Some("firefox.exe"), Some(title));
        assert_eq!(got.category, "Finance", "{title}");
    }
}

#[test]
fn the_apps_own_window_is_uncategorized() {
    let config = default_config();
    let got = classify(&config, Some("lifescheduler.exe"), Some("LifeScheduler"));
    assert_eq!(got.category, UNCATEGORIZED);
}

#[test]
fn unmatched_firefox_is_uncategorized() {
    let config = default_config();
    let got = classify(
        &config,
        Some("firefox.exe"),
        Some("Weather forecast — Mozilla Firefox"),
    );
    assert_eq!(got.category, UNCATEGORIZED);
    assert_eq!(got.category, "Uncategorized");
    assert_eq!(got.rule, None);
}

#[test]
fn no_exe_and_no_title_is_uncategorized() {
    let config = default_config();
    let got = classify(&config, None, None);
    assert_eq!(got.category, UNCATEGORIZED);
    assert_eq!(got.rule, None);
}

#[test]
fn exe_matching_ignores_case() {
    let config = default_config();
    assert_eq!(
        classify(&config, Some("code.exe"), Some("main.rs")).category,
        "Projects"
    );
    assert_eq!(
        classify(&config, Some("CODE.EXE"), Some("main.rs")).category,
        "Projects"
    );
}

#[test]
fn title_matching_ignores_case() {
    let config = default_config();
    let got = classify(&config, Some("FIREFOX.EXE"), Some("leetcode problems"));
    assert_eq!(got.category, "LeetCode");
}

#[test]
fn exe_only_rule_matches_without_a_title() {
    let config = default_config();
    let got = classify(&config, Some("Spotify.exe"), None);
    assert_eq!(got.category, "Entertainment");
    assert_eq!(got.rule, Some("Entertainment apps"));
}

#[test]
fn rule_with_exe_and_title_needs_both() {
    let config = default_config();
    // The title says LeetCode, but the LeetCode rule is for Firefox only.
    let got = classify(&config, Some("Spotify.exe"), Some("LeetCode podcast"));
    assert_eq!(got.category, "Entertainment");
}

#[test]
fn title_rule_does_not_match_a_missing_title() {
    let config = default_config();
    let got = classify(&config, Some("firefox.exe"), None);
    assert_eq!(got.category, UNCATEGORIZED);
}

#[test]
fn unnamed_rule_is_labelled_by_its_position() {
    let config = default_config();
    // The LeetCode rule is the first rule in the default config and has no name.
    let got = classify(&config, Some("firefox.exe"), Some("LeetCode"));
    assert_eq!(got.rule, Some("rule 1"));
}

#[test]
fn regex_rule_matches_ignoring_case() {
    let config = default_config_with(
        r#"
[[rule]]
name = "Daily notes"
category = "Projects"
exe = ["Obsidian.exe"]
title_regex = '^day \d+ - notes$'
"#,
    );
    let got = classify(&config, Some("Obsidian.exe"), Some("Day 12 - Notes"));
    assert_eq!(got.category, "Projects");
    assert_eq!(got.rule, Some("Daily notes"));

    let got = classify(&config, Some("Obsidian.exe"), Some("Day twelve - Notes"));
    assert_eq!(got.category, UNCATEGORIZED);
}

#[test]
fn regex_rule_without_exe_matches_any_program() {
    let config = default_config_with(
        r#"
[[rule]]
category = "Japanese"
title_regex = 'anki|kanji'
"#,
    );
    let got = classify(&config, Some("anki.exe"), Some("Kanji deck - Anki"));
    assert_eq!(got.category, "Japanese");
}

#[test]
fn invalid_regex_is_a_config_error_with_its_line() {
    let text = format!(
        "{DEFAULT_CONFIG_TOML}\n[[rule]]\ncategory = \"Projects\"\ntitle_regex = '(unclosed'\n"
    );
    let err = Config::from_toml_str(&text).expect_err("a bad regex rejects the config");
    assert_eq!(err.problems.len(), 1, "{err}");
    let problem = &err.problems[0];
    let line = text.lines().position(|l| l.contains("(unclosed")).unwrap() + 1;
    assert_eq!(problem.line, Some(line));
    assert!(
        problem.message.contains("title_regex"),
        "{}",
        problem.message
    );
    assert!(!problem.message.contains('\n'), "{}", problem.message);
}

#[test]
fn bad_regex_is_reported_together_with_other_problems() {
    let text = format!(
        "{DEFAULT_CONFIG_TOML}\n[[rule]]\ncategory = \"Nope\"\ntitle_regex = '(unclosed'\n"
    );
    let err = Config::from_toml_str(&text).unwrap_err();
    assert_eq!(err.problems.len(), 2, "{err}");
}
