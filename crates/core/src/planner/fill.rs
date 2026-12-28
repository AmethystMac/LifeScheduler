//! Chooses a category for every open slot of a day.

use std::collections::HashMap;

use crate::config::{Config, Settings};
use crate::planner::template::{Preference, SectionKind, Skeleton};
use crate::planner::{
    AnytimeBlock, Block, BlockKind, Plan, longest_task, step, step_at_or_after, step_at_or_before,
};
use crate::targets::DailyTarget;
use crate::time::ClockTime;

const SECONDS_PER_MINUTE: i64 = 60;

/// Turns the shape of a day into a plan.
///
/// `targets` are the ones of that day, `done_today` holds the seconds per category since it
/// began, and `order` is the user's own order of the categories for the day, highest priority
/// first. Categories it leaves out come after it, in the order of `targets`.
pub fn fill_slots(
    config: &Config,
    skeleton: &Skeleton,
    targets: &[DailyTarget],
    done_today: &HashMap<String, i64>,
    order: &[String],
) -> Plan {
    fill_with_overtime(config, skeleton, targets, done_today, order, None)
}

/// Time after bedtime for tasks that didn't fit before it.
pub(super) struct Overtime<'a> {
    /// The end of the skeleton. Empty ones don't say when that is.
    pub from: ClockTime,
    /// The latest end.
    pub until: ClockTime,
    /// The only categories that may use it, as long as they still need time today.
    pub categories: &'a [String],
}

/// The same as [`fill_slots`], but goes on after the skeleton if tasks didn't fit.
pub(super) fn fill_with_overtime(
    config: &Config,
    skeleton: &Skeleton,
    targets: &[DailyTarget],
    done_today: &HashMap<String, i64>,
    order: &[String],
    overtime: Option<Overtime>,
) -> Plan {
    let mut needs = Needs::new(config, targets, done_today, order);
    let mut blocks = Blocks::new(&config.settings);
    for section in &skeleton.sections {
        let from = blocks.minutes_of(section.from);
        let until = blocks.minutes_of(section.until);
        let kind = match &section.kind {
            SectionKind::Fixed(name) => BlockKind::Fixed(name.clone()),
            SectionKind::Work => BlockKind::Work,
            SectionKind::Allowance(category) => BlockKind::Allowance(category.clone()),
            SectionKind::Free => BlockKind::Free,
            SectionKind::Slot(preference) => {
                fill_slot(from, until, preference, &mut needs, &mut blocks);
                continue;
            }
        };
        blocks.push(from, until, kind);
    }
    if let Some(overtime) = overtime {
        fill_overtime(&overtime, &mut needs, &mut blocks);
    }

    let anytime = skeleton
        .anytime
        .iter()
        .filter_map(|task| {
            let choice = needs.choose(&task.preference)?;
            Some(AnytimeBlock {
                category: needs.plan(&choice, task.minutes),
                minutes: task.minutes,
            })
        })
        .collect();
    Plan {
        blocks: blocks.into_vec(),
        anytime,
    }
}

fn fill_slot(
    mut from: u32,
    until: u32,
    preference: &Preference,
    needs: &mut Needs,
    blocks: &mut Blocks,
) {
    while from < until {
        let Some(choice) = needs.choose(preference) else {
            blocks.push(from, until, BlockKind::Free);
            return;
        };
        let open = until - from;
        let minutes = match preference {
            // Only as long as needed: the next category gets the rest.
            Preference::Priority => blocks.whole_steps(choice.seconds).min(open),
            // Targets decide who gets such a slot, not how long it is. Otherwise the evening
            // would fall apart into many small blocks.
            Preference::Category(_) | Preference::Group(_) => open,
        };
        let category = needs.plan(&choice, minutes);
        blocks.push(from, from + minutes, BlockKind::Task(category));
        from += minutes;
    }
}

fn fill_overtime(overtime: &Overtime, needs: &mut Needs, blocks: &mut Blocks) {
    let until = step_at_or_before(blocks.minutes_of(overtime.until), blocks.settings);
    let mut end = blocks.minutes_of(overtime.from).max(blocks.end());
    while let Some(choice) = needs.choose_for_today(overtime.categories) {
        let from = step_at_or_after(end, blocks.settings);
        if from >= until {
            return;
        }
        let minutes = blocks.whole_steps(choice.seconds).min(until - from);
        let category = needs.plan(&choice, minutes);
        blocks.push(end, from, BlockKind::Free);
        end = from + minutes;
        blocks.push(from, end, BlockKind::Task(category));
    }
}

/// What the categories still need while the day is being planned, highest priority first.
struct Needs<'a>(Vec<Need<'a>>);

struct Need<'a> {
    category: &'a str,
    group: Option<&'a str>,
    /// In seconds. Zero or less if there is nothing left to do.
    today: i64,
    this_week: i64,
}

/// The category that comes next.
struct Choice {
    index: usize,
    /// How much it needs, always more than zero.
    seconds: i64,
}

