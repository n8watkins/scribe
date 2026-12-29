//! The floating pill's window: [`PillModel`] drawn by `ui/pill.slint`, and
//! the window moved, sized, shown and hidden as `app/src/PillApp.tsx` does
//! it, on the real engine. It follows the engine's events (posted to the UI
//! thread), stops the dictation on a click, copies the transcript, and saves
//! the position the user dragged it to.
//!
//! The pill never takes the focus: Slint activates a window each time it
//! shows it, so after the first show (off screen, while the window is made)
//! it is shown and hidden only with Windows calls (`win`), with a
//! never-activate tool-window style (`spikes/slint-trial/RESULTS.md`,
//! surprises 1 and 2; N8 Tray's D39), and a click or a drag on it never
//! activates it either (`win::style_pill` answers `WM_MOUSEACTIVATE` with
//! `MA_NOACTIVATE`).
//!
//! While a full-screen app is in front the pill takes no mouse input at all,
//! as today's pill (`app/src-tauri/src/pill_window.rs`): it is click-through
//! (`WS_EX_TRANSPARENT | WS_EX_LAYERED`), a click or a drag lands in the app
//! under it, and the hotkey stops the dictation there. A game in exclusive
//! full screen minimized on a click on the pill even though the pill was
//! never activated. In front of any other window the pill keeps its click
//! to stop, its drag and Copy. It is decided as the pill is shown and again
//! at each foreground change while it is shown (`win::show_pill`).
//!
//! It is placed at every show, and again when the monitors, the resolution
//! or the scaling change while it is shown (`Controller::place`), so it is
//! never left off screen and returns to the user's own place with that
//! place's monitor.
//!
//! The window is made the first time the pill has something to show, and
//! kept, hidden, after that.
#![forbid(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use scribe_core::{
    app_state::AppStateSnapshot,
    core::CoreCell,
    dictation_worker::{self, Intent},
    events::CoreEvent,
};
use slint::{ComponentHandle, Model, ModelRc, Timer, TimerMode, VecModel};

use crate::pill::{
    COPIED_RESET, DRAG_THRESHOLD_PX, EffectKey, Layout, MOVE_PERSIST_DEBOUNCE, PillModel,
    PillSettings, PillView, READY_HIDE_DELAY, TEXT_MAX_HEIGHT, Tone, browser_text_height, hex_rgb,
};
use crate::place::{self, Rect};
use crate::state::ShellState;
use crate::ui::{PillLayout, PillTone, PillWindow};
use crate::wave::{BAR_COUNT, Wave};

/// One animation frame of the waveform (`requestAnimationFrame`).
const FRAME: Duration = Duration::from_millis(16);

thread_local! {
    static PILL: RefCell<Option<Controller>> = const { RefCell::new(None) };
    /// Set while the pill's window is being made, for the backend's window
    /// attributes hook (`window::select_backend`).
    static CREATING: Cell<bool> = const { Cell::new(false) };
    /// Off Windows (the headless tests) there is no mouse: the test says
    /// where the pointer is.
    #[cfg(not(windows))]
    static POINTER: Cell<(i32, i32)> = const { Cell::new((0, 0)) };
    /// Off Windows the headless window keeps no position: this is where the
    /// pill was last put.
    #[cfg(not(windows))]
    static PLACED: Cell<(i32, i32)> = const { Cell::new((0, 0)) };
    /// Off Windows the test says which monitors there are, the main one
    /// first (none: unknown).
    #[cfg(not(windows))]
    static MONITORS: RefCell<Vec<Rect>> = const { RefCell::new(Vec::new()) };
}

/// The seam of the headless tests: the monitors there are from now on, the
/// main one first.
#[cfg(not(windows))]
pub fn set_monitors(monitors: Vec<Rect>) {
    MONITORS.with(|m| *m.borrow_mut() = monitors);
}

/// The seam of the headless tests: says where the next press or move the
/// pill handles took place (physical screen pixels).
#[cfg(not(windows))]
pub fn set_pointer(at: (i32, i32)) {
    POINTER.with(|p| p.set(at));
}

/// Whether the window being made now is the pill's.
pub fn creating() -> bool {
    CREATING.with(Cell::get)
}

