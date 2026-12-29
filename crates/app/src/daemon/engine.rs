//! The engine: takes a reading every few seconds, turns readings into spans and saves them. It
//! runs on its own thread and is the only owner of the tracking state and the database.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Context as _;
use chrono::{NaiveDate, TimeZone};
use lifescheduler_core::activity;
use lifescheduler_core::config::Config;
use lifescheduler_core::day::DayState;
use lifescheduler_core::planner::{Block, PlanReason};
use lifescheduler_core::spans::{Span, SpanBuilder};
use lifescheduler_core::time::{local_clock_time, logical_date, moment_in_day};
use lifescheduler_storage::{
    CleanedUp, Command, Db, PendingCommand, StorageError, StoredDay, SystemEvent,
};
use tracing::{error, info, warn};

use super::commands;
use super::events::Event;
use super::planning::{self, Trigger};
use super::scheduler::{nudge_is_due, question_is_due, reminder_is_due, running_block};
use crate::platform::{ActivityProbe, ClickAction, Notification, Notifier};

/// The longest a growing span stays unsaved, in seconds: what a crash can cost.
const SAVE_EVERY_SECONDS: u64 = 60;
/// How often to look for commands from the windows: how long a click may take to have an effect.
const COMMANDS_EVERY: Duration = Duration::from_secs(1);
/// The shortest time between two questions to start the day, in seconds. Waking the PC up and
/// unlocking it right after should ask once.
const ASK_AGAIN_AFTER: u64 = 60;
/// Work Mode from an earlier day only ends if the app wasn't running for this long, in seconds.
/// A meeting that goes on past the day boundary must survive a short hiccup.
const FORGET_WORK_MODE_AFTER: i64 = 5 * 60;
/// How long quitting waits for the last save. Windows gives a closing app about 5 seconds.
const STOP_TIMEOUT: Duration = Duration::from_secs(4);

/// What the tray shows about the day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Status {
    /// Whether the user still has to start the day.
    pub needs_start: bool,
    /// Whether the user has started the day, so that it has a plan. Both are false if that is
    /// unknown.
    pub day_started: bool,
    /// Whether a workday is going on that the user can end.
    pub workday_running: bool,
    /// Whether Work Mode is on.
    pub work_mode: bool,
}

/// Work Mode while it is on.
#[derive(Debug, Clone, Copy)]
struct WorkMode {
    since: i64,
    /// When the user was last asked whether they are still working; at first the same as `since`.
    last_asked: i64,
}

impl WorkMode {
    fn since(since: i64) -> Self {
        Self {
            since,
            last_asked: since,
        }
    }
}

/// The tracking state and everything it needs. The caller says what time it is.
pub struct Engine<P, N, Tz: TimeZone> {
    db: Db,
    config: Config,
    probe: P,
    notifier: N,
    tz: Tz,
    interval_seconds: u32,
    spans: SpanBuilder<Tz>,
    /// Closed spans that a failed save left behind.
    unsaved: Vec<Span>,
    last_save: i64,
    /// When the app was last seen running.
    last_seen: i64,
    /// `None` while it is off. `day` always says the same.
    work_mode: Option<WorkMode>,
    /// The current logical day.
    day: DayState,
    /// Whether `day` is what the database says. If not, it is read again at the next chance.
    day_known: bool,
    /// When the user was last asked to start the day.
    last_asked: Option<i64>,
    /// When the user was last asked whether the workday has ended.
    last_asked_about_work: Option<i64>,
    /// When the user was last reminded that it is bedtime, also before a restart.
    last_bedtime_nudge: Option<i64>,
    /// The last day on which workdays that were left open on earlier days have been ended.
    workdays_checked_on: Option<NaiveDate>,
    /// The last day on which old data was cleaned up, or at least tried to be.
    cleaned_up_on: Option<NaiveDate>,
    /// What still needs a new plan. It stays until that is saved.
    plan_trigger: Option<Trigger>,
    report_status: Box<dyn Fn(Status) + Send>,
    reported_status: Option<Status>,
    probe_failing: bool,
    commands_failing: bool,
    day_failing: bool,
    workdays_failing: bool,
    planning_failing: bool,
    announcing_failing: bool,
}

