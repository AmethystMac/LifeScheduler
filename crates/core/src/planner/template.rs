//! The shape of a day before any task is chosen: when work, meals and allowances are, and which
//! stretches are open for tasks.

use crate::config::{Category, Config, Slot, TemplateEntry};
use crate::day::DayType;
use crate::time::ClockTime;

/// A day from its start to bedtime.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Skeleton {
    /// In order, without gaps or overlaps. Neighbours are never of the same kind.
    pub sections: Vec<Section>,
    /// Tasks that may be done whenever the user likes, so they have no section.
    pub anytime: Vec<AnytimeTask>,
}

/// One stretch of a day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    pub from: ClockTime,
    pub until: ClockTime,
    pub kind: SectionKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SectionKind {
    /// A block that is at the same time every day, by its name in the config (e.g. "dinner").
    Fixed(String),
    Work,
    /// Time for an allowance category (e.g. Games).
    Allowance(String),
    /// Open for tasks.
    Slot(Preference),
    /// Nothing is planned, but time is tracked as always.
    Free,
}

/// Which category should get a slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Preference {
    /// Whatever comes first in the order of the day.
    Priority,
    Category(String),
    /// The categories of this group share it.
    Group(String),
}

/// A task without a time of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnytimeTask {
    pub minutes: u32,
    pub preference: Preference,
}

/// The shape of a day of this type from `start` until bedtime. Empty if it is past bedtime.
///
/// `work_ended` only matters on a workday: what is left of its working hours is then open for
/// tasks.
pub fn day_skeleton(
    config: &Config,
    day_type: DayType,
    start: ClockTime,
    work_ended: bool,
) -> Skeleton {
    let shape = Shape::new(config, day_type, work_ended);
    let start = shape.minutes_of(start);
    if start >= shape.bedtime() {
        return Skeleton::default();
    }
    Skeleton {
        sections: shape.sections(start),
        anytime: shape.anytime(),
    }
}

/// What the day is made from. Times are in minutes since the day began at the day boundary.
struct Shape<'c> {
    config: &'c Config,
    day_type: DayType,
    work_ended: bool,
    entries: Vec<&'c TemplateEntry>,
}

/// A section while the day is being put together.
struct Stretch {
    from: u32,
    until: u32,
    kind: SectionKind,
}

impl<'c> Shape<'c> {
    fn new(config: &'c Config, day_type: DayType, work_ended: bool) -> Self {
        let template = match day_type {
            DayType::Workday => &config.templates.workday,
            DayType::Weekend => &config.templates.weekend,
            DayType::DayOff => &config.templates.day_off,
        };
        Self {
            config,
            day_type,
            work_ended,
            entries: template.iter().map(|entry| entry.get_ref()).collect(),
        }
    }

    fn minutes_of(&self, time: ClockTime) -> u32 {
        time.minutes_into_day(self.config.settings.day_boundary)
            .into()
    }

    fn bedtime(&self) -> u32 {
        self.minutes_of(self.config.settings.bedtime)
    }

    fn sections(&self, start: u32) -> Vec<Section> {
        let mut stretches: Vec<Stretch> = Vec::new();
        for stretch in self.stretches(start) {
            let (from, until) = match &stretch.kind {
                SectionKind::Slot(_) => self.whole_steps(&stretch),
                SectionKind::Allowance(category) => {
                    let (from, until) = self.whole_steps(&stretch);
                    let left = self.allowance_left(category, &stretches);
                    (from, until.min(from.saturating_add(left)))
                }
                _ => (stretch.from, stretch.until),
            };
            // What the kind can't use is free time, around it or instead of it.
            let from = from.min(stretch.until);
            let until = until.max(from);
            push(&mut stretches, stretch.from, from, SectionKind::Free);
            push(&mut stretches, from, until, stretch.kind);
            push(&mut stretches, until, stretch.until, SectionKind::Free);
        }
        stretches
            .into_iter()
            .map(|stretch| Section {
                from: self.clock_time(stretch.from),
                until: self.clock_time(stretch.until),
                kind: stretch.kind,
            })
            .collect()
    }

    /// The day as the config describes it, not yet fitted to the steps and the allowance.
    fn stretches(&self, start: u32) -> Vec<Stretch> {
        let bedtime = self.bedtime();
        // The kind can only change where something begins or ends.
        let mut changes: Vec<u32> = self
            .fixed_blocks()
            .map(|(from, until, _)| (from, until))
            .chain(self.timed_entries().map(|(from, until, _)| (from, until)))
            .flat_map(|(from, until)| [from, until])
            .filter(|&minute| start < minute && minute < bedtime)
            .chain([start, bedtime])
            .collect();
        changes.sort_unstable();

        let mut stretches = Vec::new();
        for change in changes.windows(2) {
            push(
                &mut stretches,
                change[0],
                change[1],
                self.kind_at(change[0]),
            );
        }
        stretches
    }