/// The pill's first window attributes: inactive, frameless, see-through,
/// on top, off every screen and out of the taskbar until it is styled.
pub fn window_attributes(
    attributes: slint::winit_030::winit::window::WindowAttributes,
) -> slint::winit_030::winit::window::WindowAttributes {
    use slint::winit_030::winit::dpi::PhysicalPosition;
    use slint::winit_030::winit::window::WindowLevel;
    let attributes = attributes
        .with_active(false)
        .with_resizable(false)
        .with_decorations(false)
        .with_transparent(true)
        .with_window_level(WindowLevel::AlwaysOnTop)
        .with_position(PhysicalPosition::new(-32000, -32000));
    #[cfg(windows)]
    let attributes = {
        use slint::winit_030::winit::platform::windows::WindowAttributesExtWindows;
        attributes.with_skip_taskbar(true)
    };
    attributes
}

/// Starts the pill on the UI thread, with the stored settings and the
/// dictation state as they are now (until they are known, as in
/// `PillApp`, it stays hidden). Nothing is drawn until it has something to
/// show.
pub fn start(cell: CoreCell, settings: Option<PillSettings>, app_state: Option<AppStateSnapshot>) {
    let mut model = PillModel::new();
    if let Some(settings) = settings {
        model.set_settings(settings);
    }
    if let Some(app_state) = app_state {
        model.set_app_state(app_state);
    }
    let controller = Controller::new(cell, model);
    PILL.with(|pill| *pill.borrow_mut() = Some(controller));
    with(Controller::refresh);
}

/// Starts the pill on the running engine, on the UI thread: it follows the
/// engine's events from now on, starting from the stored settings and the
/// dictation state as they are.
pub fn start_on(core: &scribe_core::core::Core, cell: CoreCell, state: &ShellState) {
    follow(state);
    let settings = match core.backend().db().and_then(|db| db.get_settings()) {
        Ok(settings) => Some(PillSettings::from(&settings)),
        Err(error) => {
            log::warn!(
                "The pill could not read the settings; it stays hidden until they change. {}",
                error.message
            );
            None
        }
    };
    let app_state = match core.backend().app_state() {
        Ok(machine) => Some(machine.snapshot()),
        Err(error) => {
            log::warn!(
                "The pill could not read the dictation state; it waits for the next one. {}",
                error.message
            );
            None
        }
    };
    start(cell, settings, app_state);
}

/// Has every engine event the pill follows posted to the UI thread.
pub fn follow(state: &ShellState) {
    state.on_event(|event| {
        if !matters(event) {
            return;
        }
        let event = event.clone();
        // Fails only once the event loop is gone.
        let _ = slint::invoke_from_event_loop(move || {
            with(|pill| pill.on_event(&event));
        });
    });
}

/// Ends the pill: it is hidden, then its timers stop and its window goes.
/// Hidden first, so a pill shown at quit leaves the screen at once and does
/// not wait for the engine's shutdown.
pub fn stop() {
    let pill = PILL.with(|pill| pill.borrow_mut().take());
    if let Some(mut pill) = pill {
        pill.hide_window();
    }
}

/// The pill's window became click-through, or took clicks again
/// (`win::show_pill`): the screen reader's hint follows, and the whole pill
/// is drawn again, as the window was made layered or not again and lost
/// what was drawn.
pub fn restyled() {
    with(|pill| {
        let view = pill.model.view();
        pill.write(&view);
        pill.repaints = pill.repaints.wrapping_add(1);
        if let Some(ui) = &pill.ui {
            ui.set_repaint(pill.repaints);
        }
    });
}

/// The monitors, their resolution or their scaling changed: a pill on screen
/// is placed again. A hidden one is at its next show, and one in the user's
/// hand goes where it is let go.
pub fn displays_changed() {
    with(|pill| {
        if pill.shown && pill.press.is_none() {
            pill.place();
        }
    });
}

/// Whether the pill is being worked on right now: what Windows tells its
/// window then (a new scale after a move) comes from the pill's own calls.
#[cfg(windows)]
pub fn busy() -> bool {
    PILL.with(|pill| pill.try_borrow_mut().is_err())
}

