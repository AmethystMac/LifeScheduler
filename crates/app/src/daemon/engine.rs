//! The engine: takes a reading every few seconds, turns readings into spans and saves them. It
//! runs on its own thread and is the only owner of the tracking state and the database.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Context as _;
use chrono::{NaiveDate, TimeZone};
use lifescheduler_core::activity::{self, Context};
use lifescheduler_core::config::Config;
use lifescheduler_core::spans::{Span, SpanBuilder};
use lifescheduler_core::time::{local_clock_time, logical_date};
use lifescheduler_storage::{Db, PendingCommand, StorageError, StoredDay, SystemEvent};
use tracing::{error, info, warn};

use super::commands;
use super::events::Event;
use crate::platform::ActivityProbe;

/// The longest a growing span stays unsaved, in seconds: what a crash can cost.
const SAVE_EVERY_SECONDS: u64 = 60;
/// How often to look for commands from the windows: how long a click may take to have an effect.
const COMMANDS_EVERY: Duration = Duration::from_secs(1);
/// How long quitting waits for the last save. Windows gives a closing app about 5 seconds.
const STOP_TIMEOUT: Duration = Duration::from_secs(4);

/// The tracking state and everything it needs. The caller says what time it is.
pub struct Engine<P, Tz: TimeZone> {
    db: Db,
    config: Config,
    probe: P,
    tz: Tz,
    interval_seconds: u32,
    spans: SpanBuilder<Tz>,
    /// Closed spans that a failed save left behind.
    unsaved: Vec<Span>,
    last_save: i64,
    probe_failing: bool,
    commands_failing: bool,
}

impl<P: ActivityProbe, Tz: TimeZone> Engine<P, Tz> {
    /// Records the start and picks up where the last stored span ended.
    pub fn start(mut db: Db, config: Config, probe: P, tz: Tz, now: i64) -> anyhow::Result<Self> {
        db.record_event(now, SystemEvent::AppStart)
            .context("recording the start of the app")?;
        let last_end = db
            .last_span_end()
            .context("looking up the last stored span")?;

        let interval_seconds = interval_seconds(&config);
        let mut spans =
            SpanBuilder::new(tz.clone(), interval_seconds, config.settings.day_boundary);
        match last_end {
            Some(end) if end <= now => spans = spans.continuing_from(end),
            // Continuing from there would ignore every reading until the clock catches up.
            Some(_) => warn!("the last stored span ends in the future; was the clock wrong?"),
            None => {}
        }
        Ok(Self {
            db,
            config,
            probe,
            tz,
            interval_seconds,
            spans,
            unsaved: Vec::new(),
            last_save: now,
            probe_failing: false,
            commands_failing: false,
        })
    }

    /// Time between two readings.
    fn interval(&self) -> Duration {
        Duration::from_secs(u64::from(self.interval_seconds))
    }

    /// Takes one reading and saves if something changed or the last save is long enough ago.
    pub fn tick(&mut self, now: i64) {
        let changed = self.track(now);
        if changed || now.abs_diff(self.last_save) >= SAVE_EVERY_SECONDS {
            self.save(now);
        }
    }

