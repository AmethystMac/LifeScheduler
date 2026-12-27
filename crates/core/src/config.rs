//! The user's TOML config: typed structs, parsing and validation.
//!
//! Every problem is reported with the TOML line it comes from, so a hand-edited file is easy
//! to fix. Validation collects all problems instead of stopping at the first one.

use std::collections::{BTreeMap, HashSet};
use std::fmt;

use serde::Deserialize;
use serde::de::IgnoredAny;
use toml::Spanned;

use crate::classify::Classifier;
use crate::time::ClockTime;

/// The config written on first run and used whenever the user's file is invalid.
pub const DEFAULT_CONFIG_TOML: &str = include_str!("../../../config/default-config.toml");

const MINUTES_PER_DAY: u32 = 24 * 60;

/// Category names the app assigns itself; config categories can't reuse them.
pub const BUILT_IN_CATEGORIES: [&str; 4] = ["Work", "Away", "Uncategorized", "Device off"];

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub settings: Settings,
    #[serde(default)]
    pub fixed: BTreeMap<String, FixedBlock>,
    pub wfh: WfhSettings,
    pub work_mode: WorkModeSettings,
    #[serde(rename = "category", default)]
    pub categories: Vec<Category>,
    pub priority: Priority,
    #[serde(rename = "template", default)]
    pub templates: Templates,
    #[serde(rename = "rule", default)]
    pub rules: Vec<Rule>,
    /// `rules` prepared once at load: text lowercased, regexes compiled.
    #[serde(skip)]
    classifier: Classifier,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub sample_interval_seconds: u32,
    pub idle_threshold_minutes: u32,
    pub day_boundary: ClockTime,
    pub week_starts_on: Weekday,
    pub bedtime: ClockTime,
    pub bedtime_final_nudge: ClockTime,
    pub block_step_minutes: u32,
    pub block_max_minutes: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum Weekday {
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

/// A block at the same time every day, such as a meal.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FixedBlock {
    pub start: ClockTime,
    pub end: ClockTime,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WfhSettings {
    pub work_start: ClockTime,
    pub work_end_prompt: ClockTime,
    pub work_end_reprompt_minutes: u32,
    /// The workday ends by itself at this time if the user hasn't ended it.
    #[serde(default = "default_work_end_latest")]
    pub work_end_latest: ClockTime,
}

/// For config files written before there was such a setting.
fn default_work_end_latest() -> ClockTime {
    ClockTime::parse("21:00").expect("the constant is a valid HH:MM")
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkModeSettings {
    pub still_working_reminder_minutes: u32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Category {
    pub name: Spanned<String>,
    pub kind: CategoryKind,
    pub group: Option<String>,
    pub weekly_target_hours: Option<f64>,
    pub daily_minutes: Option<AllowanceMinutes>,
    pub color: String,
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
}

fn enabled_by_default() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CategoryKind {
    /// Counts toward weekly targets and gets planned.
    Productive,
    /// A daily allowance (e.g. Games), planned but never a target.
    Allowance,
    /// Tracked only, never planned (e.g. Entertainment).
    Passive,
}

/// Allowance minutes per day type.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AllowanceMinutes {
    /// Called `wfh` in older config files.
    #[serde(alias = "wfh")]
    pub workday: u32,
    /// Only in older config files. Its time is part of a workday now.
    #[serde(default, rename = "evening")]
    _evening: Option<IgnoredAny>,
    pub weekend: u32,
    #[serde(default)]
    pub day_off: u32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Priority {
    /// Category names, highest priority first.
    pub default: Vec<Spanned<String>>,
}

/// One template per day type: the shape of the ideal day.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Templates {
    /// Called `wfh` in older config files.
    #[serde(default, alias = "wfh")]
    pub workday: Vec<Spanned<TemplateEntry>>,
    /// Only in older config files: a workday without the hours before the end of work. It counts
    /// if there is no other template for a workday.
    #[serde(default)]
    evening: Vec<Spanned<TemplateEntry>>,
    #[serde(default)]
    pub weekend: Vec<Spanned<TemplateEntry>>,
    #[serde(default)]
    pub day_off: Vec<Spanned<TemplateEntry>>,
}

impl Templates {
    fn by_day_type(&self) -> [(&'static str, &[Spanned<TemplateEntry>]); 3] {
        [
            ("workday", &self.workday),
            ("weekend", &self.weekend),
            ("day_off", &self.day_off),
        ]
    }
}

/// A time range in a template. A missing `from` means "from the start of the day"; a missing
/// `until` means "until bedtime". Exactly one of `slot`, `allowance`, `free` or `work` is set.
///
/// With `minutes` it is not a time range but a slot of that length for any time of the day.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TemplateEntry {
    pub from: Option<Spanned<ClockTime>>,
    pub until: Option<Spanned<ClockTime>>,
    pub minutes: Option<Spanned<u32>>,
    pub slot: Option<Slot>,
    pub allowance: Option<Spanned<String>>,
    #[serde(default)]
    pub free: bool,
    #[serde(default)]
    pub work: bool,
}

/// A flexible block the planner fills. With neither field set, it's filled by priority.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Slot {
    pub prefer: Option<Spanned<String>>,
    pub prefer_group: Option<Spanned<String>>,
}

/// Maps a window to a category. Rules are tried in order; the first match wins.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub name: Option<String>,
    pub category: Spanned<String>,
    #[serde(default)]
    pub exe: Vec<String>,
    #[serde(default)]
    pub title_contains: Vec<String>,
    pub title_regex: Option<Spanned<String>>,
}

