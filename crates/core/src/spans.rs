//! Joins samples into spans: stretches of time during which nothing changed.
//!
//! From the first sample to the last, every second is in exactly one span:
//! - a span grows while samples look the same, and ends when one looks different;
//! - time without samples (PC asleep or off, app not running) becomes a Device off span;
//! - a span that runs past the day boundary is cut there, so each belongs to one logical date.

use chrono::{NaiveDate, TimeZone};

use crate::activity::{Activity, ActivityState, Sample};
use crate::classify::{Classifier, UNCATEGORIZED};
use crate::time::{ClockTime, logical_date, logical_day_start};

/// Built-in category for time without samples.
pub const DEVICE_OFF: &str = "Device off";

/// A stretch of time counted as one thing: `start_at` up to, not including, `end_at`, both in
/// UTC Unix seconds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub logical_date: NaiveDate,
    pub start_at: i64,
    pub end_at: i64,
    pub state: ActivityState,
    pub category: String,
    /// `None` when the window says nothing about the time: Away, Work Mode, Device off or locked.
    pub exe: Option<String>,
    /// `None` in the same cases as `exe`.
    pub title: Option<String>,
    /// The rule that picked the category, when one did.
    pub rule: Option<String>,
}

impl Span {
    /// Looks an Uncategorized span up again in `rules`. Returns whether that changed it. Spans
    /// that already have a category are left alone, so editing the rules never rewrites history.
    pub fn reclassify(&mut self, rules: &Classifier) -> bool {
        if self.category != UNCATEGORIZED {
            return false;
        }
        let found = rules.classify(self.exe.as_deref(), self.title.as_deref());
        if found.category == self.category && found.rule == self.rule.as_deref() {
            return false;
        }
        self.category = found.category.to_string();
        self.rule = found.rule.map(str::to_string);
        true
    }
}

/// Builds spans from samples pushed in time order.
#[derive(Debug)]
pub struct SpanBuilder<Tz: TimeZone> {
    tz: Tz,
    day_boundary: ClockTime,
    max_gap: i64,
    /// The span still growing; it ends at the last sample. `None` until the first sample.
    open: Option<Span>,
}

impl<Tz: TimeZone> SpanBuilder<Tz> {
    /// Samples are expected every `sample_interval_seconds`; more than twice that without one
    /// counts as Device off.
    pub fn new(tz: Tz, sample_interval_seconds: u32, day_boundary: ClockTime) -> Self {
        Self {
            tz,
            day_boundary,
            max_gap: max_gap(sample_interval_seconds),
            open: None,
        }
    }

    /// Makes the time from `end_at`, where an earlier run stopped, until the first sample count
    /// as Device off. Call it before the first sample.
    pub fn continuing_from(mut self, end_at: i64) -> Self {
        self.open = logical_date(end_at, &self.tz, self.day_boundary)
            .map(|date| Look::DEVICE_OFF.span_starting(end_at, date));
        self
    }

    /// Switches to new settings from the last sample on. Moving the day boundary closes the span
    /// still growing, which is returned, and carries on with an equal one.
    pub fn reconfigure(
        &mut self,
        sample_interval_seconds: u32,
        day_boundary: ClockTime,
    ) -> Option<Span> {
        self.max_gap = max_gap(sample_interval_seconds);
        if day_boundary == self.day_boundary {
            return None;
        }
        self.day_boundary = day_boundary;
        // The span may have started before its day does under the new boundary. Splitting it there
        // would reach back into time that is already counted, so start a new one instead.
        let closed = self.open.take()?;
        self.open = logical_date(closed.end_at, &self.tz, day_boundary).map(|date| Span {
            logical_date: date,
            start_at: closed.end_at,
            ..closed.clone()
        });
        Some(closed).filter(has_length)
    }

    /// Looks the span still growing up again in `rules`, like [`Span::reclassify`].
    pub fn reclassify_open(&mut self, rules: &Classifier) {
        if let Some(open) = &mut self.open {
            open.reclassify(rules);
        }
    }

