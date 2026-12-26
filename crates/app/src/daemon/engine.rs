//! The engine: takes a reading every few seconds, turns readings into spans and saves them. It
//! runs on its own thread and is the only owner of the tracking state and the database.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Context as _;
use chrono::TimeZone;
use lifescheduler_core::activity::{self, Context};
use lifescheduler_core::config::Config;
use lifescheduler_core::spans::{Span, SpanBuilder};
use lifescheduler_core::time::local_clock_time;
use lifescheduler_storage::{Db, SystemEvent};
use tracing::{error, info, warn};

use super::events::Event;
use crate::platform::ActivityProbe;

/// The longest a growing span stays unsaved, in seconds: what a crash can cost.
const SAVE_EVERY_SECONDS: u64 = 60;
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
}

impl<P: ActivityProbe, Tz: TimeZone> Engine<P, Tz> {
    /// Records the start and picks up where the last stored span ended.
    pub fn start(mut db: Db, config: Config, probe: P, tz: Tz, now: i64) -> anyhow::Result<Self> {
        db.record_event(now, SystemEvent::AppStart)
            .context("recording the start of the app")?;
        let last_end = db
            .last_span_end()
            .context("looking up the last stored span")?;

        // Zero would mean reading without a pause.
        let interval_seconds = config.settings.sample_interval_seconds.max(1);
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

    /// Saves the span still growing and records the stop.
    pub fn stop(&mut self, now: i64) {
        self.save(now);
        if let Err(e) = self.db.record_event(now, SystemEvent::AppStop) {
            error!("could not record the stop of the app: {e}");
        }
    }

    /// Takes readings and handles events until told to stop. `now` reads the clock.
    fn run(mut self, events: &Receiver<Event>, now: impl Fn() -> i64) {
        let interval = self.interval();
        let mut next_tick = Instant::now();
        let done = loop {
            let wait = next_tick.saturating_duration_since(Instant::now());
            match events.recv_timeout(wait) {
                Ok(Event::System { at, event }) => self.on_system_event(at, event),
                Ok(Event::Stop { at, done }) => {
                    self.stop(at);
                    break Some(done);
                }
                Err(RecvTimeoutError::Timeout) => {
                    self.tick(now());
                    // After a sleep or a slow save, carry on from now instead of catching up.
                    next_tick = (next_tick + interval).max(Instant::now());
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
    use lifescheduler_core::spans::DEVICE_OFF;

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

    #[test]
    fn an_interval_of_zero_counts_as_one_second() {
        let mut config = Config::built_in();
        config.settings.sample_interval_seconds = 0;
        let db = Db::open_in_memory().unwrap();
        let engine = Engine::start(db, config, coding(), tz(), eight_pm()).unwrap();
        assert_eq!(engine.interval(), Duration::from_secs(1));
    }
}