impl<P: ActivityProbe, N: Notifier, Tz: TimeZone> Engine<P, N, Tz> {
    /// Records the start, picks up where the last stored span ended and asks the user to start the
    /// day if they haven't yet.
    pub fn start(
        mut db: Db,
        config: Config,
        probe: P,
        notifier: N,
        tz: Tz,
        now: i64,
    ) -> anyhow::Result<Self> {
        db.record_event(now, SystemEvent::AppStart)
            .context("recording the start of the app")?;
        let last_end = db
            .last_span_end()
            .context("looking up the last stored span")?;
        let work_mode = db
            .work_mode_since()
            .context("looking up whether Work Mode is on")?
            .map(WorkMode::since);
        let last_bedtime_nudge = db
            .last_bedtime_nudge()
            .context("looking up the last bedtime reminder")?;

        let interval_seconds = interval_seconds(&config);
        let mut spans =
            SpanBuilder::new(tz.clone(), interval_seconds, config.settings.day_boundary);
        match last_end {
            Some(end) if end <= now => spans = spans.continuing_from(end),
            // Continuing from there would ignore every reading until the clock catches up.
            Some(_) => warn!("the last stored span ends in the future; was the clock wrong?"),
            None => {}
        }
        let today = logical_date(now, &tz, config.settings.day_boundary)
            .context("the PC's clock is out of range")?;
        let mut day = DayState::new(today);
        day.set_work_mode(work_mode.is_some());
        let last_seen = last_end.or(work_mode.map(|on| on.since)).unwrap_or(now);
        let mut engine = Self {
            db,
            config,
            probe,
            notifier,
            tz,
            interval_seconds,
            spans,
            unsaved: Vec::new(),
            last_save: now,
            last_seen,
            work_mode,
            day,
            day_known: false,
            last_asked: None,
            last_asked_about_work: None,
            last_bedtime_nudge,
            workdays_checked_on: None,
            cleaned_up_on: None,
            plan_trigger: None,
            report_status: Box::new(|_| {}),
            reported_status: None,
            probe_failing: false,
            commands_failing: false,
            day_failing: false,
            workdays_failing: false,
            planning_failing: false,
            announcing_failing: false,
        };
        engine.forget_old_work_mode(now);
        engine.update_day(now);
        engine.plan_if_there_is_none(now);
        if !engine.is_locked(now) {
            engine.ask_to_start_the_day(now);
        }
        Ok(engine)
    }

    /// Calls `report` now and whenever the status changes.
    pub fn on_status(mut self, report: impl Fn(Status) + Send + 'static) -> Self {
        self.report_status = Box::new(report);
        self.reported_status = None;
        self.report_if_changed();
        self
    }

    fn report_if_changed(&mut self) {
        let status = Status {
            needs_start: self.needs_start(),
            day_started: self.day_known && !self.day.needs_start(),
            workday_running: self.workday_since().is_some(),
            work_mode: self.day.work_mode(),
        };
        if self.reported_status != Some(status) {
            self.reported_status = Some(status);
            (self.report_status)(status);
        }
    }

    /// Whether the user still has to start the day. Not if that is unknown: the day may well have
    /// been started.
    fn needs_start(&self) -> bool {
        self.day_known && self.day.needs_start()
    }

    /// When today's workday was started, while it is still going on. `None` also if that is unknown.
    fn workday_since(&self) -> Option<i64> {
        self.day.workday_since().filter(|_| self.day_known)
    }

    /// Makes `day` the one at `now`, reading it from the database if it isn't known yet.
    fn update_day(&mut self, now: i64) {
        let Some(date) = logical_date(now, &self.tz, self.config.settings.day_boundary) else {
            return;
        };
        if self.day_known && date == self.day.date() {
            return;
        }
        match self.stored_day(date) {
            Ok(mut day) => {
                day.set_work_mode(self.day.work_mode());
                self.day = day;
                self.day_known = true;
                self.day_failing = false;
            }
            Err(e) => {
                // Once per streak: this runs every few seconds.
                if !self.day_failing {
                    error!(%date, "could not read the day, will try again: {e:#}");
                }
                self.day.move_to(date);
                self.day_known = false;
                self.day_failing = true;
            }
        }
        self.report_if_changed();
    }

