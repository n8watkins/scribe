//! The mark of all-day listening on the screen (`ui/listening-mark.slint`):
//! a small window over other apps that always says what the microphone is
//! doing. What it says is what the tray icon's mark and words say
//! (`on_screen`); there is no mark until all-day listening is set up, but for
//! a call that is being recorded.
//!
//! It is the pill's kind of window (`pill_window`, `floating`, `win`): made
//! once, off screen, then only shown, hidden and moved with Windows calls,
//! and never activated, not by a click or a drag either. Unlike the pill it
//! is on the screen all day, so:
//!
//! - It is gone while a full-screen app is in front, where the pill, up for
//!   a moment, only lets clicks through.
//! - Nothing in it moves and no timer runs while the state stays the same.
//!   It is drawn again only when it says something else.
//!
//! When the microphone opens it says "Recording room" for ten seconds. The
//! window grows to the left for that and keeps its right edge, so it never
//! covers a pill at its right.
//!
//! While a call is recorded (docs/CALLS.md) it is a wide red one in the same
//! place, with the app's name, how long it has been and Stop. That one is
//! there whatever the settings say, and over a full-screen app too: a
//! recording never runs unseen.
#![forbid(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use scribe_core::{
    ambient::{pages::store::Uuid, shown},
    core::{Core, CoreCell},
    events::CoreEvent,
    settings::AppSettings,
};
use slint::{ComponentHandle, Timer, TimerMode};

use crate::floating::{self, Floating, Press, phys};
use crate::on_screen::{Main, Mark, NoticeKind, Recording, Shown, Told};
use crate::pill::{MOVE_PERSIST_DEBOUNCE, layout_for};
use crate::place::{self, Rect};
use crate::question_window;
use crate::state::ShellState;
use crate::ui::{MarkShape, MarkWindow};

/// The mark's width and height, in logical pixels.
const SIZE: f32 = 32.0;
/// Between the mark and the pill, in logical pixels.
const GAP: f32 = 8.0;
/// What it says when the microphone opens, and for how long.
pub const OPENED: &str = "Recording room";
pub const OPENED_FOR: Duration = Duration::from_secs(10);

/// What a click on the mark asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Clicked {
    /// What the state offered.
    Main(Main),
    /// The call that is being recorded, in the Timeline.
    OpenRecording,
    /// Ends the recording of this call, in the app of this name.
    Stop { call: Uuid, app: String },
}

thread_local! {
    /// The time a test says it is, in microseconds since 1970.
    static NOW: Cell<Option<i64>> = const { Cell::new(None) };
    static MARK: RefCell<Option<Controller>> = const { RefCell::new(None) };
    /// Set while the mark's window is being made, for the backend's window
    /// attributes hook (`window::select_backend`).
    static CREATING: Cell<bool> = const { Cell::new(false) };
}

/// Whether the window being made now is the mark's.
pub fn creating() -> bool {
    CREATING.with(Cell::get)
}

/// Says what time it is, in microseconds since 1970, for tests.
pub fn set_now(micros: i64) {
    NOW.set(Some(micros));
}

/// In microseconds since 1970.
pub(crate) fn now() -> i64 {
    NOW.get().unwrap_or_else(|| {
        let since = SystemTime::now().duration_since(UNIX_EPOCH);
        since.map_or(0, |since| since.as_micros() as i64)
    })
}

/// How long it has been since `since`, as a clock counts it: "12:04", and
/// "1:02:04" after an hour. And when that changes next. `since_ms` is in
/// milliseconds since 1970 ([`Recording::since_ms`]), `now` in microseconds.
pub fn how_long(since_ms: i64, now: i64) -> (String, Duration) {
    let gone = (now - since_ms * 1000).max(0) as u64;
    let seconds = gone / 1_000_000;
    let (hours, minutes, rest) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    let text = match hours {
        0 => format!("{minutes}:{rest:02}"),
        _ => format!("{hours}:{minutes:02}:{rest:02}"),
    };
    (text, Duration::from_micros(1_000_000 - gone % 1_000_000))
}

/// The settings the mark reads.
#[derive(Clone, Debug, PartialEq)]
struct MarkSettings {
    show: bool,
    /// The saved place of its top left corner, in physical pixels.
    saved: Option<(i32, i32)>,
    /// The pill's size while it records, in logical pixels: the mark starts
    /// beside it.
    pill: (f32, f32),
}