/// One thing wrong with a config file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// 1-based line in the TOML file, when known.
    pub line: Option<usize>,
    pub message: String,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(line) => write!(f, "line {line}: {}", self.message),
            None => f.write_str(&self.message),
        }
    }
}

/// Why a config was rejected: every problem found, in file order.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{}", join_problems(.problems))]
pub struct ConfigError {
    pub problems: Vec<Problem>,
}

fn join_problems(problems: &[Problem]) -> String {
    problems
        .iter()
        .map(Problem::to_string)
        .collect::<Vec<_>>()
        .join("\n")
}

impl Config {
    /// Parses and validates a TOML config.
    pub fn from_toml_str(text: &str) -> Result<Self, ConfigError> {
        let mut config: Config = toml::from_str(text).map_err(|e| ConfigError {
            problems: vec![Problem {
                line: e.span().map(|span| line_at(text, span.start)),
                message: e.message().trim().to_string(),
            }],
        })?;
        let evening = std::mem::take(&mut config.templates.evening);
        if config.templates.workday.is_empty() {
            config.templates.workday = evening;
        }
        let mut problems = Validator {
            text,
            problems: Vec::new(),
        }
        .run(&config);
        match Classifier::from_rules(&config.rules) {
            Ok(classifier) => config.classifier = classifier,
            Err(bad) => problems.extend(bad.into_iter().map(|b| Problem {
                line: Some(line_at(text, b.offset)),
                message: b.message,
            })),
        }
        if problems.is_empty() {
            Ok(config)
        } else {
            problems.sort_by_key(|p| p.line);
            Err(ConfigError { problems })
        }
    }

    /// The rules, ready to classify samples.
    pub fn classifier(&self) -> &Classifier {
        &self.classifier
    }

    /// The categories that get planned, highest priority first: the enabled productive ones in the
    /// order of the priority list, then those the list leaves out.
    pub fn planning_order(&self) -> Vec<&str> {
        let planned = || {
            self.categories
                .iter()
                .filter(|c| c.enabled && c.kind == CategoryKind::Productive)
                .map(|c| c.name.get_ref().as_str())
        };
        let listed = self.priority.default.iter().map(|n| n.get_ref().as_str());
        let mut order = Vec::new();
        for name in listed
            .filter(|&name| planned().any(|p| p == name))
            .chain(planned())
        {
            if !order.contains(&name) {
                order.push(name);
            }
        }
        order
    }

    /// The built-in default config.
    pub fn built_in() -> Self {
        Self::from_toml_str(DEFAULT_CONFIG_TOML)
            .expect("the built-in default config is valid (checked by a test)")
    }
}

/// 1-based line number of byte `offset` in `text`.
fn line_at(text: &str, offset: usize) -> usize {
    let end = offset.min(text.len());
    text.as_bytes()[..end]
        .iter()
        .filter(|&&b| b == b'\n')
        .count()
        + 1
}

struct Validator<'a> {
    text: &'a str,
    problems: Vec<Problem>,
}