    fn stored_day(&self, date: NaiveDate) -> anyhow::Result<DayState> {
        let stored = self.db.day_on(date).context("reading the day")?;
        commands::restore(date, stored.as_ref()).context("restoring the stored day")
    }

    /// Asks the user to start the day, unless they have done so or were asked just now.
    fn ask_to_start_the_day(&mut self, now: i64) {
        self.update_day(now);
        let just_asked = self
            .last_asked
            .is_some_and(|at| now.abs_diff(at) < ASK_AGAIN_AFTER);
        if just_asked || !self.needs_start() {
            return;
        }
        let question = Notification {
            title: "Ready to start your day?".to_owned(),
            body: "Click to choose what kind of day it is.".to_owned(),
            on_click: ClickAction::OpenStartDay,
            tag: Some("start-day"),
        };
        match self.notifier.show(&question) {
            Ok(()) => {
                info!("asked the user to start the day");
                self.last_asked = Some(now);
            }
            Err(e) => warn!("could not ask the user to start the day: {e:#}"),
        }
    }

    /// When a workday on `date` ends by itself.
    fn latest_end_of_work(&self, date: NaiveDate) -> Option<i64> {
        let latest = self.config.wfh.work_end_latest;
        moment_in_day(date, latest, &self.tz, self.config.settings.day_boundary)
    }

    /// Ends today's workday once its latest end has passed, and on a new day the ones that were
    /// left open before it, because the PC was off or asleep. They end when they should have.
    fn end_late_workdays(&mut self, now: i64) {
        self.update_day(now);
        let today = self.day.date();
        let is_late = self.workday_since().is_some()
            && self.latest_end_of_work(today).is_some_and(|end| now >= end);
        if !is_late && self.workdays_checked_on == Some(today) {
            return;
        }
        // The user may have ended it while the app wasn't running. That comes first.
        self.run_commands(|| now);
        if self.commands_failing {
            return;
        }
        let result = self.try_end_late_workdays(now);
        if let Err(e) = &result
            && !self.workdays_failing
        {
            // Once per streak: this runs every few seconds.
            error!("could not end a workday that is over, will try again: {e}");
        }
        self.workdays_failing = result.is_err();
        if result.is_ok() {
            self.workdays_checked_on = Some(today);
            self.day_known = false;
            self.update_day(now);
        }
    }

    fn try_end_late_workdays(&mut self, now: i64) -> Result<(), StorageError> {
        for (date, started_at) in self.db.open_workdays()? {
            let Some(latest) = self.latest_end_of_work(date).filter(|&end| now >= end) else {
                continue;
            };
            self.db.end_workday(date, latest.max(started_at))?;
            info!(%date, "the workday ended by itself");
            if date == self.day.date() {
                self.plan_trigger = Some(Trigger {
                    reason: PlanReason::WorkEnd,
                    at: now,
                });
            }
        }
        Ok(())
    }

    /// Asks the user every now and then whether the workday has ended, from a certain time on. In
    /// Work Mode or while the PC is locked, the question waits.
    fn ask_if_workday_ended(&mut self, now: i64) {
        let Some(started_at) = self.workday_since() else {
            return;
        };
        let wfh = &self.config.wfh;
        let boundary = self.config.settings.day_boundary;
        let first = moment_in_day(self.day.date(), wfh.work_end_prompt, &self.tz, boundary);
        let every_minutes = wfh.work_end_reprompt_minutes;
        // Someone who starts the day late has just said that they are still working.
        let last = self.last_asked_about_work.max(Some(started_at));
        let is_due = first
            .zip(last)
            .is_some_and(|(first, last)| question_is_due(first, every_minutes, last, now));
        if !is_due || self.work_mode.is_some() || self.is_locked(now) {
            return;
        }
        // Also if it can't be shown, so that it isn't tried again at every reading.
        self.last_asked_about_work = Some(now);
        let question = Notification {
            title: "Has your workday ended?".to_owned(),
            body: "Click to see what you have done today and to end it.".to_owned(),
            on_click: ClickAction::OpenEndWorkday,
            tag: Some("end-workday"),
        };
        match self.notifier.show(&question) {
            Ok(()) => info!("asked the user if the workday has ended"),
            Err(e) => warn!("could not ask the user if the workday has ended: {e:#}"),
        }
    }