impl<'a> Needs<'a> {
    fn new(
        config: &'a Config,
        targets: &'a [DailyTarget],
        done_today: &HashMap<String, i64>,
        order: &[String],
    ) -> Self {
        let mut needs: Vec<Need> = targets
            .iter()
            .map(|target| {
                let done = done_today.get(&target.category).copied().unwrap_or(0);
                Need {
                    category: &target.category,
                    group: config
                        .categories
                        .iter()
                        .find(|c| *c.name.get_ref() == target.category)
                        .and_then(|c| c.group.as_deref()),
                    today: target.today_seconds.saturating_sub(done),
                    this_week: target.left_this_week_seconds.saturating_sub(done),
                }
            })
            .collect();
        // The sort is stable, so categories that aren't in the order stay as they were.
        needs.sort_by_key(|need| {
            order
                .iter()
                .position(|name| name == need.category)
                .unwrap_or(order.len())
        });
        Self(needs)
    }

    /// First what is needed today, then what can be done ahead for the rest of the week; both
    /// times first what is preferred. `None` once the whole week is done.
    fn choose(&self, preference: &Preference) -> Option<Choice> {
        let is_preferred = |need: &Need| match preference {
            Preference::Priority => false,
            Preference::Category(name) => need.category == name,
            Preference::Group(name) => need.group == Some(name.as_str()),
        };
        let first = |seconds: fn(&Need) -> i64, only_preferred: bool| {
            self.0
                .iter()
                .enumerate()
                .filter(|(_, need)| !only_preferred || is_preferred(need))
                .map(|(index, need)| Choice {
                    index,
                    seconds: seconds(need),
                })
                .find(|choice| choice.seconds > 0)
        };
        first(|need| need.today, true)
            .or_else(|| first(|need| need.today, false))
            .or_else(|| first(|need| need.this_week, true))
            .or_else(|| first(|need| need.this_week, false))
    }

    /// The first of `categories` that still needs time today.
    fn choose_for_today(&self, categories: &[String]) -> Option<Choice> {
        self.0
            .iter()
            .enumerate()
            .find(|(_, need)| need.today > 0 && categories.iter().any(|name| name == need.category))
            .map(|(index, need)| Choice {
                index,
                seconds: need.today,
            })
    }

    /// Takes planned time off what the category needs, and returns its name.
    fn plan(&mut self, choice: &Choice, minutes: u32) -> String {
        let need = &mut self.0[choice.index];
        let seconds = i64::from(minutes) * SECONDS_PER_MINUTE;
        need.today = need.today.saturating_sub(seconds);
        need.this_week = need.this_week.saturating_sub(seconds);
        need.category.to_string()
    }
}

/// The blocks of the day so far. Times are in minutes since the day began at the day boundary.
struct Blocks<'a> {
    settings: &'a Settings,
    /// Neighbours are never of the same kind.
    stretches: Vec<(u32, u32, BlockKind)>,
}

impl<'a> Blocks<'a> {
    fn new(settings: &'a Settings) -> Self {
        Self {
            settings,
            stretches: Vec::new(),
        }
    }

    fn minutes_of(&self, time: ClockTime) -> u32 {
        time.minutes_into_day(self.settings.day_boundary).into()
    }

    fn clock_time(&self, minutes_into_day: u32) -> ClockTime {
        let minutes = u16::try_from(minutes_into_day).expect("a day has fewer minutes than a u16");
        ClockTime::from_minutes_into_day(minutes, self.settings.day_boundary)
    }

    /// Where the last block ends, or zero if there is none.
    fn end(&self) -> u32 {
        self.stretches.last().map_or(0, |&(_, until, _)| until)
    }

    /// The shortest time in whole steps, in minutes, that is enough for `seconds`.
    fn whole_steps(&self, seconds: i64) -> u32 {
        let step_minutes = step(self.settings);
        let step = i64::from(step_minutes) * SECONDS_PER_MINUTE;
        let steps = seconds / step + i64::from(seconds % step > 0);
        u32::try_from(steps)
            .unwrap_or(u32::MAX)
            .saturating_mul(step_minutes)
    }

    /// Adds a block, or makes the last one longer if it is of the same kind.
    fn push(&mut self, from: u32, until: u32, kind: BlockKind) {
        if from >= until {
            return;
        }
        match self.stretches.last_mut() {
            Some((_, last_until, last_kind)) if *last_kind == kind => *last_until = until,
            _ => self.stretches.push((from, until, kind)),
        }
    }

    /// The finished blocks, with long tasks cut into pieces.
    fn into_vec(self) -> Vec<Block> {
        let longest_task = longest_task(self.settings);
        let mut blocks = Vec::new();
        for &(mut from, until, ref kind) in &self.stretches {
            while from < until {
                let end = match kind {
                    BlockKind::Task(_) => from.saturating_add(longest_task).min(until),
                    _ => until,
                };
                blocks.push(Block {
                    from: self.clock_time(from),
                    until: self.clock_time(end),
                    kind: kind.clone(),
                });
                from = end;
            }
        }
        blocks
    }
}
