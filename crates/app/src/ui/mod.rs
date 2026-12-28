//! The main window and its pages. It runs in a process of its own that ends when the window is
//! closed, so the always-on daemon never carries the memory of the window toolkit. The next one
//! opens as this one was left.

mod category_order;
#[cfg(test)]
mod drawing;
mod end_workday;
mod plan_list;
mod request;
mod start_day;
mod time_list;
mod timeline;
mod today;
mod window_state;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Context as _;
use chrono::{Local, Utc};
use eframe::egui;
use lifescheduler_storage::Db;
use tracing::{error, info, warn};

use self::end_workday::EndWorkdayView;
use self::plan_list::CategoryColors;
use self::start_day::StartDayView;
use self::today::TodayView;
use self::window_state::{Position, Seen, WindowState};
use crate::cli::Page;
use crate::paths::AppPaths;
use crate::platform::windows::page_signal::{self, PageSignals};
use crate::platform::windows::single_instance::{SingleInstance, UI_MUTEX_NAME};
use crate::platform::windows::{monitors, ui_window};
use crate::{config_file, icon, logging};

const WINDOW_TITLE: &str = "LifeScheduler";
const ICON_SIZE: u32 = 64;
/// How often the window reads the database again and saves its own state if that has changed.
const REFRESH_EVERY: Duration = Duration::from_secs(2);
/// The same while the tray app is about to answer.
const REFRESH_SOON: Duration = Duration::from_millis(200);

/// Space between the parts of a page, in points.
const SECTION_GAP: f32 = 12.0;

/// How often to look again while another UI process is still starting or closing.
const CLAIM_PAUSE: Duration = Duration::from_millis(50);
/// How many times to look before giving up; with the pause above about 2 seconds.
const CLAIM_TRIES: u32 = 40;

/// Shows the window until the user closes it, on `page` or on the one it had when it was last open.
/// If the window is already open, brings it to the front on that page instead.
pub fn run(page: Option<Page>) -> anyhow::Result<()> {
    let lock = claim(
        CLAIM_TRIES,
        CLAIM_PAUSE,
        || SingleInstance::acquire(UI_MUTEX_NAME).context("checking for an open window"),
        || {
            // First, so that the window already changes while it comes to the front.
            if let Some(page) = page {
                page_signal::send(page.name());
            }
            ui_window::bring_to_front(WINDOW_TITLE)
        },
    )?;
    let Some(_lock) = lock else {
        return Ok(());
    };

    let paths = AppPaths::resolve()?;
    paths.create_dirs()?;
    let _log_guard = logging::init(&paths.log_dir)?;
    info!(?page, "window opening");

    let result = show(page, &paths);
    match &result {
        Ok(()) => info!("window closed"),
        Err(e) => error!("window failed: {e:#}"),
    }
    result
}

/// Opens the window and returns once it is closed.
fn show(page: Option<Page>, paths: &AppPaths) -> anyhow::Result<()> {
    let config = config_file::load(&paths.config_file);
    if let Some(problem) = &config.error {
        // The daemon has already told the user.
        error!("using the built-in config because {problem}");
    }
    let boundary = config.config.settings.day_boundary;
    let work_end_latest = config.config.wfh.work_end_latest;
    let colors = CategoryColors::new(&config.config.categories);
    let state = state_to_open(&paths.window_file, page);
    let order = config.config.planning_order();
    let order: Vec<String> = order.into_iter().map(str::to_owned).collect();
    // Before there is a window: another process that finds one may ask for a page right away.
    let signals = PageSignals::listen(&Page::ALL.map(Page::name))
        .inspect_err(|e| warn!("the open window can't be sent to another page: {e}"))
        .ok();
    let (page_requests, requested_pages) = mpsc::channel();
    let app = MainWindow {
        today: TodayView::new(paths.db_file.clone(), Local, boundary, colors),
        start_day: StartDayView::new(
            paths.db_file.clone(),
            Local,
            boundary,
            work_end_latest,
            order.clone(),
        ),
        end_workday: EndWorkdayView::new(paths.db_file.clone(), Local, boundary, order),
        requested_pages,
        next_refresh: Instant::now(),
        state,
        saved_state: state,
        state_file: paths.window_file.clone(),
        next_save: Instant::now() + REFRESH_EVERY,
    };

    let mut viewport = egui::ViewportBuilder::default()
        .with_title(WINDOW_TITLE)
        .with_inner_size(state.size)
        .with_maximized(state.maximized)
        .with_icon(egui::IconData {
            rgba: icon::circle_rgba(ICON_SIZE),
            width: ICON_SIZE,
            height: ICON_SIZE,
        });
    if let Some(position) = state.position {
        viewport = viewport.with_position([position.x, position.y]);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    let create = Box::new(move |cc: &eframe::CreationContext<'_>| {
        if let Some(signals) = signals {
            let ctx = cc.egui_ctx.clone();
            // Ends together with the process.
            thread::Builder::new()
                .name("page-signals".to_owned())
                .spawn(move || pass_on(&signals, &page_requests, &ctx))?;
        }
        Ok(Box::new(app) as Box<dyn eframe::App>)
    });
    eframe::run_native(WINDOW_TITLE, options, create)
        .map_err(|e| anyhow::anyhow!("{e}"))
        .context("showing the window")
}