    /// Turns Work Mode on or off, as the user asked at `at`.
    /// If that can't be saved, nothing changes.
    pub fn set_work_mode(&mut self, at: i64, on: bool) {
        self.forget_old_work_mode(at);
        if on == self.work_mode.is_some() {
            return;
        }
        let saved = if on {
            self.db.start_work_mode(at)
        } else {
            self.db.end_work_mode(at)
        };
        if let Err(e) = saved {
            error!(on, "could not switch Work Mode: {e}");
            return;
        }
        info!(on, "Work Mode switched");
        self.use_work_mode(on.then(|| WorkMode::since(at)));
        if !on {
            self.plan_trigger = Some(Trigger {
                reason: PlanReason::WorkModeOff,
                at,
            });
        }
        // So that the change counts from now and not from the next reading.
        self.tick(at);
    }

    fn use_work_mode(&mut self, work_mode: Option<WorkMode>) {
        self.work_mode = work_mode;
        self.day.set_work_mode(work_mode.is_some());
        self.report_if_changed();
    }

    /// Ends Work Mode if it was turned on on an earlier day and the app wasn't running since: the
    /// PC was off or asleep, and the user starts afresh. While the app is running it never ends by
    /// itself. Call this before anything at `now` is counted.
    fn forget_old_work_mode(&mut self, now: i64) {
        let last_seen = std::mem::replace(&mut self.last_seen, now);
        let pause = FORGET_WORK_MODE_AFTER.max(2 * i64::from(self.interval_seconds));
        let Some(work_mode) = self.work_mode else {
            return;
        };
        let date = |at| logical_date(at, &self.tz, self.config.settings.day_boundary);
        if now - last_seen < pause || date(work_mode.since) >= date(now) {
            return;
        }
        info!("Work Mode was left on on an earlier day, so it is turned off");
        if let Err(e) = self.db.end_work_mode(last_seen) {
            // The next start of the app or of Work Mode closes it.
            error!("could not save the end of Work Mode: {e}");
        }
        self.use_work_mode(None);
    }

    /// Asks the user every now and then whether they are still working while Work Mode is on.
    fn ask_if_still_working(&mut self, now: i64) {
        let every_minutes = self.config.work_mode.still_working_reminder_minutes;
        let Some(work_mode) = &mut self.work_mode else {
            return;
        };
        if !reminder_is_due(work_mode.since, every_minutes, work_mode.last_asked, now) {
            return;
        }
        // Also if it can't be shown, so that it isn't tried again at every reading.
        work_mode.last_asked = now;
        let since = local_clock_time(work_mode.since, &self.tz)
            .map_or(String::new(), |time| format!(" since {time}"));
        let question = Notification {
            title: "Still working?".to_owned(),
            body: format!(
                "Work Mode has been on{since}. Turn it off in the tray menu when you are done."
            ),
            on_click: ClickAction::OpenToday,
            tag: Some("still-working"),
        };
        match self.notifier.show(&question) {
            Ok(()) => info!("asked the user if they are still working"),
            Err(e) => warn!("could not ask the user if they are still working: {e:#}"),
        }
    }

    /// Whether the screen is locked. If that can't be read, it counts as unlocked.
    fn is_locked(&mut self, now: i64) -> bool {
        self.probe.sample(now).is_ok_and(|sample| sample.locked)
    }

    /// Time between two readings.
    fn interval(&self) -> Duration {
        Duration::from_secs(u64::from(self.interval_seconds))
    }

    /// Takes one reading, saves if something changed or the last save is long enough ago, ends the
    /// workday if it is time, and shows an announcement or a question if one is due. The first
    /// reading of a day also cleans up old data.
    pub fn tick(&mut self, now: i64) {
        self.forget_old_work_mode(now);
        // Before the reading, which would still count as Work.
        self.end_late_workdays(now);
        let changed = self.track(now);
        if changed || now.abs_diff(self.last_save) >= SAVE_EVERY_SECONDS {
            self.save(now);
        }
        self.plan_if_needed(now);
        self.announce(now);
        self.ask_if_still_working(now);
        self.ask_if_workday_ended(now);
        // Last, when time off that ended with this reading is saved.
        self.clean_up_once_a_day(now);
    }