impl From<&AppSettings> for MarkSettings {
    fn from(settings: &AppSettings) -> Self {
        let recording = scribe_core::app_state::AppStatus::Recording;
        Self {
            show: settings.show_listening_mark,
            saved: settings.listening_mark_x.zip(settings.listening_mark_y),
            pill: layout_for(&settings.pill_display_mode, Some(&recording), false).size(),
        }
    }
}

/// Starts the mark on the UI thread. `clicked` does what a click asks for
/// (`tray_menu::mark_clicked`).
pub fn start(cell: CoreCell, settings: &AppSettings, clicked: impl Fn(Clicked) + 'static) {
    let controller = Controller {
        cell,
        clicked: Rc::new(clicked),
        settings: settings.into(),
        told: Told::default(),
        state: None,
        ui: None,
        made: false,
        #[cfg(windows)]
        made_poll: Timer::default(),
        native: Floating::default(),
        own: MarkSettings::from(settings).saved,
        followed: false,
        full_screen: false,
        shown: false,
        opened: false,
        opened_timer: Timer::default(),
        ticks: Timer::default(),
        stopping: None,
        press: None,
        persist_timer: Timer::default(),
    };
    MARK.with(|mark| *mark.borrow_mut() = Some(controller));
}

/// Starts the mark on the running engine, on the UI thread: it follows the
/// engine's events from now on.
pub fn start_on(
    core: &Core,
    cell: CoreCell,
    state: &ShellState,
    clicked: impl Fn(Clicked) + 'static,
) {
    state.on_event(|event| {
        if !matches!(
            event,
            CoreEvent::Listening(_) | CoreEvent::Calls(_) | CoreEvent::SettingsChanged(_)
        ) {
            return;
        }
        let event = event.clone();
        // Fails only once the event loop is gone.
        let _ = slint::invoke_from_event_loop(move || {
            with(|mark| mark.on_event(&event));
        });
    });
    let settings = core.backend().db().and_then(|db| db.get_settings());
    let settings = settings.unwrap_or_else(|error| {
        log::warn!(
            "The listening mark could not read the settings; it starts with the usual ones. {}",
            error.message
        );
        AppSettings::default()
    });
    start(cell, &settings, clicked);
    // It may have been told before the mark followed.
    for event in state.told() {
        with(|mark| mark.on_event(&event));
    }
}

/// Ends the mark: it leaves the screen at once, then its window goes.
pub fn stop() {
    let mark = MARK.with(|mark| mark.borrow_mut().take());
    if let Some(mut mark) = mark {
        mark.follow_app_in_front(false);
        mark.hide_window();
    }
}

/// Runs `f` on the mark, if it exists and is not already in use.
pub fn with<R>(f: impl FnOnce(&mut Controller) -> R) -> Option<R> {
    MARK.with(|mark| {
        mark.try_borrow_mut()
            .ok()
            .and_then(|mut mark| mark.as_mut().map(f))
    })
}

/// Ends the recording of `call`, a call in `app`, from wherever it was asked
/// for, on the UI thread. Until both sides are closed the mark says
/// "Stopping"; when they don't close, the card says what that means.
pub fn stop_recording(core: &Core, call: Uuid, app: String) {
    with(|mark| {
        mark.stopping = Some(call);
        mark.refresh();
    });
    core.listening().stop_recording(call, move |closed| {
        let app = app.clone();
        let _ = slint::invoke_from_event_loop(move || stopped(call, &app, closed));
    });
}

/// What became of it.
pub fn stopped(call: Uuid, app: &str, closed: bool) {
    if closed {
        // The engine says next that nothing is recorded any more.
        return;
    }
    with(|mark| {
        mark.stopping.take_if(|stopping| *stopping == call);
        mark.refresh();
    });
    question_window::not_stopped(app);
}

/// Another app came to the front, or may have changed its size since
/// (`only_on`, a look a moment later, which only ever hides the mark). In
/// full screen, the mark goes, but not the red one.
pub fn app_in_front(full_screen: bool, only_on: bool) {
    with(|mark| {
        let next = floating::next_out_of_the_way(mark.full_screen, full_screen, only_on);
        if next != mark.full_screen {
            mark.full_screen = next;
            mark.refresh();
        }
    });
}

