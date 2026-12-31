//! What all-day listening asks, on the screen (`ui/listening-question.slint`):
//! a small card over other apps with the question and its two answers, for
//! when Scribe's window is closed. The words, the answers and which question
//! it is come from scribe-core (`ambient::shown`), like the Timeline's and the
//! mark's.
//!
//! It is the mark's kind of window (`mark_window`, `floating`, `win`): made
//! once, off screen, then only shown, hidden and moved with Windows calls,
//! never activated, not by a click either, and gone while a full-screen app is
//! in front. It stands beside the mark, or where that would be while it is
//! switched off in the settings, and clear of the pill. And:
//!
//! - It goes as soon as the engine asks nothing any more, whoever answered,
//!   and comes up again for the next question. Nothing in it moves meanwhile.
//!   One exception: "Are you still here?" is answered by any key or the mouse,
//!   so also by the hand that is on its way to "Pause now". Ended like that
//!   (`Shown::just_over`), its card stays a moment more ([`STAYS_FOR`]), and
//!   as long as the pointer is on it, with both buttons working.
//! - A click names the question it answers, so a late one answers nothing
//!   (`Listening::answer_asking`). One that comes right after the card did
//!   was meant for what was there before, and does nothing.
#![forbid(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use scribe_core::{
    ambient::shown::Asking, core::Core, core::CoreCell, events::CoreEvent, settings::AppSettings,
};
use slint::platform::WindowEvent;
use slint::{ComponentHandle, Timer, TimerMode};

use crate::floating::{self, Floating, phys};
use crate::place::{self, Rect};
use crate::state::ShellState;
use crate::ui::{QuestionWindow, Theme};
use crate::window::{Look, custom_colors, text_stroke, theme_name};
use crate::{mark_window, pill_window};

/// Between the card and the mark, the pill and the edge of the screen, in
/// logical pixels.
const GAP: f32 = 8.0;
/// For so long after a question came up a click does nothing: a double click
/// on the one before it, or a hand already on its way to what the card
/// covers. As long as Windows waits for a second click.
pub const SETTLES_IN: Duration = Duration::from_millis(500);
/// A question that still waits this long after a click comes back: the answer
/// could not be saved.
pub const COMES_BACK_AFTER: Duration = Duration::from_secs(5);
/// For so long the card of "Are you still here?" stays after a touch of the
/// PC answered it: enough to reach a button from anywhere on the screen.
pub const STAYS_FOR: Duration = Duration::from_secs(5);
/// If the pointer is on it then, how often to look whether it still is.
pub const LOOKS_AGAIN: Duration = Duration::from_secs(1);

thread_local! {
    static CARD: RefCell<Option<Controller>> = const { RefCell::new(None) };
    /// Set while the card's window is being made, for the backend's window
    /// attributes hook (`window::select_backend`).
    static CREATING: Cell<bool> = const { Cell::new(false) };
}

/// Whether the window being made now is the card's.
pub fn creating() -> bool {
    CREATING.with(Cell::get)
}

/// Starts the card on the UI thread, after the mark. `answer` is told which
/// question was clicked, by its number, and whether the answer is its yes.
pub fn start(settings: &AppSettings, answer: impl Fn(u64, bool) + 'static) {
    let controller = Controller {
        answer: Rc::new(answer),
        look: Look::from_settings(settings),
        asking: None,
        over: None,
        leaves: Timer::default(),
        answered: None,
        comes_back: Timer::default(),
        settling: false,
        settles: Timer::default(),
        ui: None,
        made: false,
        #[cfg(windows)]
        made_poll: Timer::default(),
        native: Floating::default(),
        followed: false,
        full_screen: false,
        shown: None,
    };
    CARD.with(|card| *card.borrow_mut() = Some(controller));
}