    /// Adds up the details that are too old to keep and deletes them. If that fails, the next day
    /// is soon enough to try again.
    fn clean_up_once_a_day(&mut self, now: i64) {
        let today = self.day.date();
        if self.cleaned_up_on == Some(today) {
            return;
        }
        self.cleaned_up_on = Some(today);
        match self.db.clean_up(today, now) {
            Ok(deleted) if deleted == CleanedUp::default() => {}
            Ok(CleanedUp { spans, commands }) => {
                info!(spans, commands, "old data cleaned up");
            }
            Err(e) => error!("could not clean up old data, will try again tomorrow: {e}"),
        }
    }

    /// Tells the user what to do now when a block has started, and reminds them of bedtime. In Work
    /// Mode or while the PC is locked, that waits; then only what is going on by then is told.
    fn announce(&mut self, now: i64) {
        let result = self.try_announce(now);
        if let Err(e) = &result
            && !self.announcing_failing
        {
            // Once per streak: this runs every few seconds.
            error!("could not announce what is planned now, will try again: {e}");
        }
        self.announcing_failing = result.is_err();
    }

    fn try_announce(&mut self, now: i64) -> Result<(), StorageError> {
        if self.work_mode.is_some() {
            return Ok(());
        }
        let date = self.day.date();
        let plan = self.db.latest_plan(date)?;
        let running = plan
            .as_ref()
            .and_then(|plan| Some((plan.version, running_block(&plan.blocks, now)?)));
        let starts = running.is_some_and(|(_, block)| block.notified_at.is_none());
        let [bedtime, last_call] = self.bedtime_nudges(date);
        let times: Vec<i64> = [bedtime, last_call].into_iter().flatten().collect();
        let is_bedtime = nudge_is_due(&times, self.last_bedtime_nudge, now);
        if !(starts || is_bedtime) || self.is_locked(now) {
            return Ok(());
        }

        // Remembered first: what can't be remembered would be shown again at every reading.
        if let Some((version, block)) = running.filter(|_| starts) {
            self.db
                .mark_block_notified(date, version, block.start_at, now)?;
        }
        if is_bedtime {
            self.db.record_bedtime_nudge(now)?;
            self.last_bedtime_nudge = Some(now);
        }

        let planned = running.map(|(_, block)| {
            let until = local_clock_time(block.end_at, &self.tz)
                .map_or(String::new(), |time| format!(" until {time}"));
            (block.kind.label(), until)
        });
        let (title, body, tag) = match planned {
            // One notification for both, so that they don't contradict each other.
            Some((name, until)) if is_bedtime => (
                "Bedtime".to_owned(),
                format!("{name} is still planned{until}."),
                "bedtime",
            ),
            Some((name, until)) => (
                format!("Now: {name}{until}"),
                "Click to see today's plan.".to_owned(),
                "block",
            ),
            None => {
                let body = if last_call.is_some_and(|last_call| now >= last_call) {
                    "This is the last reminder for today."
                } else {
                    "Time to stop for today."
                };
                ("Bedtime".to_owned(), body.to_owned(), "bedtime")
            }
        };
        let announcement = Notification {
            title,
            body,
            on_click: ClickAction::OpenToday,
            tag: Some(tag),
        };
        match self.notifier.show(&announcement) {
            Ok(()) => info!(
                title = announcement.title,
                body = announcement.body,
                "told the user what is planned now"
            ),
            Err(e) => warn!("could not tell the user what is planned now: {e:#}"),
        }
        Ok(())
    }

    /// When to remind the user of bedtime on `date`, first and for the last time.
    fn bedtime_nudges(&self, date: NaiveDate) -> [Option<i64>; 2] {
        let settings = &self.config.settings;
        [settings.bedtime, settings.bedtime_final_nudge]
            .map(|time| moment_in_day(date, time, &self.tz, settings.day_boundary))
    }

    /// Makes a plan for a started day that has none, e.g. because the app was closed before it
    /// could be saved.
    fn plan_if_there_is_none(&mut self, now: i64) {
        if !self.day_known || self.day.needs_start() {
            return;
        }
        match self.db.latest_plan(self.day.date()) {
            Ok(Some(_)) => {}
            Ok(None) => {
                self.plan_trigger = Some(Trigger {
                    reason: PlanReason::DayStart,
                    at: now,
                });
            }
            Err(e) => error!("could not look up the plan of today: {e}"),
        }
    }

