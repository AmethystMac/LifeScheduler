//! Maps a window (program name and title) to a category using the config's rules.
//!
//! The rules are prepared once when the config loads (lowercased text, compiled regexes), so
//! classifying a sample is only string comparisons.

use regex::{Regex, RegexBuilder};

use crate::config::Rule;

/// The category for windows that match no rule.
pub const UNCATEGORIZED: &str = "Uncategorized";

/// The rules of one config, ready to match samples against.
#[derive(Debug, Clone, Default)]
pub struct Classifier {
    rules: Vec<PreparedRule>,
}

/// The category a window belongs to and the rule that decided it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Classification<'a> {
    pub category: &'a str,
    /// The rule's `name`, or `rule N` (its position in the file) when it has none.
    /// `None` when no rule matched.
    pub rule: Option<&'a str>,
}

#[derive(Debug, Clone)]
struct PreparedRule {
    label: String,
    category: String,
    /// Lowercased program names; empty means any program.
    exe: Vec<String>,
    /// Lowercased title fragments; empty means no `title_contains` check.
    title_contains: Vec<String>,
    title_regex: Option<Regex>,
}

/// A `title_regex` that didn't compile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BadRegex {
    /// Byte offset of the pattern in the TOML text.
    pub offset: usize,
    pub message: String,
}

impl Classifier {
    /// Prepares `rules` in order. Reports every regex that doesn't compile.
    pub(crate) fn from_rules(rules: &[Rule]) -> Result<Self, Vec<BadRegex>> {
        let mut prepared = Vec::with_capacity(rules.len());
        let mut bad = Vec::new();
        for (index, rule) in rules.iter().enumerate() {
            let title_regex = match &rule.title_regex {
                None => None,
                Some(pattern) => match RegexBuilder::new(pattern.get_ref())
                    .case_insensitive(true)
                    .build()
                {
                    Ok(regex) => Some(regex),
                    Err(err) => {
                        bad.push(BadRegex {
                            offset: pattern.span().start,
                            message: format!(
                                "invalid title_regex {:?}: {}",
                                pattern.get_ref(),
                                short_regex_error(&err)
                            ),
                        });
                        None
                    }
                },
            };
            prepared.push(PreparedRule {
                label: rule
                    .name
                    .clone()
                    .unwrap_or_else(|| format!("rule {}", index + 1)),
                category: rule.category.get_ref().clone(),
                exe: rule.exe.iter().map(|e| e.to_lowercase()).collect(),
                title_contains: rule
                    .title_contains
                    .iter()
                    .map(|t| t.to_lowercase())
                    .collect(),
                title_regex,
            });
        }
        if bad.is_empty() {
            Ok(Self { rules: prepared })
        } else {
            Err(bad)
        }
    }

    /// The first rule that matches wins; no match means [`UNCATEGORIZED`]. Matching ignores
    /// case. `None` for `exe` or `title` means it couldn't be read, and never matches a rule
    /// that checks it.
    pub fn classify(&self, exe: Option<&str>, title: Option<&str>) -> Classification<'_> {
        let exe = exe.map(str::to_lowercase);
        let title_lower = title.map(str::to_lowercase);
        self.rules
            .iter()
            .find(|rule| rule.matches(exe.as_deref(), title, title_lower.as_deref()))
            .map_or(
                Classification {
                    category: UNCATEGORIZED,
                    rule: None,
                },
                |rule| Classification {
                    category: &rule.category,
                    rule: Some(&rule.label),
                },
            )
    }
}

impl PreparedRule {
    /// Every matcher the rule has must match; within a list, any entry is enough.
    fn matches(&self, exe: Option<&str>, title: Option<&str>, title_lower: Option<&str>) -> bool {
        let exe_ok =
            self.exe.is_empty() || exe.is_some_and(|exe| self.exe.iter().any(|e| e == exe));
        let contains_ok = self.title_contains.is_empty()
            || title_lower.is_some_and(|t| self.title_contains.iter().any(|part| t.contains(part)));
        let regex_ok = self
            .title_regex
            .as_ref()
            .is_none_or(|regex| title.is_some_and(|t| regex.is_match(t)));
        exe_ok && contains_ok && regex_ok
    }
}

/// The regex crate's syntax errors span several lines (pattern, caret, message); config
/// problems are one line each, so keep only the message.
fn short_regex_error(err: &regex::Error) -> String {
    let text = err.to_string();
    text.lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .map(|line| line.trim().trim_start_matches("error: ").to_string())
        .unwrap_or(text)
}
