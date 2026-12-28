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
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicI64, Ordering};

    use chrono::{FixedOffset, NaiveDate, TimeDelta};
    use lifescheduler_core::activity::{AWAY, ActivityState, WORK};
    use lifescheduler_core::classify::UNCATEGORIZED;
    use lifescheduler_core::config::DEFAULT_CONFIG_TOML;
    use lifescheduler_core::day::DayType;
    use lifescheduler_core::spans::DEVICE_OFF;
    use lifescheduler_core::time::ClockTime;
    use lifescheduler_storage::{CommandOutcome, send_command};

    use super::*;
    use crate::platform::fake::{FakeNotifier, FakeProbe};
    use crate::platform::{ClickAction, Notification};

    type TestEngine = Engine<FakeProbe, FakeNotifier, FixedOffset>;

    const MINUTE: i64 = 60;
    const HOUR: i64 = 60 * MINUTE;
    const PROJECTS: &str = "Projects";

    /// UTC+1.
    fn tz() -> FixedOffset {
        FixedOffset::east_opt(3600).unwrap()
    }

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 26).unwrap()
    }

    /// 20:00 local time on 26 December 2026.
    fn eight_pm() -> i64 {
        tz().with_ymd_and_hms(2026, 12, 26, 20, 0, 0)
            .unwrap()
            .timestamp()
    }

    fn coding() -> FakeProbe {
        FakeProbe::using("Code.exe", "main.rs")
    }

    fn leetcode() -> FakeProbe {
        FakeProbe::using("firefox.exe", "Two Sum - LeetCode")
    }

    fn start_engine(db: Db, config: Config, probe: FakeProbe, now: i64) -> TestEngine {
        Engine::start(db, config, probe, FakeNotifier::default(), tz(), now).unwrap()
    }

    fn engine_with(db: Db, now: i64) -> TestEngine {
        start_engine(db, Config::built_in(), coding(), now)
    }

    fn engine(now: i64) -> TestEngine {
        engine_with(Db::open_in_memory().unwrap(), now)
    }

    /// Ticks every 2 s from `from` up to, not including, `to`.
    fn run_ticks(engine: &mut TestEngine, from: i64, to: i64) {
        let mut now = from;
        while now < to {
            engine.tick(now);
            now += 2;
        }
    }

    fn saved(engine: &TestEngine) -> Vec<Span> {
        engine.db.spans_on(today()).unwrap()
    }

    /// `(start, end, category)` of each saved span, with times relative to `t0`.
    fn saved_since(engine: &TestEngine, t0: i64) -> Vec<(i64, i64, String)> {
        saved(engine)
            .into_iter()
            .map(|s| (s.start_at - t0, s.end_at - t0, s.category))
            .collect()
    }

    fn row(start: i64, end: i64, category: &str) -> (i64, i64, String) {
        (start, end, category.to_owned())
    }

    fn temp_db(test: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "lifescheduler-engine-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("data.db")
    }

    #[test]
    fn ten_scripted_minutes_give_the_expected_spans() {
        let t0 = eight_pm();
        let mut engine = engine(t0);
        run_ticks(&mut engine, t0, t0 + 3 * MINUTE);
        engine.probe = leetcode();
        run_ticks(&mut engine, t0 + 3 * MINUTE, t0 + 4 * MINUTE);
        // The user walks off after 4 minutes and is back after 9 and a half.
        engine.probe.last_input = Some(t0 + 4 * MINUTE);
        run_ticks(&mut engine, t0 + 4 * MINUTE, t0 + 9 * MINUTE + 30);
        engine.probe = coding();
        run_ticks(&mut engine, t0 + 9 * MINUTE + 30, t0 + 10 * MINUTE + 2);
        engine.stop(t0 + 10 * MINUTE);

        let span = |start, end, state, category: &str, window: Option<(&str, &str)>, rule| Span {
            logical_date: today(),
            start_at: t0 + start,
            end_at: t0 + end,
            state,
            category: category.to_owned(),
            exe: window.map(|(exe, _)| exe.to_owned()),
            title: window.map(|(_, title)| title.to_owned()),
            rule: Option::<&str>::map(rule, str::to_owned),
        };
        let code = Some(("Code.exe", "main.rs"));
        let firefox = Some(("firefox.exe", "Two Sum - LeetCode"));
        let apps = Some("Projects apps");
        assert_eq!(
            saved(&engine),
            [
                span(0, 180, ActivityState::Active, PROJECTS, code, apps),
                span(
                    180,
                    240,
                    ActivityState::Active,
                    "LeetCode",
                    firefox,
                    Some("rule 1")
                ),
                span(240, 570, ActivityState::Away, AWAY, None, None),
                span(570, 600, ActivityState::Active, PROJECTS, code, apps),
            ]
        );
    }

    #[test]
    fn an_unchanged_span_is_saved_every_60_seconds() {
        let t0 = eight_pm();
        let mut engine = engine(t0);
        run_ticks(&mut engine, t0, t0 + 60);
        assert_eq!(saved_since(&engine, t0), []);
        engine.tick(t0 + 60);
        assert_eq!(saved_since(&engine, t0), [row(0, 60, PROJECTS)]);
        run_ticks(&mut engine, t0 + 62, t0 + 120);
        assert_eq!(saved_since(&engine, t0), [row(0, 60, PROJECTS)]);
        engine.tick(t0 + 120);
        assert_eq!(saved_since(&engine, t0), [row(0, 120, PROJECTS)]);
    }

    #[test]
    fn a_change_is_saved_at_once() {
        let t0 = eight_pm();
        let mut engine = engine(t0);
        run_ticks(&mut engine, t0, t0 + 10);
        engine.probe = leetcode();
        engine.tick(t0 + 10);
        assert_eq!(saved_since(&engine, t0), [row(0, 10, PROJECTS)]);
    }

    #[test]
    fn a_hibernate_becomes_device_off_without_losing_or_doubling_time() {
        let t0 = eight_pm();
        let mut engine = engine(t0);
        run_ticks(&mut engine, t0, t0 + MINUTE + 2);
        let awake = t0 + MINUTE + 3 * HOUR;
        // Right after waking up, the last input is still the one from before the sleep.
        engine.probe.last_input = Some(t0 + MINUTE);
        engine.tick(awake);
        engine.probe.last_input = None;
        run_ticks(&mut engine, awake + 2, awake + MINUTE + 2);
        engine.stop(awake + MINUTE);
        assert_eq!(
            saved_since(&engine, t0),
            [
                row(0, MINUTE, PROJECTS),
                row(MINUTE, awake - t0, DEVICE_OFF),
                row(awake - t0, awake - t0 + 2, AWAY),
                row(awake - t0 + 2, awake - t0 + MINUTE, PROJECTS),
            ]
        );
    }

    #[test]
    fn a_restart_counts_the_time_in_between_as_device_off() {
        let t0 = eight_pm();
        let mut first = engine(t0);
        run_ticks(&mut first, t0, t0 + 12);
        first.stop(t0 + 10);
        let mut second = engine_with(first.db, t0 + HOUR);
        run_ticks(&mut second, t0 + HOUR, t0 + HOUR + 12);
        second.stop(t0 + HOUR + 10);
        assert_eq!(
            saved_since(&second, t0),
            [
                row(0, 10, PROJECTS),
                row(10, HOUR, DEVICE_OFF),
                row(HOUR, HOUR + 10, PROJECTS),
            ]
        );
    }

    #[test]
    fn the_first_run_ever_starts_at_the_first_reading() {
        let t0 = eight_pm();
        let mut engine = engine(t0);
        run_ticks(&mut engine, t0, t0 + 12);
        engine.stop(t0 + 10);
        assert_eq!(saved_since(&engine, t0), [row(0, 10, PROJECTS)]);
    }

    #[test]
    fn spans_from_the_future_do_not_stop_tracking() {
        let t0 = eight_pm();
        let mut wrong_clock = engine(t0 + 5 * HOUR);
        run_ticks(&mut wrong_clock, t0 + 5 * HOUR, t0 + 5 * HOUR + 12);
        wrong_clock.stop(t0 + 5 * HOUR + 10);
        let mut engine = engine_with(wrong_clock.db, t0);
        run_ticks(&mut engine, t0, t0 + 12);
        engine.stop(t0 + 10);
        assert_eq!(saved_since(&engine, t0)[0], row(0, 10, PROJECTS));
    }

    #[test]
    fn start_and_stop_are_recorded_and_stop_saves_the_open_span() {
        let t0 = eight_pm();
        let mut engine = engine(t0);
        run_ticks(&mut engine, t0, t0 + 12);
        assert_eq!(saved_since(&engine, t0), []);
        engine.stop(t0 + 11);
        assert_eq!(saved_since(&engine, t0), [row(0, 10, PROJECTS)]);
        assert_eq!(
            engine.db.events_since(0).unwrap(),
            [(t0, SystemEvent::AppStart), (t0 + 11, SystemEvent::AppStop)]
        );
    }

    #[test]
    fn going_to_sleep_is_recorded_and_saves_the_open_span() {
        let t0 = eight_pm();
        let mut engine = engine(t0);
        run_ticks(&mut engine, t0, t0 + 12);
        engine.on_system_event(t0 + 11, SystemEvent::Suspend);
        assert_eq!(saved_since(&engine, t0), [row(0, 10, PROJECTS)]);
        assert_eq!(
            engine.db.events_since(t0 + 1).unwrap(),
            [(t0 + 11, SystemEvent::Suspend)]
        );
    }

    #[test]
    fn a_failed_save_is_retried_without_losing_spans() {
        let t0 = eight_pm();
        let mut engine = engine(t0);
        let read_only = |engine: &TestEngine, on: &str| {
            let sql = format!("PRAGMA query_only = {on}");
            engine.db.connection().execute_batch(&sql).unwrap();
        };
        read_only(&engine, "ON");
        run_ticks(&mut engine, t0, t0 + 10);
        engine.probe = leetcode();
        run_ticks(&mut engine, t0 + 10, t0 + 20);
        assert_eq!(saved_since(&engine, t0), []);
        read_only(&engine, "OFF");
        run_ticks(&mut engine, t0 + 20, t0 + 72);
        assert_eq!(
            saved_since(&engine, t0),
            [row(0, 10, PROJECTS), row(10, 70, "LeetCode")]
        );
    }

    #[test]
    fn a_failed_reading_is_skipped() {
        let t0 = eight_pm();
        let mut engine = engine(t0);
        run_ticks(&mut engine, t0, t0 + 10);
        engine.probe.broken = true;
        engine.tick(t0 + 10);
        engine.probe.broken = false;
        run_ticks(&mut engine, t0 + 12, t0 + 22);
        engine.stop(t0 + 20);
        assert_eq!(saved_since(&engine, t0), [row(0, 20, PROJECTS)]);
    }

    #[test]
    fn the_thread_tracks_until_it_is_told_to_stop_and_then_saves() {
        let path = temp_db("thread");
        let t0 = eight_pm();
        let mut config = Config::built_in();
        config.settings.sample_interval_seconds = 1;
        let engine = start_engine(Db::open(&path).unwrap(), config, coding(), t0);

        // The fake clock moves one second per reading and reports each time it is read.
        let clock = AtomicI64::new(t0);
        let (tick_tx, ticks) = mpsc::channel();
        let handle = spawn(engine, move || {
            let now = clock.fetch_add(1, Ordering::Relaxed);
            let _ = tick_tx.send(now);
            now
        })
        .unwrap();
        for _ in 0..2 {
            ticks
                .recv_timeout(Duration::from_secs(10))
                .expect("the engine should take a reading every second");
        }
        handle.system_event(t0 + 1, SystemEvent::Lock);
        handle.stop(t0 + 2);

        let db = Db::open(&path).unwrap();
        let spans = db.spans_on(today()).unwrap();
        assert_eq!(spans.len(), 1, "{spans:?}");
        assert_eq!(spans[0].start_at, t0);
        assert!(spans[0].end_at > t0);
        assert_eq!(
            db.events_since(0).unwrap(),
            [
                (t0, SystemEvent::AppStart),
                (t0 + 1, SystemEvent::Lock),
                (t0 + 2, SystemEvent::AppStop),
            ]
        );

        // Shutting down after Quit asks a second time; that must neither hang nor fail.
        handle.stop(t0 + 3);
        drop(db);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    fn obsidian() -> FakeProbe {
        FakeProbe::using("Obsidian.exe", "Notes")
    }

    /// The default config with one more rule: Obsidian belongs to Projects.
    fn config_with_obsidian() -> Config {
        let rule =
            "\n[[rule]]\nname = \"Obsidian\"\ncategory = \"Projects\"\nexe = [\"Obsidian.exe\"]\n";
        Config::from_toml_str(&format!("{DEFAULT_CONFIG_TOML}{rule}")).unwrap()
    }

    #[test]
    fn a_reload_changes_only_todays_uncategorized_time() {
        let t0 = eight_pm();
        let yesterday = today().pred_opt().unwrap();
        let span = |date, start_at, exe: &str, category: &str| Span {
            logical_date: date,
            start_at,
            end_at: start_at + MINUTE,
            state: ActivityState::Active,
            category: category.to_owned(),
            exe: Some(exe.to_owned()),
            title: Some("Notes".to_owned()),
            rule: None,
        };
        let before = [
            span(yesterday, t0 - 24 * HOUR, "Obsidian.exe", UNCATEGORIZED),
            span(today(), t0 - 3 * HOUR, "Obsidian.exe", UNCATEGORIZED),
            span(today(), t0 - 2 * HOUR, "Obsidian.exe", "Games"),
            span(today(), t0 - HOUR, "other.exe", UNCATEGORIZED),
        ];
        let mut db = Db::open_in_memory().unwrap();
        db.save_spans(&before).unwrap();
        let mut engine = engine_with(db, t0);

        engine.reload(config_with_obsidian(), t0);

        assert_eq!(engine.db.spans_on(yesterday).unwrap(), before[..1]);
        let moved = Span {
            category: PROJECTS.to_owned(),
            rule: Some("Obsidian".to_owned()),
            ..before[1].clone()
        };
        assert_eq!(
            saved(&engine),
            [moved, before[2].clone(), before[3].clone()]
        );
    }

    #[test]
    fn the_window_in_use_moves_to_the_new_category_and_stays_there() {
        let t0 = eight_pm();
        let mut engine = engine(t0);
        engine.probe = obsidian();
        run_ticks(&mut engine, t0, t0 + 62);
        assert_eq!(saved_since(&engine, t0), [row(0, 60, UNCATEGORIZED)]);
        engine.reload(config_with_obsidian(), t0 + 61);
        assert_eq!(saved_since(&engine, t0), [row(0, 60, PROJECTS)]);
        run_ticks(&mut engine, t0 + 62, t0 + 72);
        engine.probe = leetcode();
        engine.tick(t0 + 72);
        assert_eq!(saved_since(&engine, t0), [row(0, 72, PROJECTS)]);
    }

    #[test]
    fn spans_that_could_not_be_saved_are_reclassified_too() {
        let t0 = eight_pm();
        let mut engine = engine(t0);
        let read_only = |engine: &TestEngine, on: &str| {
            let sql = format!("PRAGMA query_only = {on}");
            engine.db.connection().execute_batch(&sql).unwrap();
        };
        read_only(&engine, "ON");
        engine.probe = obsidian();
        run_ticks(&mut engine, t0, t0 + 10);
        engine.probe = leetcode();
        run_ticks(&mut engine, t0 + 10, t0 + 20);
        engine.reload(config_with_obsidian(), t0 + 20);
        read_only(&engine, "OFF");
        engine.stop(t0 + 20);
        assert_eq!(
            saved_since(&engine, t0),
            [row(0, 10, PROJECTS), row(10, 18, "LeetCode")]
        );
    }

    #[test]
    fn a_reload_just_after_the_day_boundary_leaves_yesterday_alone() {
        // 04:00 on the 27th.
        let boundary = eight_pm() + 8 * HOUR;
        let mut engine = engine(boundary - 20);
        engine.probe = obsidian();
        run_ticks(&mut engine, boundary - 20, boundary);
        engine.reload(config_with_obsidian(), boundary + 1);
        run_ticks(&mut engine, boundary + 2, boundary + 12);
        engine.stop(boundary + 10);
        assert_eq!(
            engine.db.category_totals(today()).unwrap()[0].category,
            UNCATEGORIZED
        );
        let tomorrow = today().succ_opt().unwrap();
        let after = engine.db.spans_on(tomorrow).unwrap();
        assert_eq!(after.last().unwrap().category, PROJECTS);
    }

    #[test]
    fn a_shorter_interval_does_not_turn_the_last_seconds_into_device_off() {
        let t0 = eight_pm();
        let mut config = Config::built_in();
        config.settings.sample_interval_seconds = 10;
        let db = Db::open_in_memory().unwrap();
        let mut engine = start_engine(db, config, coding(), t0);
        engine.tick(t0);
        engine.tick(t0 + 10);
        engine.reload(Config::built_in(), t0 + 18);
        assert_eq!(engine.interval(), Duration::from_secs(2));
        engine.tick(t0 + 20);
        engine.stop(t0 + 20);
        assert_eq!(saved_since(&engine, t0), [row(0, 20, PROJECTS)]);
    }

    #[test]
    fn a_new_day_boundary_applies_from_the_reload_on() {
        let t0 = eight_pm();
        let mut engine = engine(t0);
        run_ticks(&mut engine, t0, t0 + 12);
        let mut config = Config::built_in();
        // At 20:00 that day has not begun yet, so it is still the day before.
        config.settings.day_boundary = ClockTime::parse("21:00").unwrap();
        engine.reload(config, t0 + 11);
        run_ticks(&mut engine, t0 + 12, t0 + 22);
        engine.stop(t0 + 20);
        assert_eq!(saved_since(&engine, t0), [row(0, 10, PROJECTS)]);
        let after = engine.db.spans_on(today().pred_opt().unwrap()).unwrap();
        assert_eq!(after.len(), 1);
        assert_eq!((after[0].start_at - t0, after[0].end_at - t0), (10, 20));
    }

    #[test]
    fn a_reload_is_recorded() {
        let t0 = eight_pm();
        let mut engine = engine(t0);
        engine.reload(Config::built_in(), t0 + 5);
        assert_eq!(
            engine.db.events_since(t0 + 1).unwrap(),
            [(t0 + 5, SystemEvent::ConfigReload)]
        );
    }

    #[test]
    fn the_thread_switches_to_a_reloaded_config() {
        let path = temp_db("reload");
        let t0 = eight_pm();
        // Without the reload, the second reading would only come after a minute.
        let mut slow = Config::built_in();
        slow.settings.sample_interval_seconds = 60;
        let engine = start_engine(Db::open(&path).unwrap(), slow, obsidian(), t0);
        let clock = AtomicI64::new(t0);
        let (tick_tx, ticks) = mpsc::channel();
        let handle = spawn(engine, move || {
            let now = clock.fetch_add(1, Ordering::Relaxed);
            let _ = tick_tx.send(now);
            now
        })
        .unwrap();
        let next_reading = || ticks.recv_timeout(Duration::from_secs(10));
        next_reading().expect("a reading at the start");
        let mut fast = config_with_obsidian();
        fast.settings.sample_interval_seconds = 1;
        handle.reload_config(fast);
        // The reload reads the clock once itself.
        for _ in 0..3 {
            next_reading().expect("readings should follow every second after the reload");
        }
        handle.stop(t0 + 10);

        let db = Db::open(&path).unwrap();
        let spans = db.spans_on(today()).unwrap();
        assert_eq!(spans.len(), 1, "{spans:?}");
        assert_eq!(spans[0].category, PROJECTS);
        drop(db);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    fn start_day(day_type: DayType) -> Command {
        Command::StartDay {
            day_type,
            priority: None,
            work_done: false,
        }
    }

    const END_WORKDAY: Command = Command::EndWorkday { priority: None };

    fn day(day_type: DayType, started_at: i64, work_ended_at: Option<i64>) -> StoredDay {
        StoredDay {
            day_type,
            priority: None,
            started_at,
            work_ended_at,
        }
    }

    /// `(processed_at, error)` of every command, oldest first.
    fn outcomes(engine: &TestEngine) -> Vec<(Option<i64>, Option<String>)> {
        let mut stmt = engine
            .db
            .connection()
            .prepare("SELECT processed_at, error FROM command ORDER BY id")
            .unwrap();
        stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    fn failed(at: i64, error: &str) -> (Option<i64>, Option<String>) {
        (Some(at), Some(error.to_owned()))
    }

    #[test]
    fn commands_count_from_when_the_user_asked_not_from_when_they_are_read() {
        let t0 = eight_pm();
        let mut engine = engine(t0);
        engine
            .db
            .add_command(t0, &start_day(DayType::Workday))
            .unwrap();
        engine.run_commands(|| t0 + 1);
        assert_eq!(
            engine.db.day_on(today()).unwrap(),
            Some(day(DayType::Workday, t0, None))
        );
        engine.db.add_command(t0 + 60, &END_WORKDAY).unwrap();
        engine.run_commands(|| t0 + 61);
        assert_eq!(
            engine.db.day_on(today()).unwrap(),
            Some(day(DayType::Workday, t0, Some(t0 + 60)))
        );
        assert_eq!(
            outcomes(&engine),
            [(Some(t0 + 1), None), (Some(t0 + 61), None)]
        );
    }

    #[test]
    fn a_failing_command_keeps_its_error_and_does_not_block_the_next_one() {
        let t0 = eight_pm();
        let mut engine = engine(t0);
        let add = |engine: &mut TestEngine, at, command| {
            engine.db.add_command(at, &command).unwrap();
        };
        add(&mut engine, t0, start_day(DayType::Workday));
        add(&mut engine, t0 + 1, start_day(DayType::Weekend));
        add(&mut engine, t0 + 2, Command::Replan);
        engine
            .db
            .connection()
            .execute_batch(
                "INSERT INTO command (created_at, kind, payload) VALUES (1, 'make_tea', '{}')",
            )
            .unwrap();
        add(&mut engine, t0 + 3, END_WORKDAY);

        engine.run_commands(|| t0 + 5);

        assert_eq!(
            engine.db.day_on(today()).unwrap(),
            Some(day(DayType::Workday, t0, Some(t0 + 3)))
        );
        assert_eq!(
            outcomes(&engine),
            [
                (Some(t0 + 5), None),
                failed(t0 + 5, "the day has already been started"),
                (Some(t0 + 5), None),
                failed(t0 + 5, "unknown command \"make_tea\""),
                (Some(t0 + 5), None),
            ]
        );
    }

    #[test]
    fn a_command_is_carried_out_once_even_after_a_restart() {
        let t0 = eight_pm();
        let mut first = engine(t0);
        first
            .db
            .add_command(t0, &start_day(DayType::Weekend))
            .unwrap();
        first.run_commands(|| t0 + 1);
        first.run_commands(|| t0 + 2);
        let mut second = engine_with(first.db, t0 + 3);
        second.run_commands(|| t0 + 4);
        assert_eq!(outcomes(&second), [(Some(t0 + 1), None)]);
    }

    #[test]
    fn a_command_from_just_before_the_day_boundary_belongs_to_the_old_day() {
        // 04:00 on the 27th.
        let boundary = eight_pm() + 8 * HOUR;
        let mut engine = engine(boundary - 20);
        for at in [boundary - 1, boundary] {
            engine
                .db
                .add_command(at, &start_day(DayType::Weekend))
                .unwrap();
        }
        engine.run_commands(|| boundary + 1);
        for (date, at) in [
            (today(), boundary - 1),
            (today().succ_opt().unwrap(), boundary),
        ] {
            assert_eq!(
                engine.db.day_on(date).unwrap(),
                Some(day(DayType::Weekend, at, None))
            );
        }
    }

    #[test]
    fn a_command_whose_result_cannot_be_saved_is_tried_again() {
        let t0 = eight_pm();
        let mut engine = engine(t0);
        for command in [Command::Replan, start_day(DayType::Workday), END_WORKDAY] {
            engine.db.add_command(t0, &command).unwrap();
        }
        let read_only = |engine: &TestEngine, on: &str| {
            let sql = format!("PRAGMA query_only = {on}");
            engine.db.connection().execute_batch(&sql).unwrap();
        };
        read_only(&engine, "ON");
        engine.run_commands(|| t0 + 1);
        assert_eq!(
            outcomes(&engine),
            [(None, None), (None, None), (None, None)]
        );
        read_only(&engine, "OFF");
        engine.run_commands(|| t0 + 2);
        assert_eq!(
            outcomes(&engine),
            [
                failed(t0 + 2, "the day has not been started yet"),
                (Some(t0 + 2), None),
                (Some(t0 + 2), None),
            ]
        );
    }

    #[test]
    fn the_thread_carries_out_commands_between_two_readings() {
        let path = temp_db("commands");
        let t0 = eight_pm();
        let mut slow = Config::built_in();
        slow.settings.sample_interval_seconds = 60;
        let engine = start_engine(Db::open(&path).unwrap(), slow, coding(), t0);
        let handle = spawn(engine, move || t0 + 5).unwrap();
        let window = Db::open_read_only(&path).unwrap();
        // One after the other, so the second one can't be found by the first look.
        for (at, command, expected) in [
            (
                t0,
                start_day(DayType::Workday),
                day(DayType::Workday, t0, None),
            ),
            (t0 + 1, END_WORKDAY, day(DayType::Workday, t0, Some(t0 + 1))),
        ] {
            send_command(&path, at, &command).unwrap();
            let give_up = Instant::now() + Duration::from_secs(10);
            while window.day_on(today()).unwrap().as_ref() != Some(&expected) {
                assert!(Instant::now() < give_up, "{command:?} was not carried out");
                thread::sleep(Duration::from_millis(20));
            }
        }
        handle.stop(t0 + 10);
        drop(window);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn an_interval_of_zero_counts_as_one_second() {
        let mut config = Config::built_in();
        config.settings.sample_interval_seconds = 0;
        let db = Db::open_in_memory().unwrap();
        let engine = start_engine(db, config, coding(), eight_pm());
        assert_eq!(engine.interval(), Duration::from_secs(1));
    }

    /// Carries out a start of the day as `day_type`, asked for at `at`.
    fn start_the_day(engine: &mut TestEngine, day_type: DayType, at: i64) {
        engine.db.add_command(at, &start_day(day_type)).unwrap();
        engine.run_commands(|| at + 1);
    }

    /// How many notifications have been shown since the last call.
    fn new_prompts(engine: &TestEngine) -> usize {
        engine.notifier.shown.borrow_mut().drain(..).count()
    }

    #[test]
    fn starting_the_app_asks_the_user_to_start_the_day() {
        let engine = engine(eight_pm());
        let shown = engine.notifier.shown.borrow();
        assert_eq!(shown.len(), 1, "{shown:?}");
        assert!(
            matches!(
                &shown[0],
                Notification {
                    title,
                    on_click: ClickAction::OpenStartDay,
                    tag: Some(_),
                    ..
                } if title == "Ready to start your day?"
            ),
            "{shown:?}"
        );
    }

    #[test]
    fn waking_up_and_unlocking_on_a_new_day_asks_exactly_once() {
        let t0 = eight_pm();
        let mut engine = engine(t0);
        start_the_day(&mut engine, DayType::Weekend, t0 + 1);
        new_prompts(&engine);
        let morning = t0 + 13 * HOUR;
        engine.on_system_event(morning, SystemEvent::Resume);
        engine.on_system_event(morning + 5, SystemEvent::Unlock);
        assert_eq!(new_prompts(&engine), 1);
    }

    #[test]
    fn every_unlock_and_wake_up_asks_until_the_day_is_started() {
        let t0 = eight_pm();
        let mut engine = engine(t0);
        assert_eq!(new_prompts(&engine), 1);
        for (at, event) in [
            (t0 + HOUR, SystemEvent::Unlock),
            (t0 + 2 * HOUR, SystemEvent::Resume),
            (t0 + 3 * HOUR, SystemEvent::Logon),
        ] {
            engine.on_system_event(at, event);
            assert_eq!(new_prompts(&engine), 1, "{event:?}");
        }
        start_the_day(&mut engine, DayType::Weekend, t0 + 4 * HOUR);
        for event in [SystemEvent::Unlock, SystemEvent::Resume, SystemEvent::Logon] {
            engine.on_system_event(t0 + 5 * HOUR, event);
            assert_eq!(new_prompts(&engine), 0, "{event:?}");
        }
    }

    #[test]
    fn other_events_do_not_ask() {
        let t0 = eight_pm();
        let mut engine = engine(t0);
        new_prompts(&engine);
        for event in [
            SystemEvent::Lock,
            SystemEvent::Suspend,
            SystemEvent::Logoff,
            SystemEvent::ConfigReload,
        ] {
            engine.on_system_event(t0 + HOUR, event);
        }
        assert_eq!(new_prompts(&engine), 0);
    }

    #[test]
    fn a_locked_screen_puts_the_question_off_until_the_unlock() {
        let t0 = eight_pm();
        let mut probe = coding();
        probe.locked = true;
        let mut engine = start_engine(Db::open_in_memory().unwrap(), Config::built_in(), probe, t0);
        engine.on_system_event(t0 + 2, SystemEvent::Resume);
        assert_eq!(new_prompts(&engine), 0);
        // The lock state may still be the old one when the event arrives.
        engine.on_system_event(t0 + 5, SystemEvent::Unlock);
        assert_eq!(new_prompts(&engine), 1);
    }

    #[test]
    fn a_question_that_could_not_be_shown_is_asked_at_the_next_unlock() {
        let t0 = eight_pm();
        let notifier = FakeNotifier {
            broken: true,
            ..FakeNotifier::default()
        };
        let db = Db::open_in_memory().unwrap();
        let mut engine =
            Engine::start(db, Config::built_in(), coding(), notifier, tz(), t0).unwrap();
        assert_eq!(new_prompts(&engine), 1);
        run_ticks(&mut engine, t0, t0 + 12);
        engine.notifier.broken = false;
        engine.on_system_event(t0 + 12, SystemEvent::Unlock);
        assert_eq!(new_prompts(&engine), 1);
        engine.stop(t0 + 12);
        assert_eq!(saved_since(&engine, t0), [row(0, 10, PROJECTS)]);
    }

    #[test]
    fn a_restart_remembers_that_the_day_was_started() {
        let t0 = eight_pm();
        let mut first = engine(t0);
        start_the_day(&mut first, DayType::Weekend, t0);
        first.stop(t0 + 10);
        let mut second = engine_with(first.db, t0 + HOUR);
        second.on_system_event(t0 + 2 * HOUR, SystemEvent::Unlock);
        assert_eq!(new_prompts(&second), 0);
    }

    #[test]
    fn a_day_that_cannot_be_read_does_not_stop_tracking_and_nobody_is_asked() {
        let t0 = eight_pm();
        let db = Db::open_in_memory().unwrap();
        db.connection()
            .execute_batch(
                "PRAGMA ignore_check_constraints = ON;
                 INSERT INTO day (logical_date, day_type, started_at)
                 VALUES ('2026-12-26', 'nonsense', 1);",
            )
            .unwrap();
        let mut engine = engine_with(db, t0);
        run_ticks(&mut engine, t0, t0 + 12);
        engine.on_system_event(t0 + 12, SystemEvent::Unlock);
        assert_eq!(new_prompts(&engine), 0);
        engine.stop(t0 + 12);
        assert_eq!(saved_since(&engine, t0), [row(0, 10, PROJECTS)]);
        // Once it can be read again, everything goes on as usual.
        engine
            .db
            .connection()
            .execute_batch("DELETE FROM day")
            .unwrap();
        engine.on_system_event(t0 + 20, SystemEvent::Unlock);
        assert_eq!(new_prompts(&engine), 1);
    }

    /// The category of ten minutes without input, ending at `to`.
    fn idle_category(engine: &mut TestEngine, to: i64) -> String {
        engine.probe.last_input = Some(to - 10 * MINUTE);
        run_ticks(engine, to - 10 * MINUTE, to);
        engine.stop(to);
        saved(engine).last().unwrap().category.clone()
    }

    #[test]
    fn idle_time_counts_as_work_while_a_workday_is_running() {
        let t0 = eight_pm() - 6 * HOUR;
        let mut engine = engine(t0);
        assert_eq!(idle_category(&mut engine, t0 + 10 * MINUTE), AWAY);
        start_the_day(&mut engine, DayType::Workday, t0 + 10 * MINUTE);
        assert_eq!(idle_category(&mut engine, t0 + 20 * MINUTE), WORK);
        let mut restarted = engine_with(engine.db, t0 + 20 * MINUTE);
        assert_eq!(idle_category(&mut restarted, t0 + 30 * MINUTE), WORK);
        restarted
            .db
            .add_command(t0 + 30 * MINUTE, &END_WORKDAY)
            .unwrap();
        restarted.run_commands(|| t0 + 30 * MINUTE);
        assert_eq!(idle_category(&mut restarted, t0 + 40 * MINUTE), AWAY);
    }

    #[test]
    fn whether_the_day_needs_a_start_is_reported_when_it_changes() {
        let t0 = eight_pm();
        let (reports, reported) = mpsc::channel();
        let new_reports = || reported.try_iter().collect::<Vec<bool>>();
        let mut engine =
            engine(t0).on_status(move |status| reports.send(status.needs_start).unwrap());
        assert_eq!(new_reports(), [true]);
        run_ticks(&mut engine, t0, t0 + 10);
        assert!(new_reports().is_empty());
        start_the_day(&mut engine, DayType::Weekend, t0 + 10);
        run_ticks(&mut engine, t0 + 12, t0 + 20);
        assert_eq!(new_reports(), [false]);
        // 04:00 on the 27th.
        let boundary = t0 + 8 * HOUR;
        engine.tick(boundary - 1);
        assert!(new_reports().is_empty());
        engine.tick(boundary);
        assert_eq!(new_reports(), [true]);
    }

    #[test]
    fn a_started_day_is_reported_as_such_from_the_beginning() {
        let t0 = eight_pm();
        let mut first = engine(t0);
        start_the_day(&mut first, DayType::Weekend, t0);
        let (reports, reported) = mpsc::channel();
        let _second = engine_with(first.db, t0 + 10)
            .on_status(move |status| reports.send(status.needs_start).unwrap());
        assert_eq!(reported.try_iter().collect::<Vec<bool>>(), [false]);
    }

    /// `(start, end)` of every Work Mode session, with times relative to `t0`.
    fn sessions(db: &Db, t0: i64) -> Vec<(i64, Option<i64>)> {
        let mut stmt = db
            .connection()
            .prepare("SELECT start_at - ?1, end_at - ?1 FROM work_mode_session ORDER BY id")
            .unwrap();
        stmt.query_map([t0], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    /// No reminders at all.
    const NEVER: [i64; 0] = [];

    /// Ticks every 2 s from `from` up to, not including, `to`. Returns how many seconds after
    /// `t0` the user was asked whether they are still working.
    fn reminders(engine: &mut TestEngine, t0: i64, from: i64, to: i64) -> Vec<i64> {
        let mut asked = Vec::new();
        engine.notifier.shown.borrow_mut().clear();
        for now in (from..to).step_by(2) {
            engine.tick(now);
            for shown in engine.notifier.shown.borrow_mut().drain(..) {
                assert_eq!(shown.title, "Still working?");
                asked.push(now - t0);
            }
        }
        asked
    }

    /// Makes every write to the database fail, or work again.
    fn set_read_only(engine: &TestEngine, on: bool) {
        engine
            .db
            .connection()
            .pragma_update(None, "query_only", on)
            .unwrap();
    }

    #[test]
    fn work_mode_counts_as_work_exactly_while_it_is_on() {
        let t0 = eight_pm();
        let mut engine = engine(t0);
        run_ticks(&mut engine, t0, t0 + 61);
        engine.set_work_mode(t0 + 61, true);
        run_ticks(&mut engine, t0 + 62, t0 + 125);
        engine.set_work_mode(t0 + 125, false);
        run_ticks(&mut engine, t0 + 126, t0 + 181);
        engine.stop(t0 + 181);
        assert_eq!(
            saved_since(&engine, t0),
            [
                row(0, 61, PROJECTS),
                row(61, 125, WORK),
                row(125, 180, PROJECTS),
            ]
        );
        assert_eq!(saved(&engine)[1].state, ActivityState::WorkMode);
        assert_eq!(sessions(&engine.db, t0), [(61, Some(125))]);
    }

    #[test]
    fn a_locked_and_idle_pc_counts_as_work_in_work_mode_before_the_day_is_started() {
        let t0 = eight_pm();
        let mut engine = engine(t0);
        engine.set_work_mode(t0, true);
        engine.probe.locked = true;
        engine.probe.last_input = Some(t0);
        run_ticks(&mut engine, t0 + 2, t0 + 20 * MINUTE + 2);
        engine.stop(t0 + 20 * MINUTE);
        assert_eq!(saved_since(&engine, t0), [row(0, 20 * MINUTE, WORK)]);
    }

    #[test]
    fn switching_to_the_same_state_again_changes_nothing() {
        let t0 = eight_pm();
        let mut engine = engine(t0);
        engine.set_work_mode(t0, false);
        assert_eq!(sessions(&engine.db, t0), []);
        engine.set_work_mode(t0 + 10, true);
        engine.set_work_mode(t0 + 12, true);
        assert_eq!(sessions(&engine.db, t0), [(10, None)]);
        engine.set_work_mode(t0 + 20, false);
        engine.set_work_mode(t0 + 22, false);
        assert_eq!(sessions(&engine.db, t0), [(10, Some(20))]);
    }

    #[test]
    fn work_mode_asks_every_hour_whether_the_user_is_still_working() {
        let t0 = eight_pm();
        let mut engine = engine(t0);
        assert_eq!(reminders(&mut engine, t0, t0, t0 + 2 * HOUR), NEVER);
        let on = t0 + 2 * HOUR;
        engine.set_work_mode(on, true);
        assert_eq!(
            reminders(&mut engine, on, on, on + 2 * HOUR + 30 * MINUTE),
            [HOUR, 2 * HOUR]
        );
        engine.set_work_mode(on + 2 * HOUR + 30 * MINUTE, false);
        let off = on + 2 * HOUR + 30 * MINUTE;
        assert_eq!(reminders(&mut engine, on, off, off + 2 * HOUR), NEVER);
        // The hour starts again when it is turned on again.
        let again = off + 2 * HOUR;
        engine.set_work_mode(again, true);
        assert_eq!(
            reminders(&mut engine, again, again, again + HOUR + MINUTE),
            [HOUR]
        );
    }

    #[test]
    fn the_reminder_says_since_when_and_opens_today() {
        let t0 = eight_pm();
        let mut engine = engine(t0);
        engine.set_work_mode(t0 + 5 * MINUTE, true);
        new_prompts(&engine);
        run_ticks(&mut engine, t0 + 5 * MINUTE, t0 + 66 * MINUTE);
        let shown = engine.notifier.shown.borrow();
        assert_eq!(shown.len(), 1, "{shown:?}");
        assert_eq!(shown[0].title, "Still working?");
        assert!(shown[0].body.contains("20:05"), "{shown:?}");
        assert_eq!(shown[0].on_click, ClickAction::OpenToday);
        assert!(shown[0].tag.is_some());
    }

    #[test]
    fn the_time_between_reminders_comes_from_the_config() {
        let t0 = eight_pm();
        let mut engine = engine(t0);
        engine.set_work_mode(t0, true);
        let mut config = Config::built_in();
        config.work_mode.still_working_reminder_minutes = 20;
        engine.reload(config.clone(), t0 + 2);
        assert_eq!(
            reminders(&mut engine, t0, t0 + 2, t0 + 50 * MINUTE),
            [20 * MINUTE, 40 * MINUTE]
        );
        config.work_mode.still_working_reminder_minutes = 0;
        engine.reload(config, t0 + 50 * MINUTE);
        assert_eq!(
            reminders(&mut engine, t0, t0 + 50 * MINUTE, t0 + 3 * HOUR),
            NEVER
        );
    }

    #[test]
    fn a_reminder_that_cannot_be_shown_is_not_repeated_until_the_next_hour() {
        let t0 = eight_pm();
        let mut engine = engine(t0);
        engine.set_work_mode(t0, true);
        engine.notifier.broken = true;
        assert_eq!(reminders(&mut engine, t0, t0, t0 + 90 * MINUTE), [HOUR]);
        engine.stop(t0 + 90 * MINUTE);
        assert_eq!(saved_since(&engine, t0), [row(0, 90 * MINUTE - 2, WORK)]);
    }

    #[test]
    fn a_restart_on_the_same_day_keeps_work_mode_on() {
        let t0 = eight_pm();
        let mut first = engine(t0);
        first.set_work_mode(t0, true);
        run_ticks(&mut first, t0 + 2, t0 + 12);
        first.stop(t0 + 10);

        let back = t0 + 30 * MINUTE;
        let mut second = engine_with(first.db, back);
        assert_eq!(reminders(&mut second, t0, back, t0 + HOUR + MINUTE), [HOUR]);
        second.stop(t0 + HOUR + MINUTE);
        // Nobody knows what happened while the app was not running.
        assert_eq!(
            saved_since(&second, t0),
            [
                row(0, 10, WORK),
                row(10, 30 * MINUTE, DEVICE_OFF),
                row(30 * MINUTE, 61 * MINUTE - 2, WORK),
            ]
        );
        assert_eq!(sessions(&second.db, t0), [(0, None)]);
    }

    #[test]
    fn after_more_than_an_hour_off_the_user_is_asked_once_right_away() {
        let t0 = eight_pm();
        let mut first = engine(t0);
        first.set_work_mode(t0, true);
        first.stop(t0 + 2);
        let back = t0 + 3 * HOUR + 30 * MINUTE;
        let mut second = engine_with(first.db, back);
        assert_eq!(
            reminders(&mut second, t0, back, t0 + 4 * HOUR + MINUTE),
            [back - t0, 4 * HOUR]
        );
    }

    /// Checks that Work Mode from yesterday is gone at `morning`, after the app last tracked
    /// something at `last_seen`.
    fn assert_work_mode_forgotten(engine: &mut TestEngine, t0: i64, last_seen: i64, morning: i64) {
        assert_eq!(
            reminders(engine, t0, morning, morning + HOUR + MINUTE),
            NEVER
        );
        engine.stop(morning + HOUR + MINUTE);
        assert_eq!(
            sessions(&engine.db, t0),
            [(0, Some(last_seen - t0))],
            "sessions"
        );
        let tomorrow = today().succ_opt().unwrap();
        let categories: Vec<_> = engine
            .db
            .spans_on(tomorrow)
            .unwrap()
            .into_iter()
            .map(|span| span.category)
            .collect();
        assert_eq!(categories, [DEVICE_OFF, PROJECTS]);
    }

    #[test]
    fn starting_the_app_on_the_next_day_forgets_work_mode_and_asks_to_start_the_day() {
        let t0 = eight_pm();
        let mut first = engine(t0);
        first.set_work_mode(t0, true);
        run_ticks(&mut first, t0 + 2, t0 + 12);
        first.stop(t0 + 10);

        let morning = t0 + 13 * HOUR;
        let mut second = engine_with(first.db, morning);
        {
            let shown = second.notifier.shown.borrow();
            assert_eq!(shown.len(), 1, "{shown:?}");
            assert_eq!(shown[0].on_click, ClickAction::OpenStartDay);
        }
        assert_work_mode_forgotten(&mut second, t0, t0 + 10, morning);
    }

    #[test]
    fn waking_up_on_the_next_day_forgets_work_mode_and_asks_to_start_the_day() {
        let t0 = eight_pm();
        let mut engine = engine(t0);
        engine.set_work_mode(t0, true);
        run_ticks(&mut engine, t0 + 2, t0 + 12);
        new_prompts(&engine);

        let morning = t0 + 13 * HOUR;
        engine.on_system_event(morning, SystemEvent::Resume);
        engine.on_system_event(morning, SystemEvent::Unlock);
        assert_eq!(new_prompts(&engine), 1);
        assert_work_mode_forgotten(&mut engine, t0, t0 + 10, morning);
    }

    #[test]
    fn turning_work_mode_on_right_after_waking_up_on_the_next_day_starts_a_new_session() {
        let t0 = eight_pm();
        let mut engine = engine(t0);
        engine.set_work_mode(t0, true);
        run_ticks(&mut engine, t0 + 2, t0 + 12);
        let morning = t0 + 13 * HOUR;
        engine.set_work_mode(morning, true);
        run_ticks(&mut engine, morning + 2, morning + 12);
        assert_eq!(sessions(&engine.db, t0), [(0, Some(10)), (13 * HOUR, None)]);
    }

    #[test]
    fn work_mode_stays_on_past_the_day_boundary_while_the_app_is_running() {
        // 04:00 on the 27th.
        let boundary = eight_pm() + 8 * HOUR;
        let on = boundary - 10 * MINUTE;
        let mut first = engine(on);
        first.set_work_mode(on, true);
        run_ticks(&mut first, on + 2, boundary + 10);
        // A short pause is not the end of a meeting, nor is a quick restart.
        let later = boundary + 4 * MINUTE;
        run_ticks(&mut first, later, later + 12);
        first.stop(later + 10);
        let mut second = engine_with(first.db, later + 2 * MINUTE);
        run_ticks(&mut second, later + 2 * MINUTE, later + 3 * MINUTE);
        assert_eq!(sessions(&second.db, on), [(0, None)]);
        assert!(second.day.work_mode());
    }

    #[test]
    fn a_switch_that_cannot_be_saved_does_not_happen() {
        let t0 = eight_pm();
        let mut engine = engine(t0);
        for (at, on) in [(t0, true), (t0 + 20, false)] {
            set_read_only(&engine, true);
            engine.set_work_mode(at, on);
            assert_eq!(engine.day.work_mode(), !on);
            set_read_only(&engine, false);
            engine.set_work_mode(at + 10, on);
            assert_eq!(engine.day.work_mode(), on);
        }
        assert_eq!(sessions(&engine.db, t0), [(10, Some(30))]);
    }

    #[test]
    fn work_mode_is_reported_when_it_changes() {
        let t0 = eight_pm();
        let (reports, reported) = mpsc::channel();
        let new_reports = || reported.try_iter().collect::<Vec<bool>>();
        let mut first = engine(t0).on_status(move |status| reports.send(status.work_mode).unwrap());
        assert_eq!(new_reports(), [false]);
        first.set_work_mode(t0 + 1, true);
        run_ticks(&mut first, t0 + 2, t0 + 10);
        assert_eq!(new_reports(), [true]);
        first.set_work_mode(t0 + 10, false);
        assert_eq!(new_reports(), [false]);
        first.set_work_mode(t0 + 12, true);
        assert_eq!(new_reports(), [true]);
        // Forgotten on the next day; the new day is reported too.
        first.tick(t0 + 13 * HOUR);
        assert_eq!(new_reports().last(), Some(&false));

        first.set_work_mode(t0 + 13 * HOUR + 2, true);
        let (reports, reported) = mpsc::channel();
        let _second = engine_with(first.db, t0 + 14 * HOUR)
            .on_status(move |status| reports.send(status.work_mode).unwrap());
        assert_eq!(reported.try_iter().collect::<Vec<bool>>(), [true]);
    }

    #[test]
    fn the_thread_switches_work_mode_without_waiting_for_the_next_reading() {
        let path = temp_db("work-mode");
        let t0 = eight_pm();
        let mut slow = Config::built_in();
        slow.settings.sample_interval_seconds = 60;
        let engine = start_engine(Db::open(&path).unwrap(), slow, coding(), t0);
        let handle = spawn(engine, move || t0).unwrap();
        handle.set_work_mode(t0 + 10, true);
        handle.set_work_mode(t0 + 40, false);
        handle.stop(t0 + 50);
        let db = Db::open_read_only(&path).unwrap();
        assert_eq!(sessions(&db, t0), [(10, Some(40))]);
        let work = db.category_totals(today()).unwrap();
        assert!(
            work.iter().any(|t| t.category == WORK && t.seconds == 30),
            "{work:?}"
        );
        drop(db);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// `hour`:`minute` local time on the test day; hours from 24 on are after midnight.
    fn clock(hour: i64, minute: i64) -> i64 {
        eight_pm() + (hour - 20) * HOUR + minute * MINUTE
    }

    /// An engine with a workday that was started at `at` and is still going on.
    fn workday_since(at: i64) -> TestEngine {
        let mut engine = engine(at);
        start_the_day(&mut engine, DayType::Workday, at);
        engine
    }

    /// Ticks every minute from `from` up to, not including, `to`. Returns when the user was asked
    /// whether the workday has ended, as `HH:MM`.
    fn asked(engine: &mut TestEngine, from: i64, to: i64) -> Vec<String> {
        let mut times = Vec::new();
        engine.notifier.shown.borrow_mut().clear();
        for now in (from..to).step_by(60) {
            engine.tick(now);
            for shown in engine.notifier.shown.borrow_mut().drain(..) {
                if shown.title == "Has your workday ended?" {
                    times.push(local_clock_time(now, &tz()).unwrap().to_string());
                }
            }
        }
        times
    }

    /// When the workday of the test day ended.
    fn work_ended_at(engine: &TestEngine) -> Option<i64> {
        engine.db.day_on(today()).unwrap().unwrap().work_ended_at
    }

    /// The built-in config with a workday that ends by itself only late at night.
    fn late_config() -> Config {
        let mut config = Config::built_in();
        config.wfh.work_end_latest = ClockTime::parse("23:30").unwrap();
        config
    }

    #[test]
    fn a_workday_asks_every_hour_from_18_00_until_it_ends_by_itself() {
        let mut engine = workday_since(clock(10, 0));
        assert_eq!(
            asked(&mut engine, clock(10, 1), clock(27, 59)),
            ["18:00", "19:00", "20:00"]
        );
        assert_eq!(work_ended_at(&engine), Some(clock(21, 0)));
    }

    #[test]
    fn ending_the_workday_stops_the_question() {
        let mut engine = workday_since(clock(10, 0));
        assert_eq!(asked(&mut engine, clock(17, 0), clock(18, 10)), ["18:00"]);
        engine.db.add_command(clock(18, 10), &END_WORKDAY).unwrap();
        engine.run_commands(|| clock(18, 10));
        assert_eq!(asked(&mut engine, clock(18, 11), clock(23, 0)), NOT_ASKED);
        assert_eq!(work_ended_at(&engine), Some(clock(18, 10)));
    }

    const NOT_ASKED: [&str; 0] = [];

    #[test]
    fn only_a_workday_that_is_going_on_asks() {
        let mut not_started = engine(clock(17, 0));
        assert_eq!(
            asked(&mut not_started, clock(17, 0), clock(23, 0)),
            NOT_ASKED
        );
        for day_type in [DayType::Weekend, DayType::DayOff] {
            let mut engine = engine(clock(17, 0));
            start_the_day(&mut engine, day_type, clock(17, 0));
            let asked = asked(&mut engine, clock(17, 1), clock(23, 0));
            assert_eq!(asked, NOT_ASKED, "{day_type:?}");
            assert_eq!(work_ended_at(&engine), None);
        }
        let mut evening = engine(clock(18, 30));
        let command = Command::StartDay {
            day_type: DayType::Workday,
            priority: None,
            work_done: true,
        };
        evening.db.add_command(clock(18, 30), &command).unwrap();
        evening.run_commands(|| clock(18, 30));
        assert_eq!(asked(&mut evening, clock(18, 31), clock(23, 0)), NOT_ASKED);
        assert_eq!(work_ended_at(&evening), Some(clock(18, 30)));
    }

    #[test]
    fn the_question_opens_the_page_that_ends_the_workday() {
        let mut engine = workday_since(clock(10, 0));
        new_prompts(&engine);
        engine.tick(clock(18, 0));
        let mut shown = engine.notifier.shown.take();
        shown.retain(|shown| shown.title == "Has your workday ended?");
        assert_eq!(shown.len(), 1, "{shown:?}");
        assert_eq!(shown[0].on_click, ClickAction::OpenEndWorkday);
        assert!(shown[0].tag.is_some());
    }

    #[test]
    fn the_times_of_the_question_and_of_the_end_come_from_the_config() {
        let mut config = late_config();
        config.wfh.work_end_prompt = ClockTime::parse("17:30").unwrap();
        config.wfh.work_end_reprompt_minutes = 120;
        let mut engine = workday_since(clock(10, 0));
        engine.reload(config.clone(), clock(16, 0));
        assert_eq!(
            asked(&mut engine, clock(16, 1), clock(23, 0)),
            ["17:30", "19:30", "21:30"]
        );
        engine.tick(clock(23, 30));
        assert_eq!(work_ended_at(&engine), Some(clock(23, 30)));

        config.wfh.work_end_reprompt_minutes = 0;
        let mut once = workday_since(clock(10, 0));
        once.reload(config, clock(16, 0));
        assert_eq!(asked(&mut once, clock(16, 1), clock(23, 0)), ["17:30"]);
    }

    #[test]
    fn a_workday_can_go_on_past_midnight() {
        let mut config = Config::built_in();
        config.wfh.work_end_prompt = ClockTime::parse("23:30").unwrap();
        config.wfh.work_end_latest = ClockTime::parse("01:00").unwrap();
        let mut engine = workday_since(clock(20, 0));
        engine.reload(config, clock(20, 1));
        assert_eq!(
            asked(&mut engine, clock(20, 2), clock(27, 0)),
            ["23:30", "00:30"]
        );
        assert_eq!(work_ended_at(&engine), Some(clock(25, 0)));
    }

    #[test]
    fn a_workday_started_after_18_00_is_asked_about_on_the_next_hour() {
        let mut engine = workday_since(clock(18, 20));
        assert_eq!(
            asked(&mut engine, clock(18, 21), clock(20, 30)),
            ["19:00", "20:00"]
        );
    }

    #[test]
    fn after_a_restart_the_user_is_asked_once_right_away() {
        let mut first = workday_since(clock(10, 0));
        run_ticks(&mut first, clock(17, 0), clock(17, 1));
        first.stop(clock(17, 1));
        let mut second = engine_with(first.db, clock(18, 40));
        assert_eq!(
            asked(&mut second, clock(18, 40), clock(20, 30)),
            ["18:40", "19:00", "20:00"]
        );
    }

    #[test]
    fn a_locked_pc_is_asked_about_after_the_unlock() {
        let mut engine = workday_since(clock(10, 0));
        engine.probe.locked = true;
        assert_eq!(asked(&mut engine, clock(17, 0), clock(18, 25)), NOT_ASKED);
        engine.probe.locked = false;
        assert_eq!(
            asked(&mut engine, clock(18, 25), clock(19, 30)),
            ["18:25", "19:00"]
        );
    }

    #[test]
    fn work_mode_puts_the_question_off_until_it_is_turned_off() {
        let mut engine = workday_since(clock(10, 0));
        engine.set_work_mode(clock(17, 30), true);
        assert_eq!(asked(&mut engine, clock(17, 31), clock(18, 40)), NOT_ASKED);
        engine.set_work_mode(clock(18, 40), false);
        let shown: Vec<_> = engine.notifier.shown.borrow_mut().drain(..).collect();
        assert_eq!(shown.len(), 1, "{shown:?}");
        assert_eq!(shown[0].on_click, ClickAction::OpenEndWorkday);
        assert_eq!(asked(&mut engine, clock(18, 41), clock(19, 30)), ["19:00"]);
    }

    #[test]
    fn a_question_that_cannot_be_shown_is_not_repeated_until_the_next_hour() {
        let mut engine = workday_since(clock(10, 0));
        engine.notifier.broken = true;
        assert_eq!(
            asked(&mut engine, clock(17, 0), clock(19, 30)),
            ["18:00", "19:00"]
        );
    }

    #[test]
    fn idle_time_is_work_until_the_workday_ends_by_itself_and_away_after_that() {
        for locked in [false, true] {
            let mut engine = workday_since(clock(20, 30));
            engine.probe.last_input = Some(clock(20, 30));
            engine.probe.locked = locked;
            run_ticks(&mut engine, clock(20, 30) + 2, clock(21, 30));
            engine.stop(clock(21, 30));
            let end = clock(21, 0) - clock(20, 30);
            let rows = saved_since(&engine, clock(20, 30));
            assert_eq!(rows.last(), Some(&row(end, end + 30 * MINUTE - 2, AWAY)));
            assert!(
                rows.contains(&row(2, end, WORK)) || rows.contains(&row(0, end, WORK)),
                "{rows:?}"
            );
        }
    }

    #[test]
    fn a_workday_that_ended_while_the_pc_was_asleep_ended_on_time() {
        let mut engine = workday_since(clock(10, 0));
        engine.tick(clock(19, 30));
        new_prompts(&engine);
        engine.on_system_event(clock(22, 15), SystemEvent::Resume);
        assert_eq!(asked(&mut engine, clock(22, 15), clock(22, 20)), NOT_ASKED);
        assert_eq!(work_ended_at(&engine), Some(clock(21, 0)));
    }

    #[test]
    fn a_workday_left_open_on_an_earlier_day_is_ended_on_time_too() {
        // 09:00 on the next day.
        let morning = clock(33, 0);
        let mut asleep = workday_since(clock(10, 0));
        asleep.tick(clock(19, 30));
        asleep.on_system_event(morning, SystemEvent::Resume);
        asleep.tick(morning);
        assert_eq!(work_ended_at(&asleep), Some(clock(21, 0)));

        let mut first = workday_since(clock(10, 0));
        first.stop(clock(19, 30));
        let mut second = engine_with(first.db, morning);
        second.tick(morning);
        assert_eq!(work_ended_at(&second), Some(clock(21, 0)));
        assert!(second.needs_start());
    }

    #[test]
    fn a_workday_started_after_its_latest_end_has_only_an_evening() {
        let mut engine = workday_since(clock(22, 0));
        assert_eq!(asked(&mut engine, clock(22, 1), clock(23, 30)), NOT_ASKED);
        assert_eq!(work_ended_at(&engine), Some(clock(22, 0)));
    }

    #[test]
    fn an_end_that_is_still_waiting_counts_before_the_automatic_one() {
        let mut first = workday_since(clock(10, 0));
        first.stop(clock(18, 0));
        // Clicked while the app was not running.
        let order = Some(vec!["LeetCode".to_owned()]);
        let command = Command::EndWorkday {
            priority: order.clone(),
        };
        first.db.add_command(clock(18, 30), &command).unwrap();
        let mut second = engine_with(first.db, clock(22, 0));
        second.tick(clock(22, 0));
        let day = second.db.day_on(today()).unwrap().unwrap();
        assert_eq!(
            (day.work_ended_at, day.priority),
            (Some(clock(18, 30)), order)
        );
    }

    #[test]
    fn an_automatic_end_that_cannot_be_saved_is_tried_again() {
        let mut engine = workday_since(clock(10, 0));
        engine.tick(clock(20, 59));
        set_read_only(&engine, true);
        engine.tick(clock(21, 0));
        assert_eq!(work_ended_at(&engine), None);
        set_read_only(&engine, false);
        engine.tick(clock(21, 5));
        assert_eq!(work_ended_at(&engine), Some(clock(21, 0)));
    }

    #[test]
    fn whether_a_workday_is_running_is_reported_when_it_changes() {
        let (reports, reported) = mpsc::channel();
        let new_reports = || {
            let mut new: Vec<bool> = reported.try_iter().collect();
            new.dedup();
            new
        };
        let mut engine = engine(clock(17, 0))
            .on_status(move |status| reports.send(status.workday_running).unwrap());
        assert_eq!(new_reports(), [false]);
        start_the_day(&mut engine, DayType::Workday, clock(17, 0));
        assert_eq!(new_reports(), [true]);
        engine.db.add_command(clock(18, 0), &END_WORKDAY).unwrap();
        engine.run_commands(|| clock(18, 0));
        assert_eq!(new_reports(), [false]);

        let mut late = workday_since(clock(20, 0));
        let (reports, reported) = mpsc::channel();
        late = late.on_status(move |status| reports.send(status.workday_running).unwrap());
        late.tick(clock(20, 59));
        assert_eq!(reported.try_iter().collect::<Vec<bool>>(), [true]);
        late.tick(clock(21, 0));
        assert_eq!(reported.try_iter().collect::<Vec<bool>>(), [false]);
    }

    /// `hour`:`minute` local time on Monday, 21 December 2026.
    fn monday(hour: i64, minute: i64) -> i64 {
        clock(hour, minute) - 5 * 24 * HOUR
    }

    fn monday_date() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 21).unwrap()
    }

    /// An engine with a workday that began with the evening, at `at`.
    fn evening_since(at: i64) -> TestEngine {
        let mut engine = engine(at);
        let command = Command::StartDay {
            day_type: DayType::Workday,
            priority: None,
            work_done: true,
        };
        engine.db.add_command(at, &command).unwrap();
        engine.run_commands(|| at + 1);
        engine
    }

    /// `(logical date, version, reason)` of every plan, oldest first.
    fn plans(engine: &TestEngine) -> Vec<(String, u32, String)> {
        let mut stmt = engine
            .db
            .connection()
            .prepare(
                "SELECT logical_date, version, reason FROM plan ORDER BY logical_date, version",
            )
            .unwrap();
        stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    /// Why each plan of the only planned day was made, oldest first.
    fn reasons(engine: &TestEngine) -> Vec<String> {
        let plans = plans(engine);
        for ((date, version, _), expected) in plans.iter().zip(1..) {
            assert_eq!((date, *version), (&plans[0].0, expected));
        }
        plans.into_iter().map(|(_, _, reason)| reason).collect()
    }

    /// The blocks of the newest plan, like `20:00-21:00 dinner`.
    fn blocks_on(engine: &TestEngine, date: NaiveDate) -> Vec<String> {
        let time = |at| local_clock_time(at, &tz()).unwrap();
        engine
            .db
            .latest_plan(date)
            .unwrap()
            .expect("the day has a plan")
            .blocks
            .into_iter()
            .map(|block| {
                Block {
                    from: time(block.start_at),
                    until: time(block.end_at),
                    kind: block.kind,
                }
                .to_string()
            })
            .collect()
    }

    /// Stores time spent on `category`, as if it had been tracked.
    fn spend(engine: &mut TestEngine, category: &str, from: i64, to: i64) {
        let boundary = engine.config.settings.day_boundary;
        let span = Span {
            logical_date: logical_date(from, &tz(), boundary).unwrap(),
            start_at: from,
            end_at: to,
            state: ActivityState::Active,
            category: category.to_owned(),
            exe: None,
            title: None,
            rule: None,
        };
        engine.db.save_spans(&[span]).unwrap();
    }

    const NO_NEW_PLANS: &str = "CREATE TRIGGER no_plans BEFORE INSERT ON plan
                                BEGIN SELECT RAISE(ABORT, 'no'); END;";

    #[test]
    fn starting_the_day_makes_its_first_plan() {
        let mut engine = engine(monday(18, 0));
        start_the_day(&mut engine, DayType::Weekend, monday(18, 30));
        assert_eq!(reasons(&engine), ["day_start"]);
        assert_eq!(
            blocks_on(&engine, monday_date())[1..],
            [
                "20:00-21:00 dinner",
                "21:00-23:00 Games",
                "23:00-23:30 English"
            ]
        );
        let plan = engine.db.latest_plan(monday_date()).unwrap().unwrap();
        assert_eq!(plan.created_at, monday(18, 30));
        assert_eq!(plan.blocks[0].start_at, monday(18, 30));
        run_ticks(&mut engine, monday(18, 31), monday(18, 33));
        assert_eq!(reasons(&engine), ["day_start"]);
    }

    #[test]
    fn turning_work_mode_off_plans_the_rest_of_the_evening_again() {
        let mut engine = evening_since(monday(19, 15));
        engine.set_work_mode(monday(19, 15) + 2, true);
        run_ticks(&mut engine, monday(19, 16), monday(20, 30));
        assert_eq!(reasons(&engine), ["day_start"]);
        engine.set_work_mode(monday(20, 30), false);
        assert_eq!(reasons(&engine), ["day_start", "work_mode_off"]);
        assert_eq!(
            blocks_on(&engine, monday_date()),
            [
                "19:15-20:00 LeetCode",
                "20:00-21:00 dinner",
                "21:00-22:00 Games",
                "22:00-23:30 Projects",
                "23:30-00:00 LeetCode",
            ]
        );
    }

    #[test]
    fn ending_the_workday_plans_the_evening_from_what_was_really_done() {
        let mut engine = workday_since(monday(9, 45));
        engine.probe = leetcode();
        run_ticks(&mut engine, monday(14, 0), monday(14, 45) + 2);
        engine.db.add_command(monday(18, 10), &END_WORKDAY).unwrap();
        engine.run_commands(|| monday(18, 10) + 1);
        assert_eq!(reasons(&engine), ["day_start", "work_end"]);
        assert_eq!(
            blocks_on(&engine, monday_date())[4..],
            [
                "18:00-18:10 Projects",
                "18:10-18:15 free",
                "18:15-18:30 Projects",
                "18:30-19:00 English",
                "19:00-20:00 Projects",
                "20:00-21:00 dinner",
                "21:00-22:00 Games",
                "22:00-23:30 Job prep",
            ]
        );
    }

    #[test]
    fn a_workday_that_ends_by_itself_is_planned_again() {
        let mut engine = workday_since(monday(10, 0));
        engine.tick(monday(20, 59));
        assert_eq!(reasons(&engine), ["day_start"]);
        engine.tick(monday(21, 0));
        engine.tick(monday(21, 0) + 2);
        assert_eq!(reasons(&engine), ["day_start", "work_end"]);
    }

    #[test]
    fn a_workday_of_an_earlier_day_that_ends_late_gets_no_new_plan() {
        let mut engine = workday_since(clock(10, 0));
        engine.tick(clock(19, 30));
        engine.tick(clock(33, 0));
        assert_eq!(work_ended_at(&engine), Some(clock(21, 0)));
        assert_eq!(reasons(&engine), ["day_start"]);
    }

    #[test]
    fn a_reload_plans_again_with_the_new_config() {
        let mut engine = evening_since(monday(18, 30));
        let mut config = Config::built_in();
        config.settings.bedtime = ClockTime::parse("23:00").unwrap();
        config.settings.bedtime_final_nudge = config.settings.bedtime;
        engine.reload(config, monday(20, 10));
        assert_eq!(reasons(&engine), ["day_start", "config_reload"]);
        assert_eq!(
            blocks_on(&engine, monday_date()).last().unwrap(),
            "22:00-23:00 Projects"
        );
    }

    #[test]
    fn the_user_can_ask_for_a_new_plan_from_the_tray_and_from_a_window() {
        let mut engine = evening_since(monday(18, 30));
        engine.replan(monday(19, 0));
        assert_eq!(reasons(&engine), ["day_start", "manual"]);
        let id = engine.db.add_command(monday(19, 30), &Command::Replan);
        engine.run_commands(|| monday(19, 30) + 1);
        assert_eq!(reasons(&engine), ["day_start", "manual", "manual"]);
        assert_eq!(
            engine.db.command_outcome(id.unwrap()).unwrap(),
            CommandOutcome::Done
        );
    }

    #[test]
    fn nothing_is_planned_before_the_day_is_started() {
        let mut engine = engine(monday(18, 0));
        engine.set_work_mode(monday(18, 1), true);
        engine.set_work_mode(monday(18, 2), false);
        engine.reload(Config::built_in(), monday(18, 3));
        engine.replan(monday(18, 4));
        engine
            .db
            .add_command(monday(18, 5), &Command::Replan)
            .unwrap();
        engine.run_commands(|| monday(18, 5));
        run_ticks(&mut engine, monday(18, 6), monday(18, 7));
        assert_eq!(plans(&engine), []);
        assert_eq!(
            outcomes(&engine),
            [failed(monday(18, 5), "the day has not been started yet")]
        );
        // What was asked for before doesn't come back.
        start_the_day(&mut engine, DayType::Weekend, monday(18, 10));
        engine.tick(monday(18, 11));
        assert_eq!(reasons(&engine), ["day_start"]);
    }

    #[test]
    fn from_bedtime_on_the_plan_stays_as_it_is() {
        let mut engine = evening_since(monday(18, 30));
        engine.replan(monday(23, 40));
        engine.tick(monday(23, 41));
        assert_eq!(reasons(&engine), ["day_start"]);
    }

    #[test]
    fn a_plan_that_cannot_be_saved_is_tried_again() {
        let mut engine = engine(monday(18, 30));
        engine.db.connection().execute_batch(NO_NEW_PLANS).unwrap();
        start_the_day(&mut engine, DayType::Weekend, monday(18, 30));
        engine.tick(monday(18, 31));
        assert_eq!(plans(&engine), []);
        let drop = "DROP TRIGGER no_plans";
        engine.db.connection().execute_batch(drop).unwrap();
        engine.tick(monday(18, 32));
        engine.tick(monday(18, 33));
        assert_eq!(reasons(&engine), ["day_start"]);
        let plan = engine.db.latest_plan(monday_date()).unwrap().unwrap();
        assert_eq!(plan.blocks[0].start_at, monday(18, 30));
    }

    #[test]
    fn a_restart_keeps_the_plan() {
        let mut first = evening_since(monday(18, 30));
        first.stop(monday(18, 40));
        let mut second = engine_with(first.db, monday(19, 0));
        run_ticks(&mut second, monday(19, 0), monday(19, 1));
        assert_eq!(reasons(&second), ["day_start"]);
    }

    #[test]
    fn a_started_day_without_a_plan_gets_one_when_the_app_starts() {
        let mut first = evening_since(monday(18, 30));
        first.stop(monday(18, 40));
        first
            .db
            .connection()
            .execute_batch("DELETE FROM plan_block; DELETE FROM plan;")
            .unwrap();
        let mut second = engine_with(first.db, monday(19, 0));
        second.tick(monday(19, 0));
        assert_eq!(reasons(&second), ["day_start"]);
        assert_eq!(blocks_on(&second, monday_date())[0], "19:00-20:00 LeetCode");
    }

    #[test]
    fn the_plan_counts_what_was_done_since_the_start_of_the_week() {
        let mut engine = engine(monday(8, 0));
        // The whole weekly target of Projects this week, and the one of LeetCode the week before.
        spend(&mut engine, PROJECTS, monday(9, 0), monday(21, 0));
        let day = 24 * HOUR;
        spend(
            &mut engine,
            "LeetCode",
            monday(9, 0) - day,
            monday(13, 0) - day,
        );
        engine
            .db
            .add_command(monday(18, 30) + day, &start_day(DayType::Weekend))
            .unwrap();
        engine.run_commands(|| monday(18, 30) + day);
        let tuesday = monday_date().succ_opt().unwrap();
        assert!(blocks_on(&engine, tuesday)[0].ends_with("LeetCode"));
        assert!(
            blocks_on(&engine, tuesday)
                .iter()
                .all(|block| !block.ends_with(PROJECTS))
        );
    }

    #[test]
    fn only_games_since_their_time_began_are_taken_off() {
        let mut engine = evening_since(monday(18, 30));
        spend(&mut engine, "Games", monday(18, 40), monday(19, 40));
        // Ten minutes of dinner and the first half of the hour for Games.
        spend(&mut engine, "Games", monday(20, 50), monday(21, 30));
        engine.set_work_mode(monday(21, 30), true);
        engine.set_work_mode(monday(22, 0), false);
        let games: Vec<String> = blocks_on(&engine, monday_date())
            .into_iter()
            .filter(|block| block.ends_with("Games"))
            .collect();
        assert_eq!(games, ["21:00-22:00 Games", "22:00-22:30 Games"]);
    }

    #[test]
    fn a_running_block_that_was_announced_stays_announced_in_a_new_plan() {
        let mut engine = engine(monday(18, 0));
        start_the_day(&mut engine, DayType::Weekend, monday(18, 30));
        let marked = engine
            .db
            .mark_block_notified(monday_date(), 1, monday(18, 30), monday(18, 30) + 2)
            .unwrap();
        assert!(marked);
        engine.replan(monday(18, 40));
        let plan = engine.db.latest_plan(monday_date()).unwrap().unwrap();
        assert_eq!(plan.version, 2);
        assert_eq!(plan.blocks[0].notified_at, Some(monday(18, 30) + 2));
        assert!(plan.blocks[1..].iter().all(|b| b.notified_at.is_none()));
    }

    #[test]
    fn a_day_off_keeps_its_task_in_a_new_plan() {
        let mut engine = engine(monday(9, 0));
        start_the_day(&mut engine, DayType::DayOff, monday(9, 0));
        let first = engine.db.latest_plan(monday_date()).unwrap().unwrap();
        assert_eq!(first.anytime.len(), 1);
        spend(&mut engine, PROJECTS, monday(10, 0), monday(14, 0));
        engine.replan(monday(15, 0));
        let second = engine.db.latest_plan(monday_date()).unwrap().unwrap();
        assert_eq!((second.version, second.anytime), (2, first.anytime));
    }

    #[test]
    fn a_day_whose_start_is_carried_out_only_on_the_next_day_gets_no_plan() {
        let boundary = clock(28, 0);
        let mut engine = engine(boundary - 20);
        engine
            .db
            .add_command(boundary - 1, &start_day(DayType::Weekend))
            .unwrap();
        engine.run_commands(|| boundary + 1);
        assert_eq!(plans(&engine), []);
    }

    #[test]
    fn whether_the_day_is_started_is_reported_when_it_changes() {
        let (reports, reported) = mpsc::channel();
        let mut engine = engine(monday(18, 0))
            .on_status(move |status| reports.send(status.day_started).unwrap());
        start_the_day(&mut engine, DayType::Weekend, monday(18, 30));
        engine.tick(monday(28, 0));
        let mut seen: Vec<bool> = reported.try_iter().collect();
        seen.dedup();
        assert_eq!(seen, [false, true, false]);
    }

    #[test]
    fn the_thread_plans_again_when_it_is_told_to() {
        let path = temp_db("replan");
        let mut first = start_engine(
            Db::open(&path).unwrap(),
            Config::built_in(),
            coding(),
            monday(18, 30),
        );
        start_the_day(&mut first, DayType::Weekend, monday(18, 30));
        let handle = spawn(first, || monday(18, 40)).unwrap();
        handle.replan(monday(18, 40));
        handle.stop(monday(18, 41));
        let db = Db::open_read_only(&path).unwrap();
        let plan = db.latest_plan(monday_date()).unwrap().unwrap();
        assert_eq!((plan.version, plan.reason), (2, PlanReason::Manual));
        drop(db);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// Takes everything shown since the last call. Returns the starts of blocks and the bedtime
    /// reminders, as `title` or `title: body`.
    fn announcements(engine: &TestEngine) -> Vec<String> {
        let shown = engine.notifier.shown.take().into_iter();
        shown
            .filter_map(|shown| match shown.tag {
                Some("block") => Some(shown.title),
                Some("bedtime") => Some(format!("{}: {}", shown.title, shown.body)),
                _ => None,
            })
            .collect()
    }

    /// Ticks every minute from `from` up to, not including, `to`. Returns what was announced, with
    /// the time in front.
    fn announced(engine: &mut TestEngine, from: i64, to: i64) -> Vec<String> {
        engine.notifier.shown.borrow_mut().clear();
        let mut all = Vec::new();
        for now in (from..to).step_by(60) {
            engine.tick(now);
            let time = local_clock_time(now, &tz()).unwrap();
            let new = announcements(engine).into_iter();
            all.extend(new.map(|text| format!("{time} {text}")));
        }
        all
    }

    const NOTHING: [&str; 0] = [];
    const BEDTIME: &str = "23:30 Bedtime: Time to stop for today.";
    const LAST_REMINDER: &str = "00:00 Bedtime: This is the last reminder for today.";

    /// Makes marking a block as announced fail.
    const NO_MARKS: &str = "CREATE TRIGGER no_marks BEFORE UPDATE ON plan_block
                            BEGIN SELECT RAISE(ABORT, 'no'); END;";

    #[test]
    fn every_block_of_the_evening_is_announced_when_it_starts_and_then_it_is_bedtime() {
        let mut engine = evening_since(monday(18, 30));
        assert_eq!(
            announced(&mut engine, monday(18, 30), monday(33, 0)),
            [
                "18:30 Now: English until 19:00",
                "19:00 Now: LeetCode until 20:00",
                "20:00 Now: Dinner until 21:00",
                "21:00 Now: Games until 22:00",
                "22:00 Now: Projects until 23:30",
                BEDTIME,
                LAST_REMINDER,
            ]
        );
    }

    #[test]
    fn a_block_is_announced_at_the_first_reading_after_its_start() {
        let mut engine = evening_since(monday(18, 30));
        run_ticks(&mut engine, monday(18, 31), monday(19, 0));
        announcements(&engine);
        engine.tick(monday(19, 0) - 1);
        assert_eq!(announcements(&engine), NOTHING);
        engine.tick(monday(19, 0) + 1);
        assert_eq!(announcements(&engine), ["Now: LeetCode until 20:00"]);
        run_ticks(&mut engine, monday(19, 0) + 3, monday(19, 5));
        assert_eq!(announcements(&engine), NOTHING);
    }

    #[test]
    fn free_time_is_not_announced() {
        let mut engine = workday_since(clock(9, 0));
        assert_eq!(
            announced(&mut engine, clock(9, 1), clock(14, 0)),
            [
                "11:00 Now: Work until 12:30",
                "12:30 Now: Lunch until 13:30",
                "13:30 Now: Work until 18:00",
            ]
        );
    }

    #[test]
    fn an_announcement_opens_today_and_replaces_the_last_one_of_its_kind() {
        let mut engine = evening_since(monday(18, 30));
        engine.notifier.shown.borrow_mut().clear();
        engine.tick(monday(18, 31));
        engine.tick(monday(23, 30));
        let shown = engine.notifier.shown.borrow();
        let tags: Vec<_> = shown.iter().map(|shown| shown.tag).collect();
        assert_eq!(tags, [Some("block"), Some("bedtime")]);
        assert!(shown.iter().all(|s| s.on_click == ClickAction::OpenToday));
        assert_eq!(shown[0].body, "Click to see today's plan.");
    }

    #[test]
    fn a_new_plan_does_not_announce_the_running_block_again() {
        let mut engine = evening_since(monday(18, 30));
        announced(&mut engine, monday(18, 31), monday(19, 10));
        engine.replan(monday(19, 10));
        engine.reload(Config::built_in(), monday(19, 11));
        assert_eq!(reasons(&engine).len(), 3);
        assert_eq!(
            announced(&mut engine, monday(19, 11), monday(20, 1)),
            ["20:00 Now: Dinner until 21:00"]
        );
    }

    #[test]
    fn a_new_plan_announces_its_own_blocks_at_their_times() {
        let mut engine = workday_since(monday(17, 0));
        announced(&mut engine, monday(17, 1), monday(17, 10));
        engine.db.add_command(monday(17, 10), &END_WORKDAY).unwrap();
        engine.run_commands(|| monday(17, 10));
        let blocks = blocks_on(&engine, monday_date());
        // Free until the next quarter hour, and then a task that was not in the old plan.
        assert_eq!(blocks[1], "17:10-17:15 free");
        let seen = announced(&mut engine, monday(17, 10), monday(17, 30));
        assert_eq!(seen.len(), 1, "{seen:?}");
        assert!(seen[0].starts_with("17:15 Now: "), "{seen:?}");
    }

    #[test]
    fn a_restart_does_not_announce_the_running_block_again() {
        let mut first = evening_since(monday(18, 30));
        announced(&mut first, monday(18, 31), monday(19, 10));
        first.stop(monday(19, 10));
        let mut second = engine_with(first.db, monday(19, 20));
        assert_eq!(
            announced(&mut second, monday(19, 20), monday(20, 1)),
            ["20:00 Now: Dinner until 21:00"]
        );
    }

    #[test]
    fn waking_up_announces_only_the_block_that_is_going_on_and_only_once() {
        let mut engine = evening_since(monday(18, 30));
        announced(&mut engine, monday(18, 31), monday(18, 40));
        engine.on_system_event(monday(18, 40), SystemEvent::Suspend);
        engine.on_system_event(monday(21, 20), SystemEvent::Resume);
        engine.on_system_event(monday(21, 20), SystemEvent::Unlock);
        assert_eq!(
            announced(&mut engine, monday(21, 20), monday(21, 59)),
            ["21:20 Now: Games until 22:00"]
        );
    }

    #[test]
    fn after_a_night_off_nothing_from_yesterday_is_announced() {
        let mut engine = evening_since(monday(18, 30));
        announced(&mut engine, monday(18, 31), monday(18, 40));
        let seen = announced(&mut engine, monday(28, 0), monday(33, 0));
        assert_eq!(seen, NOTHING);
    }

    #[test]
    fn work_mode_puts_announcements_off_until_it_is_turned_off() {
        let mut engine = evening_since(monday(19, 15));
        engine.set_work_mode(monday(19, 15), true);
        assert_eq!(
            announced(&mut engine, monday(19, 16), monday(20, 30)),
            NOTHING
        );
        engine.set_work_mode(monday(20, 30), false);
        assert_eq!(announcements(&engine), ["Now: Dinner until 21:00"]);
        assert_eq!(
            announced(&mut engine, monday(20, 31), monday(21, 30)),
            ["21:00 Now: Games until 22:00"]
        );
    }

    #[test]
    fn work_mode_puts_the_bedtime_reminders_off_too() {
        let mut engine = evening_since(monday(18, 30));
        engine.set_work_mode(monday(23, 0), true);
        assert_eq!(
            announced(&mut engine, monday(23, 1), monday(24, 20)),
            NOTHING
        );
        engine.set_work_mode(monday(24, 20), false);
        assert_eq!(
            announcements(&engine),
            ["Bedtime: This is the last reminder for today."]
        );
        assert_eq!(
            announced(&mut engine, monday(24, 21), monday(25, 0)),
            NOTHING
        );
    }

    #[test]
    fn a_locked_pc_puts_announcements_off_until_the_unlock() {
        let mut engine = evening_since(monday(18, 30));
        engine.probe.locked = true;
        assert_eq!(
            announced(&mut engine, monday(18, 31), monday(21, 20)),
            NOTHING
        );
        engine.probe.locked = false;
        assert_eq!(
            announced(&mut engine, monday(21, 20), monday(21, 59)),
            ["21:20 Now: Games until 22:00"]
        );
        engine.probe.locked = true;
        assert_eq!(
            announced(&mut engine, monday(21, 59), monday(23, 45)),
            NOTHING
        );
        engine.probe.locked = false;
        assert_eq!(
            announced(&mut engine, monday(23, 45), monday(24, 1)),
            ["23:45 Bedtime: Time to stop for today.", LAST_REMINDER]
        );
    }

    #[test]
    fn a_pc_that_slept_through_bedtime_gets_one_reminder_and_none_the_next_morning() {
        let mut late = evening_since(monday(18, 30));
        announced(&mut late, monday(18, 31), monday(18, 40));
        assert_eq!(
            announced(&mut late, monday(24, 30), monday(25, 30)),
            ["00:30 Bedtime: This is the last reminder for today."]
        );
        let mut morning = evening_since(monday(18, 30));
        announced(&mut morning, monday(18, 31), monday(18, 40));
        assert_eq!(
            announced(&mut morning, monday(32, 0), monday(34, 0)),
            NOTHING
        );
    }

    #[test]
    fn a_restart_does_not_repeat_a_bedtime_reminder() {
        let mut first = engine(monday(23, 0));
        assert_eq!(
            announced(&mut first, monday(23, 0), monday(23, 40)),
            [BEDTIME]
        );
        first.stop(monday(23, 40));
        let mut second = engine_with(first.db, monday(23, 41));
        assert_eq!(
            announced(&mut second, monday(23, 41), monday(24, 10)),
            [LAST_REMINDER]
        );
        second.stop(monday(24, 10));
        let mut third = engine_with(second.db, monday(24, 11));
        assert_eq!(
            announced(&mut third, monday(24, 11), monday(25, 0)),
            NOTHING
        );
    }

    #[test]
    fn bedtime_comes_every_day_whatever_kind_of_day_it_is() {
        let mut engine = engine(monday(22, 0));
        // Not started.
        assert_eq!(
            announced(&mut engine, monday(22, 0), monday(25, 0)),
            [BEDTIME, LAST_REMINDER]
        );
        let day = 24 * HOUR;
        start_the_day(&mut engine, DayType::DayOff, monday(22, 0) + day);
        assert_eq!(
            announced(&mut engine, monday(22, 1) + day, monday(25, 0) + day),
            [BEDTIME, LAST_REMINDER]
        );
    }

    #[test]
    fn the_times_of_the_bedtime_reminders_come_from_the_config() {
        let mut config = Config::built_in();
        config.settings.bedtime = ClockTime::parse("22:45").unwrap();
        config.settings.bedtime_final_nudge = ClockTime::parse("23:15").unwrap();
        let mut engine = engine(monday(22, 0));
        engine.reload(config, monday(22, 0));
        assert_eq!(
            announced(&mut engine, monday(22, 1), monday(25, 0)),
            [
                "22:45 Bedtime: Time to stop for today.",
                "23:15 Bedtime: This is the last reminder for today.",
            ]
        );
    }

    #[test]
    fn bedtime_and_a_task_after_it_come_as_one_notification() {
        let mut engine = evening_since(monday(19, 15));
        engine.set_work_mode(monday(19, 15), true);
        engine.set_work_mode(monday(20, 30), false);
        assert_eq!(
            blocks_on(&engine, monday_date()).last().unwrap(),
            "23:30-00:00 LeetCode"
        );
        assert_eq!(
            announced(&mut engine, monday(22, 0), monday(25, 0)),
            [
                "22:00 Now: Projects until 23:30",
                "23:30 Bedtime: LeetCode is still planned until 00:00.",
                LAST_REMINDER,
            ]
        );
    }

    #[test]
    fn an_announcement_that_cannot_be_shown_is_not_repeated() {
        let mut engine = evening_since(monday(18, 30));
        engine.notifier.broken = true;
        assert_eq!(
            announced(&mut engine, monday(18, 31), monday(19, 10)),
            [
                "18:31 Now: English until 19:00",
                "19:00 Now: LeetCode until 20:00"
            ]
        );
        assert_eq!(
            announced(&mut engine, monday(23, 0), monday(23, 50)),
            ["23:00 Now: Projects until 23:30", BEDTIME]
        );
    }

    #[test]
    fn a_block_whose_mark_cannot_be_saved_is_announced_once_that_works_again() {
        let mut engine = evening_since(monday(18, 30));
        engine.db.connection().execute_batch(NO_MARKS).unwrap();
        assert_eq!(
            announced(&mut engine, monday(18, 31), monday(18, 40)),
            NOTHING
        );
        let drop = "DROP TRIGGER no_marks";
        engine.db.connection().execute_batch(drop).unwrap();
        assert_eq!(
            announced(&mut engine, monday(18, 40), monday(18, 50)),
            ["18:40 Now: English until 19:00"]
        );
    }

    #[test]
    fn a_bedtime_reminder_that_cannot_be_saved_comes_once_that_works_again() {
        let mut engine = engine(monday(23, 0));
        set_read_only(&engine, true);
        assert_eq!(
            announced(&mut engine, monday(23, 0), monday(23, 40)),
            NOTHING
        );
        set_read_only(&engine, false);
        assert_eq!(
            announced(&mut engine, monday(23, 40), monday(23, 50)),
            ["23:40 Bedtime: Time to stop for today."]
        );
    }

    /// One minute of coding, `days` days before today.
    fn old_span(days: i64) -> Span {
        let start_at = eight_pm() - days * 24 * HOUR;
        Span {
            logical_date: days_ago(days),
            start_at,
            end_at: start_at + MINUTE,
            state: ActivityState::Active,
            category: PROJECTS.to_owned(),
            exe: Some("Code.exe".to_owned()),
            title: Some("main.rs".to_owned()),
            rule: None,
        }
    }

    fn days_ago(days: i64) -> NaiveDate {
        today() - TimeDelta::days(days)
    }

    /// The seconds of `category` in the daily totals.
    fn summed_up(engine: &TestEngine, category: &str) -> i64 {
        let sql = "SELECT IFNULL(SUM(seconds), 0) FROM daily_summary WHERE category = ?1";
        engine
            .db
            .connection()
            .query_row(sql, [category], |row| row.get(0))
            .unwrap()
    }

    #[test]
    fn old_spans_are_summed_up_right_after_the_start() {
        let mut db = Db::open_in_memory().unwrap();
        db.save_spans(&[old_span(91), old_span(90)]).unwrap();
        let t0 = eight_pm();
        let mut engine = engine_with(db, t0);
        engine.tick(t0);
        assert_eq!(summed_up(&engine, PROJECTS), MINUTE);
        assert_eq!(engine.db.spans_on(days_ago(91)).unwrap(), []);
        assert_eq!(engine.db.spans_on(days_ago(90)).unwrap()[0], old_span(90));
    }

    #[test]
    fn old_spans_are_summed_up_once_a_day_when_the_new_day_begins() {
        let boundary = eight_pm() + 8 * HOUR;
        let mut engine = engine(boundary - 20);
        engine.tick(boundary - 20);
        // One gets too old when the day changes. The other one already is, but comes after the
        // clean-up of today.
        engine
            .db
            .save_spans(&[old_span(90), old_span(200)])
            .unwrap();
        run_ticks(&mut engine, boundary - 18, boundary);
        assert_eq!(summed_up(&engine, PROJECTS), 0);
        engine.tick(boundary);
        assert_eq!(summed_up(&engine, PROJECTS), 2 * MINUTE);
    }

    #[test]
    fn time_off_that_is_too_old_already_is_summed_up_as_well() {
        let t0 = eight_pm();
        let mut db = Db::open_in_memory().unwrap();
        db.save_spans(&[old_span(100)]).unwrap();
        let mut engine = engine_with(db, t0);
        engine.tick(t0);

        let old = summed_up(&engine, DEVICE_OFF);
        let kept: i64 = (0..=90)
            .flat_map(|days| engine.db.category_totals(days_ago(days)).unwrap())
            .filter(|total| total.category == DEVICE_OFF)
            .map(|total| total.seconds)
            .sum();
        assert!(old > 0 && kept > 0, "{old} s and {kept} s");
        assert_eq!(old + kept, 100 * 24 * HOUR - MINUTE);
        assert_eq!(engine.db.spans_on(days_ago(91)).unwrap(), []);
    }

    #[test]
    fn a_failed_clean_up_does_not_stop_the_tracking_and_is_tried_again_the_next_day() {
        let t0 = eight_pm();
        let mut db = Db::open_in_memory().unwrap();
        db.save_spans(&[old_span(200)]).unwrap();
        let no_totals = "CREATE TRIGGER no_totals BEFORE INSERT ON daily_summary
                         BEGIN SELECT RAISE(ABORT, 'no'); END";
        db.connection().execute_batch(no_totals).unwrap();
        let mut engine = engine_with(db, t0);
        run_ticks(&mut engine, t0, t0 + 62);
        assert_eq!(saved_since(&engine, t0).last(), Some(&row(0, 60, PROJECTS)));
        assert_eq!(engine.db.spans_on(days_ago(200)).unwrap()[0], old_span(200));

        let drop = "DROP TRIGGER no_totals";
        engine.db.connection().execute_batch(drop).unwrap();
        engine.tick(t0 + 8 * HOUR);
        assert_eq!(summed_up(&engine, PROJECTS), MINUTE);
        assert_eq!(engine.db.spans_on(days_ago(200)).unwrap(), []);
    }
}