    /// Plans the rest of the day if something happened that needs it. If the plan can't be saved,
    /// it is tried again at the next reading.
    fn plan_if_needed(&mut self, now: i64) {
        let Some(trigger) = self.plan_trigger else {
            return;
        };
        self.update_day(now);
        if !self.day_known {
            return;
        }
        let date = self.day.date();
        let boundary = self.config.settings.day_boundary;
        // Without a started day there is nothing to plan, and a day that is over needs no plan.
        if self.day.needs_start() || logical_date(trigger.at, &self.tz, boundary) != Some(date) {
            self.plan_trigger = None;
            return;
        }
        // The plan counts what is stored.
        self.save(now);
        match planning::make_plan(&mut self.db, &self.config, &self.tz, date, trigger) {
            Ok(Some((version, plan))) => {
                let blocks: Vec<String> = plan.blocks.iter().map(Block::to_string).collect();
                info!(
                    version,
                    reason = ?trigger.reason,
                    blocks = blocks.join(", "),
                    anytime = ?plan.anytime,
                    "the day is planned"
                );
            }
            Ok(None) => info!(reason = ?trigger.reason, "too late to plan the day again"),
            Err(e) => {
                // Once per streak: this runs every few seconds.
                if !self.planning_failing {
                    error!(reason = ?trigger.reason, "could not plan the day, will try again: {e:#}");
                }
                self.planning_failing = true;
                return;
            }
        }
        self.planning_failing = false;
        self.plan_trigger = None;
    }

    /// Adds one reading to the spans. Returns whether that closed any.
    fn track(&mut self, now: i64) -> bool {
        self.update_day(now);
        let sample = match self.probe.sample(now) {
            Ok(sample) => sample,
            Err(e) => {
                // Once per streak: this runs every few seconds.
                if !self.probe_failing {
                    warn!("could not read the current activity: {e:#}");
                }
                self.probe_failing = true;
                return false;
            }
        };
        self.probe_failing = false;

        let Some(local_time) = local_clock_time(now, &self.tz) else {
            return false;
        };
        let context = self.day.context(local_time);
        let activity = activity::evaluate(&sample, &context, &self.config);
        let closed = self.spans.push(&sample, &activity);
        let changed = !closed.is_empty();
        self.unsaved.extend(closed);
        changed
    }

    /// Saves the closed spans together with the one still growing. If that fails, the closed
    /// ones are kept for the next save.
    fn save(&mut self, now: i64) {
        self.last_save = now;
        let mut spans = std::mem::take(&mut self.unsaved);
        let closed = spans.len();
        spans.extend(self.spans.open().cloned());
        if let Err(e) = self.db.save_spans(&spans) {
            error!("could not save {} spans, will try again: {e}", spans.len());
            spans.truncate(closed);
            self.unsaved = spans;
        }
    }

    /// Records something that happened to the PC at `at`.
    pub fn on_system_event(&mut self, at: i64, event: SystemEvent) {
        info!(?event, at, "system event");
        if event == SystemEvent::Suspend {
            // The battery may run out before the PC wakes up again.
            self.save(at);
        }
        if let Err(e) = self.db.record_event(at, event) {
            error!("could not record {event:?}: {e}");
        }
        let user_is_back = match event {
            // The lock state can still be the old one at this moment.
            SystemEvent::Unlock => true,
            // The PC also wakes up by itself; then the unlock that follows is the time to ask.
            SystemEvent::Resume | SystemEvent::Logon => !self.is_locked(at),
            _ => false,
        };
        if user_is_back {
            self.ask_to_start_the_day(at);
        }
    }

    /// Switches to `config` and looks today's Uncategorized time up again in its rules.
    pub fn reload(&mut self, config: Config, now: i64) {
        let interval_seconds = interval_seconds(&config);
        if interval_seconds != self.interval_seconds {
            // With a shorter interval, the time since the last reading could look like Device off.
            self.track(now);
        }
        // What is stored so far was dated with the old boundary.
        let today = logical_date(now, &self.tz, self.config.settings.day_boundary);

        let settings = &config.settings;
        self.unsaved.extend(
            self.spans
                .reconfigure(interval_seconds, settings.day_boundary),
        );
        self.interval_seconds = interval_seconds;
        self.config = config;

        if let Some(today) = today {
            match self.reclassify(today, now) {
                Ok(spans) => info!(
                    spans,
                    "config reloaded, Uncategorized spans of today updated"
                ),
                Err(e) => error!("config reloaded, but today's spans could not be updated: {e}"),
            }
        }
        if let Err(e) = self.db.record_event(now, SystemEvent::ConfigReload) {
            error!("could not record the config reload: {e}");
        }
        self.plan_trigger = Some(Trigger {
            reason: PlanReason::ConfigReload,
            at: now,
        });
        self.plan_if_needed(now);
    }