/// What a screen reader says the pill does: over a full-screen app the
/// clicks go to the app, so it says to stop with the hotkey instead.
fn hint(view: &PillView) -> String {
    #[cfg(windows)]
    if view.recording && crate::win::pill_click_through() {
        return "Stop with your hotkey - clicks go to the full-screen app".to_string();
    }
    view.hint.clone()
}

/// Runs `f` on the pill, if it exists and is not already in use.
pub fn with<R>(f: impl FnOnce(&mut Controller) -> R) -> Option<R> {
    PILL.with(|pill| {
        pill.try_borrow_mut()
            .ok()
            .and_then(|mut pill| pill.as_mut().map(f))
    })
}

/// The events `PillApp` listens to, and how an output ended.
fn matters(event: &CoreEvent) -> bool {
    matches!(
        event,
        CoreEvent::AppState(_)
            | CoreEvent::AudioLevel(_)
            | CoreEvent::RecordingStarted(_)
            | CoreEvent::PartialTranscript(_)
            | CoreEvent::DictationTranscribed(_)
            | CoreEvent::SettingsChanged(_)
            | CoreEvent::OutputStarted(_)
            | CoreEvent::OutputCompleted(_)
            | CoreEvent::OutputFailed(_)
            | CoreEvent::VoiceSend(_)
            | CoreEvent::RecordingNote(_)
            | CoreEvent::LetterKeys(_)
    )
}

/// A press on the pill, which becomes a drag once it moves far enough.
struct Press {
    /// Where the button went down, not where the cursor was when the press
    /// was handled.
    anchor: (i32, i32),
    origin: (i32, i32),
    dragging: bool,
    /// The moves the pill handled during the press (for the log: winit
    /// drops a move whose spot inside the pill is the one it saw last).
    moves: u32,
}

impl Press {
    /// Where the pill goes for the pointer at `pointer`, once the press is
    /// a drag: the press's origin moved as far as the pointer went. Becomes
    /// a drag when the pointer is past the threshold (React compares CSS,
    /// logical, pixels).
    fn follow(&mut self, pointer: (i32, i32), scale: f32) -> Option<(i32, i32)> {
        let (dx, dy) = (pointer.0 - self.anchor.0, pointer.1 - self.anchor.1);
        if !self.dragging {
            let (lx, ly) = (dx as f32 / scale, dy as f32 / scale);
            self.dragging = lx * lx + ly * ly >= DRAG_THRESHOLD_PX * DRAG_THRESHOLD_PX;
        }
        self.dragging
            .then_some((self.origin.0 + dx, self.origin.1 + dy))
    }
}

/// The pill, on the UI thread.
pub struct Controller {
    cell: CoreCell,
    model: PillModel,
    ui: Option<PillWindow>,
    /// The window exists and has its style; until then it is not touched.
    made: bool,
    #[cfg(windows)]
    hwnd: Option<crate::win::Hwnd>,
    wave: Wave,
    bars: Rc<VecModel<f32>>,
    bars_running: bool,
    frames: Timer,
    /// Windows: looks for the native window until Slint has made it.
    #[cfg(windows)]
    made_poll: Timer,
    ready_timer: Timer,
    confirm_timer: Timer,
    copied_timer: Timer,
    persist_timer: Timer,
    last_key: Option<EffectKey>,
    sized: Option<Layout>,
    /// The logical height the window was last sized to.
    height: f32,
    positioned: bool,
    /// The user's own place, from the settings or a drag: the pill's left
    /// and bottom edges (it grows upward). None: bottom center.
    own: Option<(i32, i32)>,
    shown: bool,
    press: Option<Press>,
    /// Bumped to have the whole pill drawn again (`restyled`).
    repaints: i32,
}

impl Controller {
    fn new(cell: CoreCell, model: PillModel) -> Self {
        Self {
            cell,
            model,
            ui: None,
            made: false,
            #[cfg(windows)]
            hwnd: None,
            wave: Wave::default(),
            bars: Rc::new(VecModel::from(vec![0.0f32; BAR_COUNT])),
            bars_running: false,
            frames: Timer::default(),
            #[cfg(windows)]
            made_poll: Timer::default(),
            ready_timer: Timer::default(),
            confirm_timer: Timer::default(),
            copied_timer: Timer::default(),
            persist_timer: Timer::default(),
            last_key: None,
            sized: None,
            height: Layout::Bar.size().1,
            positioned: false,
            own: None,
            shown: false,
            press: None,
            repaints: 0,
        }
    }

