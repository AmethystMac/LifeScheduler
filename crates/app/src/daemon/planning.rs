//! Makes a plan from what is stored about the day and the week, and saves it.

use std::collections::HashMap;

use anyhow::Context as _;
use chrono::{NaiveDate, TimeZone};
use lifescheduler_core::config::Config;
use lifescheduler_core::planner::replan::{Today, plan_day, replan};
use lifescheduler_core::planner::template::allowance_starts;
use lifescheduler_core::planner::{Block, Plan, PlanReason};
use lifescheduler_core::targets::{daily_targets, week_start};
use lifescheduler_core::time::{ClockTime, local_clock_time, moment_in_day};
use lifescheduler_storage::{Db, StorageError, StoredBlock, StoredDay, StoredPlan};

/// Why and when something happened that needs a new plan, in UTC Unix seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Trigger {
    pub reason: PlanReason,
    pub at: i64,
}

/// Plans the started day `date` from the moment of `trigger` on and saves that as a new version,
/// which is returned with the plan. `None` if it is too late to change the plan. All tracked time
/// must be stored before.
pub fn make_plan<Tz: TimeZone>(
    db: &mut Db,
    config: &Config,
    tz: &Tz,
    date: NaiveDate,
    trigger: Trigger,
) -> anyhow::Result<Option<(u32, Plan)>> {
    let day = db
        .day_on(date)
        .context("reading the day")?
        .context("the day is not started")?;
    let previous = db.latest_plan(date).context("reading the last plan")?;
    let done_before_today = done_before(db, config, date).context("adding up the week")?;
    let done_today = totals(db, date).context("adding up the day")?;
    let allowance_used = allowance_used(db, config, tz, date, &day, trigger.at)
        .context("adding up the allowances")?;
    let now = local_clock_time(trigger.at, tz).context("the time is out of range")?;

    let today = Today {
        config,
        day_type: day.day_type,
        work_ended: day.work_ended_at.is_some(),
        targets: &daily_targets(config, date, day.day_type, &done_before_today),
        done_today: &done_today,
        allowance_used: &allowance_used,
        order: day.priority.as_deref().unwrap_or_default(),
    };
    let plan = match previous {
        None => plan_day(&today, now),
        Some(previous) => {
            let previous = from_stored(previous, tz).context("reading the last plan")?;
            match replan(&today, now, &previous, trigger.reason) {
                Some(plan) => plan,
                None => return Ok(None),
            }
        }
    };

    let moment = |time: ClockTime| {
        moment_in_day(date, time, tz, config.settings.day_boundary)
            .context("a time of the plan is out of range")
    };
    let blocks = plan
        .blocks
        .iter()
        .map(|block| {
            Ok(StoredBlock {
                start_at: moment(block.from)?,
                end_at: moment(block.until)?,
                kind: block.kind.clone(),
                notified_at: None,
            })
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    let version = db
        .save_plan(date, trigger.at, trigger.reason, &blocks, &plan.anytime)
        .context("saving the plan")?;
    Ok(Some((version, plan)))
}

fn from_stored<Tz: TimeZone>(plan: StoredPlan, tz: &Tz) -> anyhow::Result<Plan> {
    let time = |at| local_clock_time(at, tz).context("a stored time is out of range");
    let blocks = plan
        .blocks
        .into_iter()
        .map(|block| {
            Ok(Block {
                from: time(block.start_at)?,
                until: time(block.end_at)?,
                kind: block.kind,
            })
        })
        .collect::<anyhow::Result<_>>()?;
    Ok(Plan {
        blocks,
        anytime: plan.anytime,
    })
}

/// Seconds per category on a logical date.
fn totals(db: &Db, date: NaiveDate) -> Result<HashMap<String, i64>, StorageError> {
    let totals = db.category_totals(date)?;
    Ok(totals
        .into_iter()
        .map(|t| (t.category, t.seconds))
        .collect())
}

/// Seconds per category from the start of the week up to the day before `date`.
fn done_before(
    db: &Db,
    config: &Config,
    date: NaiveDate,
) -> Result<HashMap<String, i64>, StorageError> {
    let mut done = HashMap::new();
    let first_day = week_start(date, config.settings.week_starts_on);
    for day in first_day.iter_days().take_while(|&day| day < date) {
        for (category, seconds) in totals(db, day)? {
            *done.entry(category).or_default() += seconds;
        }
    }
    Ok(done)
}

/// Seconds per allowance category between the time of the day it is meant for and `until`. What
/// was spent earlier doesn't count.
fn allowance_used<Tz: TimeZone>(
    db: &Db,
    config: &Config,
    tz: &Tz,
    date: NaiveDate,
    day: &StoredDay,
    until: i64,
) -> anyhow::Result<HashMap<String, i64>> {
    let spans = db.spans_on(date)?;
    allowance_starts(config, day.day_type)
        .into_iter()
        .map(|(category, from)| {
            let from = moment_in_day(date, from, tz, config.settings.day_boundary)
                .context("the time of an allowance is out of range")?;
            let used = spans
                .iter()
                .filter(|span| span.category == category)
                .map(|span| (span.end_at.min(until) - span.start_at.max(from)).max(0))
                .sum();
            Ok((category, used))
        })
        .collect()
}