    /// Looks the Uncategorized time of `today` up again in the rules. Returns how many stored
    /// spans changed.
    fn reclassify(&mut self, today: NaiveDate, now: i64) -> Result<usize, StorageError> {
        // First what is still in memory: saving it later would undo the change in the database.
        let rules = self.config.classifier();
        for span in &mut self.unsaved {
            if span.logical_date == today {
                span.reclassify(rules);
            }
        }
        if self.spans.open().is_some_and(|s| s.logical_date == today) {
            self.spans.reclassify_open(rules);
        }
        self.save(now);

        let rules = self.config.classifier();
        let mut changed = self.db.spans_on(today)?;
        changed.retain_mut(|span| span.reclassify(rules));
        self.db.save_spans(&changed)?;
        Ok(changed.len())
    }

    /// Carries out what the windows have asked for, oldest first. `now` reads the clock.
    /// If the database can't be used, what is left stays pending for the next time.
    fn run_commands(&mut self, now: impl Fn() -> i64) {
        let result = self.try_run_commands(now);
        if let Err(e) = &result
            && !self.commands_failing
        {
            // Once per streak: this runs every second.
            error!("could not carry out the pending commands, will try again: {e}");
        }
        self.commands_failing = result.is_err();
    }

    fn try_run_commands(&mut self, now: impl Fn() -> i64) -> Result<(), StorageError> {
        for pending in self.db.pending_commands()? {
            let id = pending.id;
            match self.result_of(&pending) {
                Ok((date, day)) => {
                    self.db.complete_command(id, now(), date, &day)?;
                    self.day_known = false;
                    self.update_day(now());
                    info!(id, command = ?pending.command, "command carried out");
                    self.plan_trigger = pending.command.ok().map(|command| Trigger {
                        reason: match command {
                            Command::StartDay { .. } => PlanReason::DayStart,
                            Command::EndWorkday { .. } => PlanReason::WorkEnd,
                            Command::Replan => PlanReason::Manual,
                        },
                        at: pending.created_at,
                    });
                    self.plan_if_needed(now());
                }
                Err(e) => {
                    self.db.fail_command(id, now(), &format!("{e:#}"))?;
                    warn!(id, command = ?pending.command, "command failed: {e:#}");
                }
            }
        }
        Ok(())
    }

    /// The day that `pending` changes, and what it becomes. The day is the one it was when the
    /// user asked: the command may have waited since before the day boundary.
    fn result_of(&self, pending: &PendingCommand) -> anyhow::Result<(NaiveDate, StoredDay)> {
        let command = pending.command.as_ref().map_err(Clone::clone)?;
        let at = pending.created_at;
        let date = logical_date(at, &self.tz, self.config.settings.day_boundary)
            .context("the time of the command is out of range")?;
        let stored = self.db.day_on(date).context("reading the day")?;
        Ok((date, commands::apply(command, at, date, stored)?))
    }

    /// Plans the rest of the day again, as the user asked at `at`.
    pub fn replan(&mut self, at: i64) {
        self.plan_trigger = Some(Trigger {
            reason: PlanReason::Manual,
            at,
        });
        self.plan_if_needed(at);
    }

    /// Saves the span still growing and records the stop.
    pub fn stop(&mut self, now: i64) {
        self.save(now);
        if let Err(e) = self.db.record_event(now, SystemEvent::AppStop) {
            error!("could not record the stop of the app: {e}");
        }
    }