    /// The pill's window, once made (for tests).
    pub fn window(&self) -> Option<&PillWindow> {
        self.ui.as_ref()
    }

    /// What the pill shows now (for tests).
    pub fn view(&mut self) -> PillView {
        self.model.view()
    }

    /// Where the pill's top left corner is, in physical screen pixels.
    pub fn position(&self) -> (i32, i32) {
        let bounds = self.bounds();
        (bounds.x, bounds.y)
    }

    /// Whether the window is on screen.
    pub fn shown(&self) -> bool {
        self.shown
    }

    /// Takes in one engine event.
    pub fn on_event(&mut self, event: &CoreEvent) {
        if let CoreEvent::AudioLevel(level) = event {
            if self.bars_running {
                self.wave.push_rms(level.rms);
            }
            return;
        }
        let follow = self.model.event(event);
        if follow.reset_bars {
            self.wave.reset();
        }
        if follow.confirm_timer {
            self.confirm_timer
                .start(TimerMode::SingleShot, self.model.confirm_delay(), || {
                    with(|pill| {
                        pill.model.confirmation_expired();
                        pill.refresh();
                    });
                });
        }
        self.refresh();
    }

    /// Brings the window in line with the state (`PillApp`'s effects).
    pub fn refresh(&mut self) {
        let key = self.model.effect_key();
        let effect_ran = self.last_key.as_ref() != Some(&key);
        if effect_ran {
            self.model.effect_changed();
            self.last_key = Some(key);
        }
        let view = self.model.view();
        if self.ui.is_none() {
            if !view.visible {
                return;
            }
            if let Err(error) = self.make_window() {
                log::error!("The pill's window could not be made: {error}");
                return;
            }
        }
        if !self.made {
            // The window is still being made; it calls back when it is.
            return;
        }
        self.write(&view);
        self.run_bars(view.bars);

        if !view.visible {
            self.ready_timer.stop();
            self.hide_window();
            return;
        }
        if self.sized != Some(view.layout) {
            // Keep the bottom edge where it was, so a taller pill grows
            // upward instead of off the screen.
            let previous = self.height;
            self.sized = Some(view.layout);
            let (width, height) = view.layout.size();
            self.height = height;
            let bounds = self.bounds();
            let scale = self.scale();
            let y = if self.positioned {
                place::anchored_y(bounds.y, phys(previous, scale), phys(height, scale))
            } else {
                bounds.y
            };
            self.set_bounds(Rect {
                x: bounds.x,
                y,
                w: phys(width, scale),
                h: phys(height, scale),
            });
        }
        if !self.positioned {
            self.positioned = true;
            let saved = self.model.settings().and_then(|settings| settings.saved);
            self.own = saved.map(|(x, y)| (x, y + phys(self.height, self.scale_at((x, y)))));
        }
        if !self.shown {
            // A press the last hide cut short is over.
            self.press = None;
            self.place();
            self.show_window();
            // Windows may tell a hidden window of a new scale only now.
            self.place();
        }

        if effect_ran || !view.ready_timer {
            self.ready_timer.stop();
        }
        if effect_ran && view.ready_timer {
            self.ready_timer
                .start(TimerMode::SingleShot, READY_HIDE_DELAY, || {
                    with(|pill| {
                        pill.model.ready_expired();
                        pill.refresh();
                    });
                });
        }
        if view.layout == Layout::Text {
            // After this frame's layout, as React waits for a frame.
            Timer::single_shot(Duration::ZERO, || {
                with(Controller::grow);
            });
        }
    }