/// The monitors, their resolution or their scaling changed: a mark on the
/// screen is placed again, one in the user's hand when it is let go.
pub fn displays_changed() {
    with(|mark| {
        if mark.shown {
            mark.place();
        }
    });
}

/// Whether the mark is being worked on right now (`pill_window::busy`).
#[cfg(windows)]
pub fn busy() -> bool {
    MARK.with(|mark| mark.try_borrow_mut().is_err())
}

/// The small mark is the right end of a wide one.
fn small_end(bounds: Rect) -> Rect {
    Rect {
        x: bounds.x + bounds.w - bounds.h,
        w: bounds.h,
        ..bounds
    }
}

/// The mark, on the UI thread.
pub struct Controller {
    cell: CoreCell,
    clicked: Rc<dyn Fn(Clicked)>,
    settings: MarkSettings,
    told: Told,
    /// What the mark says; `None` while there is none.
    state: Option<Shown>,
    ui: Option<MarkWindow>,
    /// The window exists and has its style; until then it is not touched.
    made: bool,
    /// Windows: looks for the native window until Slint has made it.
    #[cfg(windows)]
    made_poll: Timer,
    native: Floating,
    /// The user's own place for the top left corner of the small mark, from
    /// the settings or a drag. None: beside the pill.
    own: Option<(i32, i32)>,
    /// The app in front is followed: there is something to show.
    followed: bool,
    full_screen: bool,
    shown: bool,
    /// The microphone opened a moment ago.
    opened: bool,
    opened_timer: Timer,
    /// The red mark's clock, while that is on the screen.
    ticks: Timer,
    /// The call whose recording was told to stop.
    stopping: Option<Uuid>,
    press: Option<Press>,
    persist_timer: Timer,
}

impl Controller {
    /// The mark's window, once made (for tests).
    pub fn window(&self) -> Option<&MarkWindow> {
        self.ui.as_ref()
    }

    /// Whether the window is on screen.
    pub fn shown(&self) -> bool {
        self.shown
    }

    /// Where the window is, in physical screen pixels.
    pub fn bounds(&self) -> Rect {
        self.native.bounds(self.slint_window())
    }

    /// Where the small mark is, or would be while it is not on the screen: the
    /// card with a question stands beside it (`question_window`). `scale_at`
    /// is the scale at a point of the screen, for a mark without a window.
    pub fn spot(&self, scale_at: impl Fn((i32, i32)) -> f32) -> Rect {
        if self.shown {
            return match self.recording() {
                Some(_) => self.bounds(),
                None => small_end(self.bounds()),
            };
        }
        let main = floating::primary();
        let middle = (main.x + main.w / 2, main.y + main.h / 2);
        self.small(&floating::monitors(), scale_at(self.own.unwrap_or(middle)))
    }

    /// Where the small mark goes: the user's own place when it can be seen
    /// there, else beside the pill on the main monitor.
    fn small(&self, monitors: &[Rect], scale: f32) -> Rect {
        let size = (phys(SIZE, scale), phys(SIZE, scale));
        let own = self
            .own
            .and_then(|own| place::own_place(monitors, own, size));
        let (x, y) = own.unwrap_or_else(|| {
            let (w, h) = self.settings.pill;
            let pill = (phys(w, scale), phys(h, scale));
            place::beside_pill(floating::primary(), pill, phys(GAP, scale), size)
        });
        Rect {
            x,
            y,
            w: size.0,
            h: size.1,
        }
    }

    fn recording(&self) -> Option<&Recording> {
        self.state.as_ref()?.recording.as_ref()
    }

    /// Takes in one engine event.
    pub fn on_event(&mut self, event: &CoreEvent) {
        match event {
            CoreEvent::SettingsChanged(settings) => {
                let settings = MarkSettings::from(settings);
                if settings == self.settings {
                    return;
                }
                if settings.saved != self.settings.saved && self.press.is_none() {
                    self.own = settings.saved;
                }
                self.settings = settings;
            }
            CoreEvent::Listening(_) | CoreEvent::Calls(_) => {
                let state = self.told.take_in(event).flatten();
                let state = state.filter(Shown::has_a_mark);
                if state == self.state {
                    return;
                }
                let hears = |state: &Option<Shown>| state.as_ref().is_some_and(|s| s.hears);
                let (heard, hears) = (hears(&self.state), hears(&state));
                self.state = state;
                let recorded = self.recording().map(|recording| recording.id);
                self.stopping.take_if(|call| Some(*call) != recorded);
                if hears && !heard {
                    self.opened = true;
                    self.opened_timer
                        .start(TimerMode::SingleShot, OPENED_FOR, || {
                            with(|mark| {
                                mark.opened = false;
                                mark.refresh();
                            });
                        });
                } else if !hears {
                    self.opened = false;
                    self.opened_timer.stop();
                }
            }
            _ => return,
        }
        self.refresh();
    }