/// Sends every page that another process asks for to the window and wakes it up.
fn pass_on(signals: &PageSignals, requests: &Sender<Page>, ctx: &egui::Context) {
    loop {
        match signals.wait() {
            Ok(index) => {
                let Some(&page) = Page::ALL.get(index) else {
                    continue;
                };
                if requests.send(page).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
            Err(e) => {
                warn!("the open window can't be sent to another page any more: {e}");
                return;
            }
        }
    }
}

/// How to open the window: as `file` says, but on `page` if one is asked for, and never out of
/// reach.
fn state_to_open(file: &Path, page: Option<Page>) -> WindowState {
    let mut state = WindowState::read(file).unwrap_or_else(|e| {
        warn!("opening the window as if for the first time: {e:#}");
        WindowState::default()
    });
    if let Some(page) = page {
        state.page = page;
    }
    if let Some(screen) = state.title_bar().and_then(monitors::work_area_near) {
        state.move_into_reach(screen);
    }
    state
}

/// Connects the pages to the clock and the screen, and remembers how the window looks.
struct MainWindow {
    today: TodayView<Local>,
    start_day: StartDayView<Local>,
    end_workday: EndWorkdayView<Local>,
    /// Pages that other processes have asked for.
    requested_pages: Receiver<Page>,
    next_refresh: Instant,
    state: WindowState,
    /// What `state_file` was last given.
    saved_state: WindowState,
    state_file: PathBuf,
    next_save: Instant,
}

impl MainWindow {
    /// Reads the database again.
    fn refresh(&mut self) {
        let now = Utc::now().timestamp();
        self.today.refresh(now);
        self.start_day.refresh(now);
        self.end_workday.refresh(now);
    }

    fn save_state(&mut self) {
        if self.state == self.saved_state {
            return;
        }
        if let Err(e) = self.state.save(&self.state_file) {
            warn!("could not remember how the window looks: {e:#}");
        }
        // Also after a failure, so that it is logged once per change and not every time.
        self.saved_state = self.state;
    }
}

impl eframe::App for MainWindow {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.state.observe(ctx.input(seen));
        let now = Instant::now();
        if let Some(page) = self.requested_pages.try_iter().last() {
            info!(?page, "asked for by another process");
            self.state.page = page;
            // What the window knows may be 2 seconds old.
            self.next_refresh = now;
        }
        // Dragging the window changes it many times a second.
        if now >= self.next_save {
            self.save_state();
            self.next_save = now + REFRESH_EVERY;
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let now = Instant::now();
        // Moving the mouse draws many times a second; that is no reason to read each time.
        if now >= self.next_refresh {
            self.refresh();
            self.next_refresh = now + REFRESH_EVERY;
        }
        let steps = NextSteps {
            start_day: !self.start_day.is_started(),
            end_workday: self.end_workday.is_workday_running(),
        };
        self.state.page = page_to_show(self.state.page, steps);
        egui::CentralPanel::default().show(ui, |ui| {
            page_buttons(ui, &mut self.state.page, steps);
            ui.separator();
            match self.state.page {
                Page::Today => self.today.draw(ui, &mut self.state.whole_day),
                Page::StartDay => self.start_day.draw(ui, Utc::now().timestamp()),
                Page::EndWorkday => self.end_workday.draw(ui, Utc::now().timestamp()),
            }
        });
        if self.start_day.is_answer_due() || self.end_workday.is_answer_due() {
            self.next_refresh = self.next_refresh.min(now + REFRESH_SOON);
        }
        ui.ctx()
            .request_repaint_after(self.next_refresh.saturating_duration_since(now));
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_state();
    }
}

/// The database in `file`, opened for reading the first time it is needed.
fn opened<'a>(db: &'a mut Option<Db>, file: &Path) -> anyhow::Result<&'a Db> {
    Ok(match db {
        Some(db) => db,
        closed => closed.insert(
            Db::open_read_only(file).with_context(|| format!("opening {}", file.display()))?,
        ),
    })
}