    /// Takes readings, carries out commands and handles events until told to stop. `now` reads
    /// the clock.
    fn run(mut self, events: &Receiver<Event>, now: impl Fn() -> i64) {
        let mut next_tick = Instant::now();
        let mut next_commands = next_tick;
        let done = loop {
            let next = next_tick.min(next_commands);
            let wait = next.saturating_duration_since(Instant::now());
            match events.recv_timeout(wait) {
                Ok(Event::System { at, event }) => self.on_system_event(at, event),
                Ok(Event::WorkMode { at, on }) => {
                    self.set_work_mode(at, on);
                    // A click in the same second as the last reading only shows in the next one.
                    next_tick = next_tick.min(Instant::now() + Duration::from_secs(1));
                }
                Ok(Event::Replan { at }) => self.replan(at),
                Ok(Event::ReloadConfig(config)) => {
                    self.reload(*config, now());
                    // Don't sit out the rest of a longer interval.
                    next_tick = next_tick.min(Instant::now() + self.interval());
                }
                Ok(Event::Stop { at, done }) => {
                    self.stop(at);
                    break Some(done);
                }
                Err(RecvTimeoutError::Timeout) => {
                    if next_tick <= Instant::now() {
                        self.tick(now());
                        // After a sleep or a slow save, carry on from now instead of catching up.
                        next_tick = (next_tick + self.interval()).max(Instant::now());
                    }
                    if next_commands <= Instant::now() {
                        self.run_commands(&now);
                        next_commands = Instant::now() + COMMANDS_EVERY;
                    }
                }
                Err(RecvTimeoutError::Disconnected) => {
                    self.stop(now());
                    break None;
                }
            }
        };
        // Close the database before answering: the process may end right after that.
        drop(self);
        if let Some(done) = done {
            // Nobody is listening any more if stopping took too long.
            let _ = done.send(());
        }
    }
}

/// Time between two readings. Zero would mean reading without a pause, so it counts as one.
fn interval_seconds(config: &Config) -> u32 {
    config.settings.sample_interval_seconds.max(1)
}

/// Talks to the engine thread. The thread also stops once every handle is gone.
#[derive(Debug, Clone)]
pub struct EngineHandle {
    events: Sender<Event>,
}

impl EngineHandle {
    /// Passes on something that happened to the PC at `at`.
    pub fn system_event(&self, at: i64, event: SystemEvent) {
        if self.events.send(Event::System { at, event }).is_err() {
            error!("the engine is not running, so {event:?} is not recorded");
        }
    }

    /// Turns Work Mode on or off, as the user asked at `at`.
    pub fn set_work_mode(&self, at: i64, on: bool) {
        if self.events.send(Event::WorkMode { at, on }).is_err() {
            error!("the engine is not running, so Work Mode stays as it is");
        }
    }

    /// Plans the rest of the day again, as the user asked at `at`.
    pub fn replan(&self, at: i64) {
        if self.events.send(Event::Replan { at }).is_err() {
            error!("the engine is not running, so the plan stays as it is");
        }
    }

    /// Makes the engine use `config` from now on.
    pub fn reload_config(&self, config: Config) {
        if self
            .events
            .send(Event::ReloadConfig(Box::new(config)))
            .is_err()
        {
            error!("the engine is not running, so the config is not reloaded");
        }
    }

    /// Saves everything and ends the thread, waiting until that is done. Does nothing if the
    /// engine has already stopped.
    pub fn stop(&self, at: i64) {
        let (done, stopped) = mpsc::channel();
        if self.events.send(Event::Stop { at, done }).is_err() {
            return;
        }
        if stopped.recv_timeout(STOP_TIMEOUT) == Err(RecvTimeoutError::Timeout) {
            error!("the engine did not stop in time; the last minute may not be saved");
        }
    }
}

/// Runs `engine` on its own thread. `now` reads the clock, in UTC Unix seconds.
pub fn spawn<P, N, Tz>(
    engine: Engine<P, N, Tz>,
    now: impl Fn() -> i64 + Send + 'static,
) -> anyhow::Result<EngineHandle>
where
    P: ActivityProbe + Send + 'static,
    N: Notifier + Send + 'static,
    Tz: TimeZone + Send + 'static,
    Tz::Offset: Send,
{
    let (events, received) = mpsc::channel();
    thread::Builder::new()
        .name("engine".to_owned())
        .spawn(move || engine.run(&received, now))
        .context("starting the engine thread")?;
    Ok(EngineHandle { events })
}

#[cfg(test)]
#[path = "tests/engine.rs"]
mod tests;
