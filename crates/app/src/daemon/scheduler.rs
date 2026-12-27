//! Decides when something that repeats is due.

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

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: i64 = 60;
    const START: i64 = 1_000_003;

    /// The minutes after the start at which a reminder comes, when looking every 2 s for
    /// `minutes` minutes.
    fn reminders(every_minutes: u32, minutes: i64) -> Vec<i64> {
        let mut last = START;
        let mut shown = Vec::new();
        for now in (START..=START + minutes * MINUTE).step_by(2) {
            if reminder_is_due(START, every_minutes, last, now) {
                last = now;
                shown.push((now - START) / MINUTE);
            }
        }
        shown
    }

    #[test]
    fn a_reminder_comes_once_after_every_interval() {
        assert!(reminders(60, 59).is_empty());
        assert_eq!(reminders(60, 185), [60, 120, 180]);
    }

    #[test]
    fn a_reminder_is_due_exactly_on_the_interval() {
        let due_after = |seconds| reminder_is_due(START, 60, START, START + seconds);
        assert!(!due_after(60 * MINUTE - 1));
        assert!(due_after(60 * MINUTE));
    }

    #[test]
    fn missed_reminders_come_as_one_and_the_next_is_on_the_interval_again() {
        let now = START + 200 * MINUTE;
        assert!(reminder_is_due(START, 60, START + 60 * MINUTE, now));
        assert!(!reminder_is_due(START, 60, now, START + 239 * MINUTE));
        assert!(reminder_is_due(START, 60, now, START + 240 * MINUTE));
    }

    #[test]
    fn a_new_interval_counts_from_the_same_start() {
        let last = START + 90 * MINUTE;
        assert!(!reminder_is_due(START, 60, last, START + 119 * MINUTE));
        assert!(reminder_is_due(START, 60, last, START + 120 * MINUTE));
    }

    #[test]
    fn zero_minutes_means_no_reminders() {
        assert!(reminders(0, 185).is_empty());
    }

    #[test]
    fn a_question_comes_first_at_its_time_and_then_after_every_interval() {
        let mut last = START - 7 * 60 * MINUTE;
        let mut asked = Vec::new();
        for now in (START - 90 * MINUTE..=START + 130 * MINUTE).step_by(2) {
            if question_is_due(START, 60, last, now) {
                last = now;
                asked.push((now - START) / MINUTE);
            }
        }
        assert_eq!(asked, [0, 60, 120]);
    }

    #[test]
    fn a_question_that_was_missed_comes_once_and_then_on_the_interval_again() {
        let early = START - 1;
        let late = START + 100 * MINUTE;
        assert!(question_is_due(START, 60, early, late));
        assert!(!question_is_due(START, 60, late, START + 119 * MINUTE));
        assert!(question_is_due(START, 60, late, START + 120 * MINUTE));
    }

    #[test]
    fn a_question_every_zero_minutes_comes_only_once() {
        assert!(question_is_due(START, 0, START - 1, START));
        assert!(!question_is_due(START, 0, START, START + 500 * MINUTE));
    }

    #[test]
    fn a_clock_that_was_set_back_does_not_remind() {
        assert!(!reminder_is_due(START, 60, START, START - 200 * MINUTE));
        let last = START + 120 * MINUTE;
        assert!(!reminder_is_due(START, 60, last, START + 70 * MINUTE));
    }
}