/// What the user can do next. Each of these has a page that is only there until it is done.
#[derive(Debug, Clone, Copy)]
struct NextSteps {
    start_day: bool,
    end_workday: bool,
}

/// The page to show when `page` is asked for: Today if it has nothing left to do.
fn page_to_show(page: Page, steps: NextSteps) -> Page {
    match page {
        Page::StartDay if !steps.start_day => Page::Today,
        Page::EndWorkday if !steps.end_workday => Page::Today,
        page => page,
    }
}

fn page_title(page: Page) -> &'static str {
    match page {
        Page::Today => "Today",
        Page::StartDay => "Start day",
        Page::EndWorkday => "End workday",
    }
}

/// Draws a button for every page that can be shown, and changes `page` when one is clicked.
fn page_buttons(ui: &mut egui::Ui, page: &mut Page, steps: NextSteps) {
    ui.horizontal(|ui| {
        for choice in Page::ALL {
            if page_to_show(choice, steps) == choice {
                ui.selectable_value(page, choice, page_title(choice));
            }
        }
    });
}

/// What the toolkit knows about the window right now.
fn seen(input: &egui::InputState) -> Seen {
    let window = input.viewport();
    Seen {
        minimized: window.minimized.unwrap_or(false),
        maximized: window.maximized.unwrap_or(false),
        size: window.inner_rect.map(|rect| rect.size().into()),
        position: window.outer_rect.map(|rect| Position {
            x: rect.min.x,
            y: rect.min.y,
            scale: input.pixels_per_point(),
        }),
    }
}