    /// Puts the pill in the user's own place when it can be seen there, else
    /// centered near the bottom of the primary monitor, at its size for the
    /// scale there. The own place is kept, so the pill goes back to it once
    /// its monitor is back. A pill already where it belongs is not touched.
    fn place(&self) {
        let monitors = self.monitors();
        let fallback = self.primary().unwrap_or(Rect {
            x: 0,
            y: 0,
            w: 1920,
            h: 1080,
        });
        let width = self.sized.unwrap_or(Layout::Bar).size().0;
        // Twice at most: a move to a monitor with another scale changes the
        // pill's size.
        for _ in 0..2 {
            let scale = self.scale();
            let size = (phys(width, scale), phys(self.height, scale));
            let own = self.own.map(|(x, bottom)| (x, bottom - size.1));
            let (x, y) = place::position(&monitors, own, fallback, size);
            let next = Rect {
                x,
                y,
                w: size.0,
                h: size.1,
            };
            if next != self.bounds() {
                log::info!(
                    "The pill is placed at {x},{y} ({}; {} monitor(s))",
                    if own == Some((x, y)) {
                        "its saved position"
                    } else {
                        "where it can be seen"
                    },
                    monitors.len()
                );
                self.set_bounds(next);
            }
            if self.scale() == scale {
                break;
            }
        }
    }

    /// The text layout grows (or shrinks) between 80 and 150 logical
    /// pixels with its text, the bottom edge anchored.
    fn grow(&mut self) {
        let Some(ui) = &self.ui else { return };
        let view = self.model.view();
        // Only a layout with a text box grows (React returns when its text
        // box is not there, as in the pending states).
        let has_text = view.confirming || view.recording;
        if self.sized != Some(Layout::Text) || !self.shown || !has_text {
            return;
        }
        // The window's height minus the text box, plus the text's natural
        // height: margins 8, border 2, padding 20, then the head and gap.
        let chrome = if view.confirming {
            8.0 + 2.0 + 20.0 + (11.0 * 1.3 + 8.0) + 6.0
        } else {
            8.0 + 2.0 + 20.0 + 28.0 + 6.0
        };
        let slint_height = if view.confirming {
            ui.get_confirm_natural()
        } else {
            ui.get_live_natural()
        };
        let natural = browser_text_height(slint_height);
        let desired = (chrome + natural).clamp(Layout::Text.size().1, TEXT_MAX_HEIGHT);
        if (desired - self.height).abs() < 2.0 {
            return;
        }
        log::debug!(
            "The pill's text layout goes from {} to {desired} px ({slint_height} px of text, the window {} px wide)",
            self.height,
            ui.get_width_seen()
        );
        let scale = self.scale();
        let bounds = self.bounds();
        let y = place::anchored_y(bounds.y, phys(self.height, scale), phys(desired, scale));
        self.height = desired;
        self.set_bounds(Rect {
            x: bounds.x,
            y,
            w: phys(Layout::Text.size().0, scale),
            h: phys(desired, scale),
        });
    }

    /// Writes the view into the window.
    fn write(&self, view: &PillView) {
        let Some(ui) = &self.ui else { return };
        ui.set_layout(match view.layout {
            Layout::Dot => PillLayout::Dot,
            Layout::Bar | Layout::Wide => PillLayout::Bar,
            Layout::Text => PillLayout::Text,
        });
        ui.set_tone(match view.tone {
            Tone::Idle => PillTone::Idle,
            Tone::Recording => PillTone::Recording,
            Tone::Pending => PillTone::Pending,
            Tone::Ready => PillTone::Ready,
            Tone::Error => PillTone::Error,
        });
        ui.set_confirming(view.confirming);
        ui.set_copied(view.copied);
        ui.set_recording(view.recording);
        ui.set_dot_mode(view.dot_mode);
        ui.set_with_text(view.with_text);
        ui.set_note_tone(view.note_tone);
        ui.set_voice_tone(view.voice_tone);
        ui.set_label(view.label.as_str().into());
        ui.set_live_text(view.live_text.as_str().into());
        ui.set_confirm_text(view.confirm_text.as_str().into());
        ui.set_confirm_label(view.confirm_label.as_str().into());
        ui.set_undelivered(view.undelivered);
        ui.set_hint(hint(view).into());
        ui.set_bar_color(color(&view.color_normal, (0xfb, 0xbf, 0x24)));
        ui.set_bar_note_color(color(&view.color_note, (0x38, 0xbd, 0xf8)));
        ui.set_bg(color(&view.color_background, (0x0f, 0x1e, 0x38)));
        ui.set_animate(view.visible);
    }