    /// Brings the window in line with the state.
    fn refresh(&mut self) {
        let records = self.recording().is_some();
        let wanted = records || self.settings.show && self.state.is_some();
        if wanted != self.followed {
            self.follow_app_in_front(wanted);
        }
        let visible = wanted && (records || !self.full_screen);
        if !(visible && records) {
            self.ticks.stop();
        }
        if self.ui.is_none() {
            if !visible {
                return;
            }
            if let Err(error) = self.make_window() {
                log::error!("The listening mark's window could not be made: {error}");
                return;
            }
        }
        if !self.made {
            // The window is still being made; it calls back when it is.
            return;
        }
        if !visible {
            self.press = None;
            self.hide_window();
            return;
        }
        self.write();
        self.place();
        if !self.shown {
            self.show_window();
            // Windows may tell a hidden window of a new scale only now.
            self.place();
        }
    }

    /// Follows the app in front only while there is a mark to hide from it.
    fn follow_app_in_front(&mut self, on: bool) {
        self.followed = on;
        #[cfg(windows)]
        if crate::window::on_winit() {
            self.full_screen = crate::win::watch_for_mark(on);
        }
    }

    /// Writes the state into the window. The words beside the mark change
    /// with the window's size ([`Controller::place`]).
    fn write(&self) {
        let (Some(ui), Some(state)) = (&self.ui, &self.state) else {
            return;
        };
        ui.set_shape(match state.mark {
            Mark::None => MarkShape::None,
            Mark::Listening => MarkShape::Listening,
            Mark::Paused => MarkShape::Paused,
            Mark::Away => MarkShape::Away,
            Mark::Answer => MarkShape::Answer,
            Mark::Problem => MarkShape::Problem,
            // Drawn another way.
            Mark::Recording => MarkShape::None,
        });
        ui.set_recording(state.recording.is_some());
        if let Some(recording) = &state.recording {
            self.write_recording(ui, state, recording);
            return;
        }
        ui.set_state(state.text.as_str().into());
        let click = match state.main {
            Main::Listening(shown::Main::TurnOn) => "Click to turn on listening - drag to move",
            Main::Listening(shown::Main::Pause) => "Click to pause listening - drag to move",
            Main::Listening(shown::Main::Resume) => "Click to resume listening - drag to move",
            Main::Listening(shown::Main::Answer) => "Click to answer in Scribe - drag to move",
            Main::Listening(shown::Main::KeepListening) => "Click to keep listening - drag to move",
            Main::OpenTimeline => "Click to open Scribe - drag to move",
            // Only with a recording, which has its own words.
            Main::StopRecording => "Drag to move",
        };
        ui.set_hint(click.into());
    }

    fn write_recording(&self, ui: &MarkWindow, state: &Shown, recording: &Recording) {
        ui.set_app(recording.app.as_str().into());
        // A question comes first, as on the card.
        let asks = state.question.is_some()
            || (recording.notices.iter()).any(|one| one.kind == NoticeKind::StillOnTheCall);
        ui.set_warns(
            match (asks, recording.notices.is_empty()) {
                (true, _) => "?",
                (false, false) => "!",
                (false, true) => "",
            }
            .into(),
        );
        ui.set_stopping(self.stopping == Some(recording.id));
        let notices = recording.notices.iter().map(|one| one.title.as_str());
        let said: Vec<&str> = [state.text.as_str()].into_iter().chain(notices).collect();
        ui.set_state(said.join(". ").into());
        ui.set_hint("Click to open it in the Timeline - drag to move".into());
        self.tick();
    }