/// Starts the card on the running engine, on the UI thread: it follows the
/// engine's events from now on, each one after the mark did.
pub fn start_on(core: &Core, cell: CoreCell, state: &ShellState) {
    state.on_event(|event| {
        if !matches!(
            event,
            CoreEvent::Listening(_) | CoreEvent::SettingsChanged(_)
        ) {
            return;
        }
        let event = event.clone();
        // Fails only once the event loop is gone.
        let _ = slint::invoke_from_event_loop(move || {
            with(|card| card.on_event(&event));
        });
    });
    let settings = core.backend().db().and_then(|db| db.get_settings());
    let settings = settings.unwrap_or_else(|error| {
        log::warn!(
            "The card for listening's questions could not read the settings; it starts with the usual ones. {}",
            error.message
        );
        AppSettings::default()
    });
    start(&settings, move |number, yes| {
        if let Some(core) = cell.get() {
            core.listening().answer_asking(number, yes);
        }
    });
    // It may have been told before the card followed.
    let listening = state.view().listening;
    with(|card| card.on_event(&CoreEvent::Listening(listening)));
}

/// Ends the card: it leaves the screen at once, then its window goes.
pub fn stop() {
    let card = CARD.with(|card| card.borrow_mut().take());
    if let Some(mut card) = card {
        card.follow_app_in_front(false);
        card.hide_window();
    }
}

/// Runs `f` on the card, if it exists and is not already in use.
pub fn with<R>(f: impl FnOnce(&mut Controller) -> R) -> Option<R> {
    CARD.with(|card| {
        card.try_borrow_mut()
            .ok()
            .and_then(|mut card| card.as_mut().map(f))
    })
}

/// The mark or the pill is somewhere else now, or the pill came or went: a
/// card on the screen is placed again. On the next turn of the event loop:
/// whoever says so is still at work, and the card asks both where they are.
pub fn follow() {
    if with(|card| card.shown.is_some()) == Some(true) {
        Timer::single_shot(Duration::ZERO, place_again);
    }
}

/// The monitors, their resolution or their scaling changed.
pub fn displays_changed() {
    place_again();
}

fn place_again() {
    with(|card| {
        if card.shown.is_some() {
            card.place();
        }
    });
}

/// Another app came to the front, or may have changed its size since
/// (`only_on`), as for the mark (`mark_window::app_in_front`). A question that
/// still waits comes up once the full-screen app is gone.
pub fn app_in_front(full_screen: bool, only_on: bool) {
    with(|card| {
        let next = floating::next_out_of_the_way(card.full_screen, full_screen, only_on);
        if next != card.full_screen {
            card.full_screen = next;
            card.refresh();
        }
    });
}

/// Whether the card is being worked on right now (`pill_window::busy`).
#[cfg(windows)]
pub fn busy() -> bool {
    CARD.with(|card| card.try_borrow_mut().is_err())
}

/// The card, on the UI thread.
pub struct Controller {
    answer: Rc<dyn Fn(u64, bool)>,
    look: Look,
    /// What the engine asks now.
    asking: Option<Asking>,
    /// The question whose card stays though a touch answered it.
    over: Option<Asking>,
    leaves: Timer,
    /// The question that was clicked: its card is gone before the engine has
    /// taken the answer.
    answered: Option<u64>,
    comes_back: Timer,
    /// The question came up a moment ago.
    settling: bool,
    settles: Timer,
    ui: Option<QuestionWindow>,
    /// The window exists and has its style; until then it is not touched.
    made: bool,
    /// Windows: looks for the native window until Slint has made it.
    #[cfg(windows)]
    made_poll: Timer,
    native: Floating,
    /// The app in front is followed: there is something to show.
    followed: bool,
    full_screen: bool,
    /// The question whose card is on the screen, by its number.
    shown: Option<u64>,
}

impl Controller {
    /// The card's window, once made (for tests).
    pub fn window(&self) -> Option<&QuestionWindow> {
        self.ui.as_ref()
    }

    /// Whether the window is on screen.
    pub fn shown(&self) -> bool {
        self.shown.is_some()
    }

    /// Where the window is, in physical screen pixels.
    pub fn bounds(&self) -> Rect {
        self.native.bounds(self.slint_window())
    }