    /// The waveform runs while it is mounted: a fresh history each time.
    fn run_bars(&mut self, on: bool) {
        if on == self.bars_running {
            return;
        }
        self.bars_running = on;
        if !on {
            self.frames.stop();
            return;
        }
        self.wave.reset();
        self.frames.start(TimerMode::Repeated, FRAME, || {
            with(|pill| {
                let scales = pill.wave.tick();
                for (i, scale) in scales.iter().enumerate() {
                    if pill
                        .bars
                        .row_data(i)
                        .is_none_or(|old| (old - scale).abs() > 0.0005)
                    {
                        pill.bars.set_row_data(i, *scale);
                    }
                }
            });
        });
    }

    // ----- the user's hand on the pill -----

    fn on_press(&mut self) {
        let origin = self.bounds();
        self.press = Some(Press {
            anchor: self.pointer(),
            origin: (origin.x, origin.y),
            dragging: false,
            moves: 0,
        });
    }

    fn on_move(&mut self) {
        let pointer = self.pointer();
        let scale = self.scale();
        let Some(press) = self.press.as_mut() else {
            return;
        };
        press.moves += 1;
        if let Some((x, y)) = press.follow(pointer, scale) {
            self.move_to(x, y);
        }
    }

    /// The pill ends where the button went up, not where the last move it
    /// handled left it: winit drops a move whose spot inside the pill is the
    /// one it saw last, which a pill that follows the pointer makes common,
    /// and a lost last move would leave the pill short of the pointer.
    fn on_release(&mut self) {
        let Some(mut press) = self.press.take() else {
            return;
        };
        let released = self.pointer();
        if let Some((x, y)) = press.follow(released, self.scale()) {
            self.move_to(x, y);
            let bounds = self.bounds();
            self.own = Some((bounds.x, bounds.y + bounds.h));
            log::info!(
                "The pill was dragged to {},{} ({} moves seen; released at {},{})",
                bounds.x,
                bounds.y,
                press.moves,
                released.0,
                released.1
            );
            self.persist_timer
                .start(TimerMode::SingleShot, MOVE_PERSIST_DEBOUNCE, move || {
                    with(|pill| pill.save_position(bounds));
                });
        } else {
            self.on_click();
        }
    }

    /// A click (or a screen reader's default action): stops a dictation
    /// that is recording, on the dictation worker like every other stop.
    fn on_click(&mut self) {
        if !self.model.view().recording {
            return;
        }
        match self.cell.get() {
            Some(core) => {
                log::info!("The pill was clicked: stopping the dictation");
                dictation_worker::submit(&core, Intent::Stop);
            }
            None => log::warn!("Scribe is still starting; ignored a click on the pill"),
        }
    }

    /// Saves where a pill dragged to `at` is shown from now on, unless it is
    /// off every monitor (Windows parks hidden windows at -32000) or that is
    /// stored already. Only the position is written, off the UI thread, as
    /// `updateSettings` does.
    fn save_position(&mut self, at: Rect) {
        let Some((x, y)) = place::own_place(&self.monitors(), (at.x, at.y), (at.w, at.h)) else {
            return;
        };
        let Some(settings) = self.model.settings() else {
            return;
        };
        if settings.saved == Some((x, y)) {
            return;
        }
        let mut next = settings.clone();
        next.saved = Some((x, y));
        self.model.set_settings(next);
        let Some(core) = self.cell.get() else { return };
        let spawned = std::thread::Builder::new()
            .name("pill-position".into())
            .spawn(move || {
                let mut patch = serde_json::Map::new();
                patch.insert("pillX".into(), x.into());
                patch.insert("pillY".into(), y.into());
                match scribe_core::settings_store::patch_settings_now(&core, &patch) {
                    Ok(_) => log::info!("Saved the pill's position {x},{y}"),
                    // Best-effort, as in the Tauri pill.
                    Err(error) => {
                        log::warn!("Could not save the pill's position. {}", error.message);
                    }
                }
            });
        if let Err(error) = spawned {
            log::warn!("Could not save the pill's position. {error}");
        }
    }