    /// Writes how long the call has been recorded, now and every second.
    fn tick(&self) {
        let (Some(ui), Some(recording)) = (&self.ui, self.recording()) else {
            return;
        };
        let (time, next) = how_long(recording.since_ms, now());
        let room = time.replace(|digit: char| digit.is_ascii_digit(), "0");
        let wider = ui.get_time_room() != room.as_str();
        ui.set_time(time.into());
        if wider {
            ui.set_time_room(room.into());
            if self.shown {
                self.place();
            }
        }
        self.ticks.start(TimerMode::SingleShot, next, || {
            with(|mark| mark.tick());
        });
    }

    /// Gives the window its words, its size and its place
    /// ([`Controller::small`]). The own place is kept, so the mark goes back
    /// to it with its monitor. Not while the user holds it.
    fn place(&self) {
        let Some(ui) = &self.ui else { return };
        if self.press.is_some() {
            return;
        }
        ui.set_words(if self.opened { OPENED } else { "" }.into());
        let wide = self.opened || self.recording().is_some();
        let width = if wide { ui.get_wide() } else { SIZE };
        let monitors = floating::monitors();
        // Twice at most: a move to a monitor with another scale changes the
        // size.
        for _ in 0..2 {
            let scale = self.native.scale(self.slint_window());
            let small = self.small(&monitors, scale);
            let wide = (width * scale).ceil() as i32;
            let next = place::grown_left(&monitors, small, wide.max(small.w));
            if next != self.bounds() {
                log::debug!(
                    "The listening mark is placed at {},{}, {} wide ({} monitor(s))",
                    next.x,
                    next.y,
                    next.w,
                    monitors.len()
                );
                self.native.set_bounds(self.slint_window(), next);
                question_window::follow();
            }
            if self.native.scale(self.slint_window()) == scale {
                break;
            }
        }
    }

    // ----- the user's hand on the mark -----

    fn on_press(&mut self) {
        self.press = Some(Press::on(self.bounds()));
    }

    fn on_move(&mut self) {
        let scale = self.native.scale(self.slint_window());
        let Some(press) = self.press.as_mut() else {
            return;
        };
        press.moves += 1;
        if let Some((x, y)) = press.follow(floating::pointer(), scale) {
            self.native.move_to(self.slint_window(), x, y);
        }
    }

    /// The mark ends where the button went up, as the pill does
    /// (`pill_window`). A press that never became a drag is a click.
    fn on_release(&mut self) {
        let Some(mut press) = self.press.take() else {
            return;
        };
        let scale = self.native.scale(self.slint_window());
        if let Some((x, y)) = press.follow(floating::pointer(), scale) {
            self.native.move_to(self.slint_window(), x, y);
            question_window::follow();
            let small = small_end(self.bounds());
            self.own = Some((small.x, small.y));
            log::info!(
                "The listening mark was dragged to {},{} ({} moves seen)",
                small.x,
                small.y,
                press.moves
            );
            self.persist_timer
                .start(TimerMode::SingleShot, MOVE_PERSIST_DEBOUNCE, move || {
                    with(|mark| mark.save_position(small));
                });
        } else {
            self.on_click();
        }
        // What waited for the hand to let go.
        self.refresh();
    }

    /// A click, or a screen reader's default action: listening goes off or
    /// on, whichever the state offered. The red mark opens the Timeline, but
    /// not over a game or a film.
    fn on_click(&self) {
        let Some(state) = &self.state else { return };
        match state.recording {
            Some(_) if self.full_screen => {}
            Some(_) => self.tell(Clicked::OpenRecording),
            None => self.tell(Clicked::Main(state.main)),
        }
    }

    /// "Stop" on the red mark.
    fn on_stop(&self) {
        let Some(recording) = self.recording() else {
            return;
        };
        if self.stopping != Some(recording.id) {
            self.tell(Clicked::Stop {
                call: recording.id,
                app: recording.app.clone(),
            });
        }
    }

    /// On the next turn of the event loop, out of the mark: opening the main
    /// window may look at every window there is.
    fn tell(&self, what: Clicked) {
        match &what {
            Clicked::Main(Main::Listening(main)) => {
                log::info!("The listening mark was clicked: {main:?}");
            }
            Clicked::Main(main) => log::info!("The listening mark was clicked: {main:?}"),
            Clicked::OpenRecording => log::info!("The red mark was clicked"),
            Clicked::Stop { .. } => log::info!("Stop was clicked on the red mark"),
        }
        let clicked = self.clicked.clone();
        Timer::single_shot(Duration::ZERO, move || clicked(what));
    }