    fn kind_at(&self, minute: u32) -> SectionKind {
        // If fixed blocks overlap, the one that began first is finished first.
        let fixed = self
            .fixed_blocks()
            .filter(|&(from, until, _)| (from..until).contains(&minute))
            .min_by_key(|&(from, _, _)| from);
        if let Some((_, _, name)) = fixed {
            return SectionKind::Fixed(name.to_string());
        }
        self.timed_entries()
            .find(|&(from, until, _)| (from..until).contains(&minute))
            .map_or(SectionKind::Free, |(_, _, entry)| self.kind_of(entry))
    }

    fn kind_of(&self, entry: &TemplateEntry) -> SectionKind {
        if let Some(slot) = &entry.slot {
            SectionKind::Slot(preference(slot))
        } else if let Some(category) = &entry.allowance {
            SectionKind::Allowance(category.get_ref().clone())
        } else if entry.work && self.work_ended {
            SectionKind::Slot(Preference::Priority)
        } else if entry.work {
            SectionKind::Work
        } else {
            SectionKind::Free
        }
    }

    fn fixed_blocks(&self) -> impl Iterator<Item = (u32, u32, &'c str)> {
        self.config.fixed.iter().map(|(name, block)| {
            let (from, until) = (self.minutes_of(block.start), self.minutes_of(block.end));
            (from, until, name.as_str())
        })
    }

    fn timed_entries(&self) -> impl Iterator<Item = (u32, u32, &'c TemplateEntry)> {
        self.entries
            .iter()
            .filter(|entry| entry.minutes.is_none())
            .map(|&entry| {
                let from = entry.from.as_ref();
                let until = entry.until.as_ref();
                (
                    from.map_or(0, |time| self.minutes_of(*time.get_ref())),
                    until.map_or(self.bedtime(), |time| self.minutes_of(*time.get_ref())),
                    entry,
                )
            })
    }

    fn anytime(&self) -> Vec<AnytimeTask> {
        self.entries
            .iter()
            .filter_map(|entry| {
                Some(AnytimeTask {
                    minutes: *entry.minutes.as_ref()?.get_ref(),
                    preference: preference(entry.slot.as_ref()?),
                })
            })
            .collect()
    }

    fn step(&self) -> u32 {
        self.config.settings.block_step_minutes.max(1)
    }

    /// The part of a stretch that begins and ends on a step of the clock, like a quarter hour.
    /// It ends before it begins if there is none.
    fn whole_steps(&self, stretch: &Stretch) -> (u32, u32) {
        // Steps count from midnight, the minutes of the day from its boundary.
        let boundary = u32::from(self.config.settings.day_boundary.minutes());
        let step = self.step();
        let from = (stretch.from + boundary).next_multiple_of(step) - boundary;
        let until = ((stretch.until + boundary) / step * step).saturating_sub(boundary);
        (from, until)
    }

    /// How many minutes of an allowance are not used up by the sections before, in whole steps.
    fn allowance_left(&self, category: &str, before: &[Stretch]) -> u32 {
        let of_the_day = |category: &Category| {
            let minutes = category.daily_minutes.as_ref()?;
            Some(match self.day_type {
                DayType::Workday => minutes.workday,
                DayType::Weekend => minutes.weekend,
                DayType::DayOff => minutes.day_off,
            })
        };
        let used: u32 = before
            .iter()
            .filter(|s| matches!(&s.kind, SectionKind::Allowance(name) if name == category))
            .map(|s| s.until - s.from)
            .sum();
        self.config
            .categories
            .iter()
            .find(|c| c.enabled && c.name.get_ref() == category)
            .and_then(of_the_day)
            .unwrap_or(0)
            .div_ceil(self.step())
            .saturating_mul(self.step())
            .saturating_sub(used)
    }

    fn clock_time(&self, minutes_into_day: u32) -> ClockTime {
        let minutes = u16::try_from(minutes_into_day).expect("a day has fewer minutes than a u16");
        ClockTime::from_minutes_into_day(minutes, self.config.settings.day_boundary)
    }
}

fn preference(slot: &Slot) -> Preference {
    if let Some(category) = &slot.prefer {
        Preference::Category(category.get_ref().clone())
    } else if let Some(group) = &slot.prefer_group {
        Preference::Group(group.get_ref().clone())
    } else {
        Preference::Priority
    }
}

/// Adds a stretch, or makes the last one longer if it is of the same kind.
fn push(stretches: &mut Vec<Stretch>, from: u32, until: u32, kind: SectionKind) {
    if from >= until {
        return;
    }
    match stretches.last_mut() {
        Some(last) if last.kind == kind => last.until = until,
        _ => stretches.push(Stretch { from, until, kind }),
    }
}