    /// Takes in one engine event.
    pub fn on_event(&mut self, event: &CoreEvent) {
        match event {
            CoreEvent::SettingsChanged(settings) => {
                // The mark may be in another place too.
                self.look = Look::from_settings(settings);
            }
            CoreEvent::Listening(state) => {
                let asking = state.as_ref().and_then(|state| state.question.as_ref());
                let over = state.as_ref().and_then(|state| state.just_over);
                let ends = self.over.as_ref().is_some_and(|o| Some(o.number) != over);
                if asking == self.asking.as_ref() && !ends {
                    return;
                }
                if ends {
                    self.over = None;
                }
                let last = std::mem::replace(&mut self.asking, asking.cloned());
                let stays = |last: &Asking| {
                    // Not when it was answered on the card, or is not there.
                    Some(last.number) == over && Some(last.number) == self.shown
                };
                if let Some(last) = last.filter(stays) {
                    self.over = Some(last);
                    self.leaves_after(STAYS_FOR);
                }
            }
            _ => return,
        }
        self.refresh();
    }

    /// The question to show, unless it was just answered here.
    fn waits(&self) -> Option<&Asking> {
        let asking = self.asking.as_ref().or(self.over.as_ref())?;
        (self.answered != Some(asking.number)).then_some(asking)
    }

    /// Takes the card of a question that is over away after `time`, or once
    /// the pointer has left it.
    fn leaves_after(&self, time: Duration) {
        self.leaves.start(TimerMode::SingleShot, time, || {
            with(|card| {
                if card.over.is_none() {
                    return;
                }
                let (x, y) = floating::cursor();
                if card.shown() && place::on_screen(&[card.bounds()], x, y) {
                    card.leaves_after(LOOKS_AGAIN);
                } else {
                    card.over = None;
                    card.refresh();
                }
            });
        });
    }

    /// Brings the window in line with the state.
    fn refresh(&mut self) {
        if self.full_screen {
            // Nothing waits any more that could come up after the game.
            self.over = None;
        }
        let waits = self.waits().map(|asking| asking.number);
        if waits.is_some() != self.followed {
            self.follow_app_in_front(waits.is_some());
        }
        let wanted = waits.filter(|_| !self.full_screen);
        if self.ui.is_none() {
            if wanted.is_none() {
                return;
            }
            if let Err(error) = self.make_window() {
                log::error!("The card for listening's questions could not be made: {error}");
                return;
            }
        }
        if !self.made {
            // The window is still being made; it calls back when it is.
            return;
        }
        let Some(number) = wanted else {
            self.hide_window();
            return;
        };
        if self.shown.is_none()
            && let Some(window) = self.slint_window()
        {
            // A hidden window is not drawn, so Slint still has the last
            // question's buttons. This ends them: the new ones fade from no
            // old theme and remember no mouse.
            window.dispatch_event(WindowEvent::PointerExited);
        }
        self.write();
        self.place();
        if self.shown != Some(number) {
            self.settle();
            let up = self.shown.replace(number).is_some();
            log::info!("The card for question {number} is shown");
            if !up {
                self.show_window();
                // Windows may tell a hidden window of a new scale only now.
                self.place();
            }
        }
    }

    /// Follows the app in front only while a question waits.
    fn follow_app_in_front(&mut self, on: bool) {
        self.followed = on;
        #[cfg(windows)]
        if crate::window::on_winit() {
            self.full_screen = crate::win::watch_for_question(on);
        }
    }

    fn settle(&mut self) {
        self.settling = true;
        self.settles.start(TimerMode::SingleShot, SETTLES_IN, || {
            with(|card| card.settling = false);
        });
    }

    /// Writes the question and the user's theme into the window.
    fn write(&self) {
        let (Some(ui), Some(asking)) = (&self.ui, self.waits()) else {
            return;
        };
        let theme = ui.global::<Theme>();
        theme.set_name(theme_name(&self.look.theme));
        theme.set_custom(custom_colors(&self.look.custom));
        let question = &asking.question;
        ui.set_question(question.title.as_str().into());
        ui.set_words(question.words.as_str().into());
        ui.set_no(question.no.into());
        ui.set_yes(question.yes.into());
        ui.set_asks(true);
    }