/// Decides whether this process shows the window. `acquire` takes the lock that only one UI
/// process can hold; `show_open` brings the window of the holder to the front, if it has one.
/// Returns the lock, or `None` when this process has nothing left to do.
fn claim<L>(
    tries: u32,
    pause: Duration,
    mut acquire: impl FnMut() -> anyhow::Result<Option<L>>,
    mut show_open: impl FnMut() -> bool,
) -> anyhow::Result<Option<L>> {
    for _ in 0..tries {
        if let Some(lock) = acquire()? {
            return Ok(Some(lock));
        }
        if show_open() {
            return Ok(None);
        }
        // The holder has no window: it is still starting, or its window has just closed.
        thread::sleep(pause);
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs `claim` with 3 tries. The lock is free from try `free_from` on and the other window
    /// can be found from try `window_from` on (1-based). Returns whether this process got the
    /// lock, and how many times it asked for the lock and for the window.
    fn claimed(free_from: u32, window_from: u32) -> (bool, u32, u32) {
        let (mut asked, mut looked) = (0, 0);
        let lock = claim(
            3,
            Duration::ZERO,
            || {
                asked += 1;
                Ok((asked >= free_from).then_some(()))
            },
            || {
                looked += 1;
                looked >= window_from
            },
        )
        .unwrap();
        (lock.is_some(), asked, looked)
    }

    /// The state to open with when the file holds `text`, or doesn't exist.
    fn opened(test: &str, text: Option<&str>, page: Option<Page>) -> WindowState {
        let name = format!("lifescheduler-open-{test}-{}.toml", std::process::id());
        let file = std::env::temp_dir().join(name);
        let _ = std::fs::remove_file(&file);
        if let Some(text) = text {
            std::fs::write(&file, text).unwrap();
        }
        let state = state_to_open(&file, page);
        let _ = std::fs::remove_file(&file);
        state
    }

    #[test]
    fn the_window_opens_as_it_was_left() {
        let text = "page = \"today\"\nmaximized = true\nwidth = 500.0\nheight = 600.0";
        for page in [None, Some(Page::Today)] {
            let state = opened("left", Some(text), page);
            assert_eq!(state.page, Page::Today);
            assert_eq!((state.maximized, state.size), (true, [500.0, 600.0]));
        }
    }

    #[test]
    fn a_missing_or_broken_state_file_never_stops_the_window() {
        for (test, text) in [("missing", None), ("broken", Some("page = = ["))] {
            assert_eq!(opened(test, text, None), WindowState::default(), "{test}");
        }
    }

    #[test]
    fn a_window_left_on_a_screen_that_is_gone_opens_within_reach() {
        let text = "x = 90000.0\ny = 90000.0\nscale = 1.0";
        let position = opened("gone", Some(text), None).position.unwrap();
        assert!(
            position.x < 90_000.0 && position.y < 90_000.0,
            "{position:?}"
        );
    }

    #[test]
    fn a_page_with_nothing_left_to_do_leads_to_today() {
        for (page, steps, expected) in [
            (Page::StartDay, TO_START, Page::StartDay),
            (Page::StartDay, WORKING, Page::Today),
            (Page::StartDay, NOTHING, Page::Today),
            (Page::EndWorkday, TO_START, Page::Today),
            (Page::EndWorkday, WORKING, Page::EndWorkday),
            (Page::EndWorkday, NOTHING, Page::Today),
            (Page::Today, TO_START, Page::Today),
            (Page::Today, WORKING, Page::Today),
        ] {
            assert_eq!(page_to_show(page, steps), expected, "{page:?}, {steps:?}");
        }
    }

    const TO_START: NextSteps = NextSteps {
        start_day: true,
        end_workday: false,
    };
    const WORKING: NextSteps = NextSteps {
        start_day: false,
        end_workday: true,
    };
    const NOTHING: NextSteps = NextSteps {
        start_day: false,
        end_workday: false,
    };

    #[test]
    fn the_page_buttons_change_the_page_and_are_only_there_while_there_is_something_to_do() {
        let texts = |steps| drawing::texts(|ui| page_buttons(ui, &mut { Page::Today }, steps));
        assert_eq!(texts(TO_START), ["Today", "Start day"]);
        assert_eq!(texts(WORKING), ["Today", "End workday"]);
        assert_eq!(texts(NOTHING), ["Today"]);
        let mut page = Page::Today;
        for (label, steps, expected) in [
            ("Start day", TO_START, Page::StartDay),
            ("Today", TO_START, Page::Today),
            ("End workday", WORKING, Page::EndWorkday),
        ] {
            drawing::click(label, 0, |ui| page_buttons(ui, &mut page, steps));
            assert_eq!(page, expected);
        }
    }

    const NEVER: u32 = u32::MAX;

    #[test]
    fn the_first_process_shows_the_window() {
        assert_eq!(claimed(1, NEVER), (true, 1, 0));
    }

    #[test]
    fn a_second_process_brings_the_open_window_to_the_front_and_ends() {
        assert_eq!(claimed(NEVER, 1), (false, 1, 1));
    }

    #[test]
    fn a_window_that_is_just_closing_is_replaced_by_a_new_one() {
        assert_eq!(claimed(3, NEVER), (true, 3, 2));
    }

    #[test]
    fn a_window_that_is_just_opening_is_waited_for() {
        assert_eq!(claimed(NEVER, 2), (false, 2, 2));
    }

    #[test]
    fn waiting_ends_when_nothing_happens() {
        assert_eq!(claimed(NEVER, NEVER), (false, 3, 3));
    }

    #[test]
    fn a_lock_that_cannot_be_checked_is_an_error() {
        let result = claim::<()>(3, Duration::ZERO, || anyhow::bail!("no lock"), || true);
        assert_eq!(result.unwrap_err().to_string(), "no lock");
    }
}
