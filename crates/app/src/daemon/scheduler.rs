//! Decides when something is due that the user should be told or asked.

use lifescheduler_core::planner::BlockKind;
use lifescheduler_storage::StoredBlock;

/// Whether a reminder that comes every `every_minutes` after `start` is due at `now`, if the last
/// one was shown at `last` (`start` if there was none). Ones that were missed count as one. Zero
/// minutes means never. Times are UTC Unix seconds.
pub fn reminder_is_due(start: i64, every_minutes: u32, last: i64, now: i64) -> bool {
    let interval = i64::from(every_minutes) * 60;
    // The number of the interval that a time falls in.
    let interval_at = |at: i64| (at - start).checked_div_euclid(interval);
    interval_at(now) > interval_at(last)
}

/// Whether a question that comes at `first` and then every `every_minutes` is due at `now`, if it
/// was last asked at `last`, which may be before `first`. Ones that were missed count as one. Zero
/// minutes means that it comes only once. Times are UTC Unix seconds.
pub fn question_is_due(first: i64, every_minutes: u32, last: i64, now: i64) -> bool {
    now >= first && (last < first || reminder_is_due(first, every_minutes, last, now))
}

/// The block that is going on at `now`, unless there is nothing to do in it.
pub fn running_block(blocks: &[StoredBlock], now: i64) -> Option<&StoredBlock> {
    blocks
        .iter()
        .find(|block| block.start_at <= now && now < block.end_at)
        .filter(|block| block.kind != BlockKind::Free)
}

/// Whether one of the reminders at `times` is due at `now`, if the last one was shown at `last`.
/// Ones that were missed count as one.
pub fn nudge_is_due(times: &[i64], last: Option<i64>, now: i64) -> bool {
    let latest = times.iter().filter(|&&time| time <= now).max();
    latest.is_some_and(|&time| last.is_none_or(|last| last < time))
}

#[cfg(test)]
#[path = "tests/scheduler.rs"]
mod tests;