    /// Adds a sample and its verdict, and returns the spans this closed, oldest first. A sample
    /// that isn't newer than the last one (the clock was set back) is ignored.
    pub fn push(&mut self, sample: &Sample, activity: &Activity<'_>) -> Vec<Span> {
        let mut closed = Vec::new();
        let at = sample.at;
        let look = Look::new(sample, activity);

        let Some(mut open) = self.open.take() else {
            self.open = logical_date(at, &self.tz, self.day_boundary)
                .map(|date| look.span_starting(at, date));
            return closed;
        };

        if at > open.end_at {
            if at - open.end_at > self.max_gap {
                open = replace(open, &Look::DEVICE_OFF, &mut closed);
                self.extend(&mut open, at, &mut closed);
                open = replace(open, &look, &mut closed);
            } else if !look.matches(&open) {
                // The time until the idle threshold was reached was counted as active, so give
                // it back. A span that wasn't active was already right until now: a film that
                // ends must not become Away from its start.
                let change = match activity.since {
                    Some(since) if open.state == ActivityState::Active => {
                        since.clamp(open.start_at, at)
                    }
                    _ => at,
                };
                if change < open.end_at {
                    open.end_at = change;
                } else {
                    self.extend(&mut open, change, &mut closed);
                }
                open = replace(open, &look, &mut closed);
            }
            self.extend(&mut open, at, &mut closed);
        }

        self.open = Some(open);
        closed
    }

    /// The span still growing, up to the last sample; `None` while it has no length yet. Until it
    /// closes, anything but its start can still change: idle time is only noticed afterwards.
    pub fn open(&self) -> Option<&Span> {
        self.open.as_ref().filter(|span| has_length(span))
    }

    /// Ends the span still growing at the last sample.
    pub fn finish(self) -> Option<Span> {
        self.open.filter(has_length)
    }

    /// Grows `span` to end at `to`, closing a part at every day boundary on the way.
    fn extend(&self, span: &mut Span, to: i64, closed: &mut Vec<Span>) {
        while let Some((date, start)) = self.next_day(span.logical_date)
            && start <= to
        {
            span.end_at = start;
            if has_length(span) {
                closed.push(span.clone());
            }
            span.logical_date = date;
            span.start_at = start;
        }
        span.end_at = to;
    }

    fn next_day(&self, date: NaiveDate) -> Option<(NaiveDate, i64)> {
        let next = date.succ_opt()?;
        let start = logical_day_start(next, &self.tz, self.day_boundary)?;
        Some((next, start))
    }
}

/// The longest time between two samples that still counts as uninterrupted.
fn max_gap(sample_interval_seconds: u32) -> i64 {
    2 * i64::from(sample_interval_seconds)
}

/// Closes `span` where it ends and starts a new one there that looks like `look`.
fn replace(span: Span, look: &Look<'_>, closed: &mut Vec<Span>) -> Span {
    let next = look.span_starting(span.end_at, span.logical_date);
    if has_length(&span) {
        closed.push(span);
    }
    next
}

fn has_length(span: &Span) -> bool {
    span.start_at < span.end_at
}

/// What two samples must have in common to be in the same span.
struct Look<'a> {
    state: ActivityState,
    category: &'a str,
    exe: Option<&'a str>,
    title: Option<&'a str>,
    rule: Option<&'a str>,
}

impl<'a> Look<'a> {
    const DEVICE_OFF: Look<'static> = Look {
        state: ActivityState::DeviceOff,
        category: DEVICE_OFF,
        exe: None,
        title: None,
        rule: None,
    };

    fn new(sample: &'a Sample, activity: &'a Activity<'_>) -> Self {
        let window_counts = match activity.state {
            ActivityState::Active | ActivityState::IdleCounted => !sample.locked,
            ActivityState::Away | ActivityState::WorkMode | ActivityState::DeviceOff => false,
        };
        let from_window = |text: &'a Option<String>| text.as_deref().filter(|_| window_counts);
        Self {
            state: activity.state,
            category: activity.category,
            exe: from_window(&sample.exe),
            title: from_window(&sample.title),
            rule: activity.rule,
        }
    }

    fn matches(&self, span: &Span) -> bool {
        self.state == span.state
            && self.category == span.category
            && self.exe == span.exe.as_deref()
            && self.title == span.title.as_deref()
            && self.rule == span.rule.as_deref()
    }

    fn span_starting(&self, at: i64, logical_date: NaiveDate) -> Span {
        Span {
            logical_date,
            start_at: at,
            end_at: at,
            state: self.state,
            category: self.category.to_string(),
            exe: self.exe.map(str::to_string),
            title: self.title.map(str::to_string),
            rule: self.rule.map(str::to_string),
        }
    }
}