    /// Gives the window its size and its place beside the mark.
    fn place(&self) {
        let Some(ui) = &self.ui else { return };
        let window = self.slint_window();
        let spot = mark_window::with(|mark| mark.spot(|at| self.native.scale_at(window, at)));
        let Some(mark) = spot else {
            log::warn!("There is no mark for the card of listening's question to stand by");
            return;
        };
        let pill = pill_window::with(|pill| pill.on_screen()).flatten();
        let monitors = floating::monitors();
        // Twice at most: a move to a monitor with another scale changes the
        // size.
        for _ in 0..2 {
            let scale = self.native.scale(window);
            let theme = ui.global::<Theme>();
            theme.set_device_scale(scale);
            if cfg!(windows) && crate::window::on_winit() {
                theme.set_text_stroke(text_stroke(scale));
            }
            let size = (
                phys(ui.get_wide(), scale),
                (ui.get_tall() * scale).ceil() as i32,
            );
            let next = place::over_mark(&monitors, mark, pill, phys(GAP, scale), size);
            if next != self.bounds() {
                log::debug!(
                    "The question's card is placed at {},{}, {}x{} ({} monitor(s))",
                    next.x,
                    next.y,
                    next.w,
                    next.h,
                    monitors.len()
                );
                self.native.set_bounds(window, next);
            }
            if self.native.scale(window) == scale {
                break;
            }
            // Its words are measured anew once Slint knows the scale too.
            Timer::single_shot(Duration::ZERO, place_again);
        }
    }

    /// A click on one of the two answers, or a screen reader's. The card goes
    /// at once.
    fn on_answer(&mut self, yes: bool) {
        let Some(asking) = self.waits() else { return };
        if self.settling {
            log::info!("A click on the question's card came too soon and does nothing");
            return;
        }
        let number = asking.number;
        let question = &asking.question;
        log::info!(
            "Question {number} was answered on its card: {}",
            if yes { question.yes } else { question.no }
        );
        if self.over.take().is_some() && yes {
            // The touch said so already.
            self.refresh();
            return;
        }
        self.answered = Some(number);
        self.comes_back
            .start(TimerMode::SingleShot, COMES_BACK_AFTER, || {
                with(|card| {
                    card.answered = None;
                    card.refresh();
                });
            });
        // On the next turn of the event loop, out of the card.
        let answer = self.answer.clone();
        Timer::single_shot(Duration::ZERO, move || answer(number, yes));
        self.refresh();
    }

    // ----- the native window -----

    /// Makes the window, as the pill's is made (`pill_window`).
    fn make_window(&mut self) -> Result<(), slint::PlatformError> {
        // As the mark's: until the native window exists, the hook gives the
        // card's attributes.
        CREATING.set(crate::window::on_winit());
        let ui = QuestionWindow::new().inspect_err(|_| CREATING.set(false))?;
        ui.on_answer(|yes| {
            with(|card| card.on_answer(yes));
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
        crate::win::style_small(hwnd, crate::win::Small::Question);
        self.native.adopt(hwnd);
        self.made = true;
        let first = self.native.bounds(self.slint_window());
        log::info!(
            "The question card's window {:#x} was made at {},{} (extended style {:#x})",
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

    fn show_window(&self) {
        #[cfg(windows)]
        if let Some(hwnd) = self.native.hwnd() {
            crate::win::show_on_top(hwnd);
            return;
        }
        if let Some(ui) = &self.ui
            && let Err(error) = ui.show()
        {
            log::warn!("The question's card could not be shown: {error}");
        }
    }

    fn hide_window(&mut self) {
        let Some(number) = self.shown.take() else {
            return;
        };
        log::info!("The card for question {number} is hidden");
        if let Some(ui) = &self.ui {
            ui.set_asks(false);
        }
        #[cfg(windows)]
        if let Some(hwnd) = self.native.hwnd() {
            crate::win::hide(hwnd);
            return;
        }
        if let Some(ui) = &self.ui
            && let Err(error) = ui.hide()
        {
            log::warn!("The question's card could not be hidden: {error}");
        }
    }
}