    /// Saves where a mark dragged to `at` is shown from now on, unless that
    /// is off every monitor or stored already (`pill_window`'s rule).
    fn save_position(&mut self, at: Rect) {
        let seen = place::own_place(&floating::monitors(), (at.x, at.y), (at.w, at.h));
        let Some((x, y)) = seen.filter(|_| seen != self.settings.saved) else {
            return;
        };
        self.settings.saved = seen;
        let Some(core) = self.cell.get() else { return };
        let spawned = std::thread::Builder::new()
            .name("mark-position".into())
            .spawn(move || {
                let mut patch = serde_json::Map::new();
                patch.insert("listeningMarkX".into(), x.into());
                patch.insert("listeningMarkY".into(), y.into());
                match scribe_core::settings_store::patch_settings_now(&core, &patch) {
                    Ok(_) => log::info!("Saved the listening mark's position {x},{y}"),
                    Err(error) => log::warn!(
                        "Could not save the listening mark's position. {}",
                        error.message
                    ),
                }
            });
        if let Err(error) = spawned {
            log::warn!("Could not save the listening mark's position. {error}");
        }
    }

    // ----- the native window -----

    /// Makes the window, as the pill's is made (`pill_window`).
    fn make_window(&mut self) -> Result<(), slint::PlatformError> {
        // Slint asks for the window's attributes as soon as the component is
        // made, and may make the native window only after `show` returns:
        // from here until it exists, the hook gives the mark's.
        CREATING.set(crate::window::on_winit());
        let ui = MarkWindow::new().inspect_err(|_| CREATING.set(false))?;
        ui.on_press(|| {
            with(Controller::on_press);
        });
        ui.on_drag_moved(|| {
            with(Controller::on_move);
        });
        ui.on_release(|| {
            with(Controller::on_release);
        });
        ui.on_activate(|| {
            with(|mark| mark.on_click());
        });
        ui.on_stop_pressed(|| {
            with(|mark| mark.on_stop());
        });
        #[cfg(windows)]
        if crate::window::on_winit() {
            if let Err(error) = ui.show() {
                CREATING.set(false);
                return Err(error);
            }
            self.ui = Some(ui);
            self.made_poll
                .start(TimerMode::Repeated, Duration::from_millis(5), || {
                    with(Controller::when_made);
                });
            return Ok(());
        }
        self.ui = Some(ui);
        self.made = true;
        Ok(())
    }

    /// Windows: once the window exists, hides and styles it, then shows
    /// what there is to show.
    #[cfg(windows)]
    fn when_made(&mut self) {
        let Some(hwnd) = self.slint_window().and_then(crate::win::hwnd_of) else {
            return;
        };
        self.made_poll.stop();
        CREATING.set(false);
        crate::win::hide(hwnd);
        crate::win::style_small(hwnd, crate::win::Small::Mark);
        self.native.adopt(hwnd);
        self.made = true;
        let first = self.native.bounds(self.slint_window());
        log::info!(
            "The listening mark's window {:#x} was made at {},{} (extended style {:#x})",
            hwnd.0,
            first.x,
            first.y,
            crate::win::ex_style(hwnd)
        );
        self.refresh();
    }

    fn slint_window(&self) -> Option<&slint::Window> {
        self.ui.as_ref().map(|ui| ui.window())
    }

    fn show_window(&mut self) {
        self.shown = true;
        log::info!("The listening mark is shown");
        #[cfg(windows)]
        if let Some(hwnd) = self.native.hwnd() {
            crate::win::show_on_top(hwnd);
            return;
        }
        if let Some(ui) = &self.ui
            && let Err(error) = ui.show()
        {
            log::warn!("The listening mark could not be shown: {error}");
        }
    }

    fn hide_window(&mut self) {
        if !self.shown {
            return;
        }
        self.shown = false;
        log::info!("The listening mark is hidden");
        #[cfg(windows)]
        if let Some(hwnd) = self.native.hwnd() {
            crate::win::hide(hwnd);
            return;
        }
        if let Some(ui) = &self.ui
            && let Err(error) = ui.hide()
        {
            log::warn!("The listening mark could not be hidden: {error}");
        }
    }
}