    /// Adds one reading to the spans. Returns whether that closed any.
    fn track(&mut self, now: i64) -> bool {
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
        // Work Mode and starting the day don't exist yet.
        let context = Context {
            work_mode: false,
            day_type: None,
            local_time,
            work_ended: false,
        };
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
                    info!(id, command = ?pending.command, "command carried out");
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
pub fn spawn<P, Tz>(
    engine: Engine<P, Tz>,
    now: impl Fn() -> i64 + Send + 'static,
) -> anyhow::Result<EngineHandle>
where
    P: ActivityProbe + Send + 'static,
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

    use chrono::{FixedOffset, NaiveDate};
    use lifescheduler_core::activity::{AWAY, ActivityState};
    use lifescheduler_core::classify::UNCATEGORIZED;
    use lifescheduler_core::config::DEFAULT_CONFIG_TOML;
    use lifescheduler_core::day::DayType;
    use lifescheduler_core::spans::DEVICE_OFF;
    use lifescheduler_core::time::ClockTime;
    use lifescheduler_storage::{Command, send_command};

    use super::*;
    use crate::platform::fake::FakeProbe;

    type TestEngine = Engine<FakeProbe, FixedOffset>;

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

    fn engine_with(db: Db, now: i64) -> TestEngine {
        Engine::start(db, Config::built_in(), coding(), tz(), now).unwrap()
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
        let engine = Engine::start(Db::open(&path).unwrap(), config, coding(), tz(), t0).unwrap();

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

    fn notion() -> FakeProbe {
        FakeProbe::using("Notion.exe", "Notes")
    }

    /// The default config with one more rule: Notion belongs to Projects.
    fn config_with_notion() -> Config {
        let rule =
            "\n[[rule]]\nname = \"Notion\"\ncategory = \"Projects\"\nexe = [\"Notion.exe\"]\n";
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
            span(yesterday, t0 - 24 * HOUR, "Notion.exe", UNCATEGORIZED),
            span(today(), t0 - 3 * HOUR, "Notion.exe", UNCATEGORIZED),
            span(today(), t0 - 2 * HOUR, "Notion.exe", "Games"),
            span(today(), t0 - HOUR, "other.exe", UNCATEGORIZED),
        ];
        let mut db = Db::open_in_memory().unwrap();
        db.save_spans(&before).unwrap();
        let mut engine = engine_with(db, t0);

        engine.reload(config_with_notion(), t0);

        assert_eq!(engine.db.spans_on(yesterday).unwrap(), before[..1]);
        let moved = Span {
            category: PROJECTS.to_owned(),
            rule: Some("Notion".to_owned()),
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
        engine.probe = notion();
        run_ticks(&mut engine, t0, t0 + 62);
        assert_eq!(saved_since(&engine, t0), [row(0, 60, UNCATEGORIZED)]);
        engine.reload(config_with_notion(), t0 + 61);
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
        engine.probe = notion();
        run_ticks(&mut engine, t0, t0 + 10);
        engine.probe = leetcode();
        run_ticks(&mut engine, t0 + 10, t0 + 20);
        engine.reload(config_with_notion(), t0 + 20);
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
        engine.probe = notion();
        run_ticks(&mut engine, boundary - 20, boundary);
        engine.reload(config_with_notion(), boundary + 1);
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
        let mut engine = Engine::start(db, config, coding(), tz(), t0).unwrap();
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
        let engine = Engine::start(Db::open(&path).unwrap(), slow, notion(), tz(), t0).unwrap();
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
        let mut fast = config_with_notion();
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
            focus_category: None,
        }
    }

    fn day(day_type: DayType, started_at: i64, work_ended_at: Option<i64>) -> StoredDay {
        StoredDay {
            day_type,
            focus_category: None,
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
        engine.db.add_command(t0, &start_day(DayType::Wfh)).unwrap();
        engine.run_commands(|| t0 + 1);
        assert_eq!(
            engine.db.day_on(today()).unwrap(),
            Some(day(DayType::Wfh, t0, None))
        );
        engine
            .db
            .add_command(t0 + 60, &Command::EndWorkday)
            .unwrap();
        engine.run_commands(|| t0 + 61);
        assert_eq!(
            engine.db.day_on(today()).unwrap(),
            Some(day(DayType::Wfh, t0, Some(t0 + 60)))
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
        add(&mut engine, t0, start_day(DayType::Wfh));
        add(&mut engine, t0 + 1, start_day(DayType::Weekend));
        add(&mut engine, t0 + 2, Command::Replan);
        engine
            .db
            .connection()
            .execute_batch(
                "INSERT INTO command (created_at, kind, payload) VALUES (1, 'make_tea', '{}')",
            )
            .unwrap();
        add(&mut engine, t0 + 3, Command::EndWorkday);

        engine.run_commands(|| t0 + 5);

        assert_eq!(
            engine.db.day_on(today()).unwrap(),
            Some(day(DayType::Wfh, t0, Some(t0 + 3)))
        );
        assert_eq!(
            outcomes(&engine),
            [
                (Some(t0 + 5), None),
                failed(t0 + 5, "the day has already been started"),
                failed(t0 + 5, "planning is not available yet"),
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
        for command in [
            Command::Replan,
            start_day(DayType::Wfh),
            Command::EndWorkday,
        ] {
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
                failed(t0 + 2, "planning is not available yet"),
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
        let engine = Engine::start(Db::open(&path).unwrap(), slow, coding(), tz(), t0).unwrap();
        let handle = spawn(engine, move || t0 + 5).unwrap();
        let window = Db::open_read_only(&path).unwrap();
        // One after the other, so the second one can't be found by the first look.
        for (at, command, expected) in [
            (t0, start_day(DayType::Wfh), day(DayType::Wfh, t0, None)),
            (
                t0 + 1,
                Command::EndWorkday,
                day(DayType::Wfh, t0, Some(t0 + 1)),
            ),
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
        let engine = Engine::start(db, config, coding(), tz(), eight_pm()).unwrap();
        assert_eq!(engine.interval(), Duration::from_secs(1));
    }
}
