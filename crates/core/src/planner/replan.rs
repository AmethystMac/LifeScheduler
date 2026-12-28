//! Plans a day when it starts, and the rest of it again when something got in the way.

use std::collections::HashMap;

use crate::config::{Config, Settings};
use crate::day::DayType;
use crate::planner::fill::{Overtime, fill_slots, fill_with_overtime};
use crate::planner::template::{Skeleton, day_skeleton, rest_of_day};
use crate::planner::{
    AnytimeBlock, Block, BlockKind, Plan, PlanReason, longest_task, step_at_or_after,
};
use crate::targets::{DailyTarget, usual_day};
use crate::time::ClockTime;

const SECONDS_PER_MINUTE: i64 = 60;

/// What is known about the day to plan. Done and used times are in seconds.
#[derive(Debug, Clone, Copy)]
pub struct Today<'a> {
    pub config: &'a Config,
    pub day_type: DayType,
    /// Workdays only: whether work is over.
    pub work_ended: bool,
    pub targets: &'a [DailyTarget],
    /// Per category, since the day began.
    pub done_today: &'a HashMap<String, i64>,
    /// Per allowance category, since its time of the day began (see
    /// [`allowance_starts`](crate::planner::template::allowance_starts)).
    pub allowance_used: &'a HashMap<String, i64>,
    /// The user's own order of the categories for the day, highest priority first.
    pub order: &'a [String],
}

impl PlanReason {
    /// Whether the user was in the middle of the running block, so that it should go on. After
    /// work or a meeting they weren't.
    fn keeps_running_block(self) -> bool {
        match self {
            Self::ConfigReload | Self::Manual => true,
            Self::DayStart | Self::WorkModeOff | Self::WorkEnd => false,
        }
    }
}

/// The first plan of a day that starts at `start`. It never goes past bedtime.
pub fn plan_day(today: &Today, start: ClockTime) -> Plan {
    fill_slots(
        today.config,
        &day_skeleton(today.config, today.day_type, start, today.work_ended),
        today.targets,
        today.done_today,
        today.order,
    )
}

/// The plan for the day from `now` on, after what is already past in `previous`. `None` if it is
/// too late to change anything.
///
/// Allowances get what is left of their time even if that is over, and tasks of a usual day that
/// don't fit any more may go on after bedtime until the final nudge.
pub fn replan(today: &Today, now: ClockTime, previous: &Plan, reason: PlanReason) -> Option<Plan> {
    let settings = &today.config.settings;
    let clock = Clock(settings);
    if !clock.is_before(now, settings.bedtime) {
        return None;
    }

    let running = previous
        .blocks
        .iter()
        .find(|block| clock.is_before(block.from, now) && clock.is_before(now, block.until))
        .filter(|_| reason.keeps_running_block());
    let mut allowance_used = today.allowance_used.clone();
    // Tasks and allowances begin on a step of the clock, so until then the running one goes on.
    // Anything else can go on or end at any minute.
    let from = match running {
        Some(block) if matches!(block.kind, BlockKind::Task(_) | BlockKind::Allowance(_)) => {
            clock.earlier(clock.next_step(now), block.until)
        }
        _ => now,
    };
    if let Some(BlockKind::Allowance(category)) = running.map(|block| &block.kind) {
        *allowance_used.entry(category.clone()).or_default() += clock.seconds_between(now, from);
    }

    let latest = clock.later(settings.bedtime, settings.bedtime_final_nudge);
    let skeleton = rest_of_day(
        today.config,
        today.day_type,
        from,
        today.work_ended,
        &allowance_used,
        latest,
    );
    let rest = fill_with_overtime(
        today.config,
        &skeleton,
        today.targets,
        today.done_today,
        today.order,
        Some(Overtime {
            from,
            until: latest,
            categories: &tasks_of_a_usual_day(today),
        }),
    );

    let mut blocks: Vec<Block> = previous
        .blocks
        .iter()
        .filter(|block| clock.is_before(block.from, from))
        .map(|block| Block {
            until: clock.earlier(block.until, from),
            ..block.clone()
        })
        .collect();
    // If the old plan ended before this, nothing was planned in between.
    let gap = blocks
        .last()
        .filter(|last| last.until != from)
        .map(|last| Block {
            from: last.until,
            until: from,
            kind: BlockKind::Free,
        });
    for block in gap.into_iter().chain(rest.blocks) {
        match blocks.last_mut() {
            Some(last) if clock.goes_on(last, &block, running.is_some()) => {
                last.until = block.until;
            }
            _ => blocks.push(block),
        }
    }
    Some(Plan {
        blocks,
        anytime: keep_anytime(today, &skeleton, previous).unwrap_or(rest.anytime),
    })
}

/// The categories that this day would have had tasks for if it had started when it usually does
/// and nothing had got in the way.
fn tasks_of_a_usual_day(today: &Today) -> Vec<String> {
    let nothing_done = HashMap::new();
    fill_slots(
        today.config,
        &usual_day(today.config, today.day_type),
        today.targets,
        &nothing_done,
        today.order,
    )
    .blocks
    .into_iter()
    .filter_map(|block| match block.kind {
        BlockKind::Task(category) => Some(category),
        _ => None,
    })
    .collect()
}

/// The tasks for any time of the day from the old plan. Choosing again would hand out another one
/// once the first is done. `None` if the config doesn't have them any more.
fn keep_anytime(today: &Today, skeleton: &Skeleton, previous: &Plan) -> Option<Vec<AnytimeBlock>> {
    let is_still_there = |task: &AnytimeBlock| {
        today.targets.iter().any(|t| t.category == task.category)
            && skeleton.anytime.iter().any(|t| t.minutes == task.minutes)
    };
    let tasks = &previous.anytime;
    (!tasks.is_empty() && tasks.iter().all(is_still_there)).then(|| tasks.clone())
}

/// Compares and adds times of one logical day, which goes on after midnight.
struct Clock<'a>(&'a Settings);

impl Clock<'_> {
    fn minute(&self, time: ClockTime) -> u32 {
        time.minutes_into_day(self.0.day_boundary).into()
    }

    fn is_before(&self, a: ClockTime, b: ClockTime) -> bool {
        self.minute(a) < self.minute(b)
    }

    fn earlier(&self, a: ClockTime, b: ClockTime) -> ClockTime {
        if self.is_before(b, a) { b } else { a }
    }

    fn later(&self, a: ClockTime, b: ClockTime) -> ClockTime {
        if self.is_before(a, b) { b } else { a }
    }

    /// The first step of the clock, like a quarter hour, that is not before `time`.
    fn next_step(&self, time: ClockTime) -> ClockTime {
        let minute = step_at_or_after(self.minute(time), self.0);
        let minute = u16::try_from(minute).expect("a day has fewer minutes than a u16");
        ClockTime::from_minutes_into_day(minute, self.0.day_boundary)
    }

    fn seconds_between(&self, from: ClockTime, until: ClockTime) -> i64 {
        (i64::from(self.minute(until)) - i64::from(self.minute(from))) * SECONDS_PER_MINUTE
    }

    /// Whether `next` is the same block as the one before it, not a new one. `was_running` says
    /// that the user was in the middle of the first one.
    fn goes_on(&self, block: &Block, next: &Block, was_running: bool) -> bool {
        block.kind == next.kind
            && match block.kind {
                BlockKind::Fixed(_) | BlockKind::Work | BlockKind::Free => true,
                BlockKind::Allowance(_) => was_running,
                BlockKind::Task(_) => {
                    let length = self.minute(next.until) - self.minute(block.from);
                    was_running && length <= longest_task(self.0)
                }
            }
    }
}