    /// Copy: the transcript goes on the clipboard through the engine (off
    /// the UI thread), then the button says "Copied" for a moment.
    fn on_copy(&mut self) {
        let Some(confirmation) = self.model.confirmation().cloned() else {
            return;
        };
        let Some(core) = self.cell.get() else { return };
        let spawned = std::thread::Builder::new()
            .name("pill-copy".into())
            .spawn(
                move || match scribe_core::output::copy_transcript(&core, &confirmation.id) {
                    Ok(_) => {
                        log::info!("The pill copied the transcript");
                        let _ = slint::invoke_from_event_loop(|| {
                            with(Controller::copied);
                        });
                    }
                    Err(error) => log::warn!("The pill could not copy. {}", error.message),
                },
            );
        if let Err(error) = spawned {
            log::warn!("The pill could not copy. {error}");
        }
    }

    /// The transcript is on the clipboard: "Copied" for a moment.
    pub fn copied(&mut self) {
        self.model.copied();
        self.copied_timer
            .start(TimerMode::SingleShot, COPIED_RESET, || {
                with(|pill| {
                    pill.model.copied_expired();
                    pill.refresh();
                });
            });
        self.refresh();
    }

    // ----- the native window -----

    /// Makes the window. On Windows it is shown once by Slint (inactive and
    /// off screen), then hidden and given the pill's style as soon as it
    /// exists; [`Controller::refresh`] runs again then.
    fn make_window(&mut self) -> Result<(), slint::PlatformError> {
        log::debug!("Making the pill's window");
        let ui = PillWindow::new()?;
        ui.set_bars(ModelRc::from(self.bars.clone()));
        ui.on_press(|| {
            with(Controller::on_press);
        });
        ui.on_drag_moved(|| {
            with(Controller::on_move);
        });
        ui.on_release(|| {
            with(Controller::on_release);
        });
        ui.on_copy(|| {
            with(Controller::on_copy);
        });
        ui.on_activate(|| {
            with(Controller::on_click);
        });
        // Out of the property change, on the next turn of the event loop.
        ui.on_text_resized(|| {
            Timer::single_shot(Duration::ZERO, || {
                with(Controller::grow);
            });
        });
        // A native window on Windows; Slint's own calls anywhere else, and
        // on Slint's headless platform (the tests) on Windows too.
        #[cfg(windows)]
        if crate::window::on_winit() {
            // Slint may make the native window after `show` returns: the
            // hook keeps giving the pill's attributes until it exists.
            CREATING.with(|creating| creating.set(true));
            if let Err(error) = ui.show() {
                CREATING.with(|creating| creating.set(false));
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
        log::info!("The pill's window was made");
        Ok(())
    }

    /// Windows: once the window exists, hides and styles it, then shows
    /// what there is to show.
    #[cfg(windows)]
    fn when_made(&mut self) {
        let Some(hwnd) = self
            .ui
            .as_ref()
            .and_then(|ui| crate::win::hwnd_of(ui.window()))
        else {
            return;
        };
        self.made_poll.stop();
        CREATING.with(|creating| creating.set(false));
        log::debug!("The pill's window exists; hiding and styling it");
        crate::win::hide(hwnd);
        crate::win::style_pill(hwnd);
        self.hwnd = Some(hwnd);
        self.made = true;
        log::info!(
            "The pill's window {:#x} was made (extended style {:#x})",
            hwnd.0,
            crate::win::ex_style(hwnd)
        );
        self.refresh();
    }

    fn scale(&self) -> f32 {
        #[cfg(windows)]
        if let Some(hwnd) = self.hwnd {
            return crate::win::scale(hwnd);
        }
        self.ui
            .as_ref()
            .map_or(1.0, |ui| ui.window().scale_factor())
    }

    /// The scale of the monitor a point is on (the nearest one's when it is
    /// on none).
    fn scale_at(&self, point: (i32, i32)) -> f32 {
        #[cfg(windows)]
        if self.hwnd.is_some() {
            return crate::win::scale_at(point);
        }
        let _ = point;
        self.scale()
    }

    fn bounds(&self) -> Rect {
        #[cfg(windows)]
        if let Some(hwnd) = self.hwnd {
            return crate::win::bounds(hwnd);
        }
        let Some(ui) = &self.ui else {
            return Rect {
                x: 0,
                y: 0,
                w: 0,
                h: 0,
            };
        };
        #[cfg(windows)]
        let position = ui.window().position();
        #[cfg(not(windows))]
        let position = {
            let (x, y) = PLACED.with(Cell::get);
            slint::PhysicalPosition::new(x, y)
        };
        let size = ui.window().size();
        Rect {
            x: position.x,
            y: position.y,
            w: size.width as i32,
            h: size.height as i32,
        }
    }

    fn set_bounds(&self, r: Rect) {
        #[cfg(windows)]
        if let Some(hwnd) = self.hwnd {
            crate::win::set_bounds(hwnd, r);
            return;
        }
        #[cfg(not(windows))]
        PLACED.with(|placed| placed.set((r.x, r.y)));
        if let Some(ui) = &self.ui {
            let window = ui.window();
            window.set_size(slint::PhysicalSize::new(
                r.w.max(1) as u32,
                r.h.max(1) as u32,
            ));
            window.set_position(slint::PhysicalPosition::new(r.x, r.y));
        }
    }

    fn move_to(&self, x: i32, y: i32) {
        #[cfg(windows)]
        if let Some(hwnd) = self.hwnd {
            crate::win::move_to(hwnd, x, y);
            return;
        }
        #[cfg(not(windows))]
        PLACED.with(|placed| placed.set((x, y)));
        if let Some(ui) = &self.ui {
            ui.window().set_position(slint::PhysicalPosition::new(x, y));
        }
    }

    /// Where the press, move or release being handled took place.
    fn pointer(&self) -> (i32, i32) {
        #[cfg(windows)]
        {
            crate::win::message_pos()
        }
        #[cfg(not(windows))]
        {
            POINTER.with(Cell::get)
        }
    }

    fn monitors(&self) -> Vec<Rect> {
        #[cfg(windows)]
        {
            crate::win::monitors()
        }
        #[cfg(not(windows))]
        {
            MONITORS.with(|m| m.borrow().clone())
        }
    }

    fn primary(&self) -> Option<Rect> {
        #[cfg(windows)]
        {
            crate::win::primary_monitor()
        }
        #[cfg(not(windows))]
        {
            self.monitors().first().copied()
        }
    }

    fn show_window(&mut self) {
        if self.shown {
            return;
        }
        self.shown = true;
        log::info!("The pill is shown");
        #[cfg(windows)]
        if let Some(hwnd) = self.hwnd {
            // The style again before every show, in case anything changed
            // it while the pill was hidden, click-through over a full-screen
            // app or not, decided now and at each foreground change while it
            // is shown (`win::show_pill`).
            let before = crate::win::ex_style(hwnd);
            crate::win::show_pill(hwnd);
            log::debug!(
                "The pill's window {:#x} is shown (extended style {before:#x} before, {:#x} after)",
                hwnd.0,
                crate::win::ex_style(hwnd)
            );
            return;
        }
        if let Some(ui) = &self.ui
            && let Err(error) = ui.show()
        {
            log::warn!("The pill could not be shown: {error}");
        }
    }

    fn hide_window(&mut self) {
        if !self.shown {
            return;
        }
        self.shown = false;
        log::info!("The pill is hidden");
        #[cfg(windows)]
        if let Some(hwnd) = self.hwnd {
            crate::win::hide(hwnd);
            return;
        }
        if let Some(ui) = &self.ui
            && let Err(error) = ui.hide()
        {
            log::warn!("The pill could not be hidden: {error}");
        }
    }
}

fn phys(logical: f32, scale: f32) -> i32 {
    (logical * scale).round() as i32
}

/// A stored `#rrggbb` color, or the pill's default when it is not one.
fn color(hex: &str, default: (u8, u8, u8)) -> slint::Color {
    let (r, g, b) = hex_rgb(hex).unwrap_or(default);
    slint::Color::from_rgb_u8(r, g, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn physical_pixels_round_as_the_react_pill_does() {
        assert_eq!(phys(56.0, 1.0), 56);
        assert_eq!(phys(56.0, 1.25), 70);
        assert_eq!(phys(158.0, 1.5), 237);
    }

    #[test]
    fn a_color_that_is_not_hex_falls_back_to_the_default() {
        assert_eq!(
            color("#112233", (0, 0, 0)),
            slint::Color::from_rgb_u8(0x11, 0x22, 0x33)
        );
        assert_eq!(
            color("navy", (0x0f, 0x1e, 0x38)),
            slint::Color::from_rgb_u8(0x0f, 0x1e, 0x38)
        );
    }
}