impl Validator<'_> {
    fn run(mut self, config: &Config) -> Vec<Problem> {
        let names = self.check_categories(&config.categories);
        let groups: HashSet<&str> = config
            .categories
            .iter()
            .filter_map(|c| c.group.as_deref())
            .collect();

        for rule in &config.rules {
            self.check_known(&names, &rule.category, "rule");
            if rule.exe.is_empty() && rule.title_contains.is_empty() && rule.title_regex.is_none() {
                self.report(
                    rule.category.span().start,
                    format!(
                        "rule for {:?} has no matcher: add `exe`, `title_contains` or `title_regex`",
                        rule.category.get_ref()
                    ),
                );
            }
        }

        for name in &config.priority.default {
            self.check_known(&names, name, "priority list");
        }

        let boundary = config.settings.day_boundary;
        let bedtime = config.settings.bedtime.minutes_into_day(boundary);
        for (day_type, entries) in config.templates.by_day_type() {
            let mut previous_end: Option<u16> = None;
            for entry in entries {
                let at = entry_offset(entry);
                self.check_entry_refs(&names, &groups, entry.get_ref(), day_type, at);
                if let Some(minutes) = &entry.get_ref().minutes {
                    self.check_anytime(entry.get_ref(), minutes, day_type);
                    continue;
                }

                let start = entry
                    .get_ref()
                    .from
                    .as_ref()
                    .map_or(0, |t| t.get_ref().minutes_into_day(boundary));
                let end = entry
                    .get_ref()
                    .until
                    .as_ref()
                    .map_or(bedtime, |t| t.get_ref().minutes_into_day(boundary));
                if end <= start {
                    self.report(
                        at,
                        format!("{day_type} template entry ends before it starts"),
                    );
                } else if let Some(previous_end) = previous_end.filter(|&p| start < p) {
                    let ends = ClockTime::from_minutes_into_day(previous_end, boundary);
                    self.report(
                        at,
                        format!(
                            "{day_type} template entry overlaps the previous entry, which ends at {ends}"
                        ),
                    );
                }
                previous_end = Some(previous_end.map_or(end, |p| p.max(end)));
            }
        }

        self.problems
    }

    /// Checks category names and returns the set of all of them.
    fn check_categories<'c>(&mut self, categories: &'c [Category]) -> HashSet<&'c str> {
        let mut names = HashSet::new();
        for category in categories {
            let name = category.name.get_ref().as_str();
            if BUILT_IN_CATEGORIES
                .iter()
                .any(|b| b.eq_ignore_ascii_case(name))
            {
                self.report(
                    category.name.span().start,
                    format!("{name:?} is a built-in category name; pick another"),
                );
            }
            if !names.insert(name) {
                self.report(
                    category.name.span().start,
                    format!("category {name:?} is defined twice"),
                );
            }
        }
        names
    }

    fn check_entry_refs(
        &mut self,
        names: &HashSet<&str>,
        groups: &HashSet<&str>,
        entry: &TemplateEntry,
        day_type: &str,
        at: usize,
    ) {
        let kinds = [
            entry.slot.is_some(),
            entry.allowance.is_some(),
            entry.free,
            entry.work,
        ];
        if kinds.iter().filter(|&&set| set).count() != 1 {
            self.report(
                at,
                format!(
                    "{day_type} template entry needs exactly one of `slot`, `allowance`, `free = true` or `work = true`"
                ),
            );
        }
        if let Some(slot) = &entry.slot {
            if let Some(prefer) = &slot.prefer {
                self.check_known(names, prefer, "template slot");
            }
            if let Some(group) = &slot.prefer_group
                && !groups.contains(group.get_ref().as_str())
            {
                self.report(
                    group.span().start,
                    format!(
                        "template slot prefers group {:?}, but no category has that group",
                        group.get_ref()
                    ),
                );
            }
        }
        if let Some(allowance) = &entry.allowance {
            self.check_known(names, allowance, "template allowance");
        }
    }

    /// Checks an entry that has a length instead of a time.
    fn check_anytime(&mut self, entry: &TemplateEntry, minutes: &Spanned<u32>, day_type: &str) {
        let problem = if entry.from.is_some() || entry.until.is_some() {
            "has `minutes`, so it can't have `from` or `until`"
        } else if entry.slot.is_none() {
            "has `minutes`, which only works with `slot`"
        } else if !(1..=MINUTES_PER_DAY).contains(minutes.get_ref()) {
            "needs `minutes` from 1 to 1440"
        } else {
            return;
        };
        self.report(
            minutes.span().start,
            format!("{day_type} template entry {problem}"),
        );
    }

    fn check_known(&mut self, names: &HashSet<&str>, name: &Spanned<String>, place: &str) {
        if !names.contains(name.get_ref().as_str()) {
            self.report(
                name.span().start,
                format!("{place} uses unknown category {:?}", name.get_ref()),
            );
        }
    }

    fn report(&mut self, offset: usize, message: String) {
        self.problems.push(Problem {
            line: Some(line_at(self.text, offset)),
            message,
        });
    }
}

/// Where to point at a template entry: its `from`, else its `until`, else the entry itself.
fn entry_offset(entry: &Spanned<TemplateEntry>) -> usize {
    let inner = entry.get_ref();
    inner
        .from
        .as_ref()
        .or(inner.until.as_ref())
        .map_or(entry.span().start, |t| t.span().start)
}
