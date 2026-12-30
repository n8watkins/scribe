//! The main window's notices (today's toasts, `app/src/App.tsx`): fed from
//! the engine's events, kept while the window is closed, and shown in the
//! window's `ToastStack` (`ui/frame/toasts.slint`) whenever it is open.
//!
//! What each event says, and when, is decided in [`model`] with no toolkit
//! in it. This side lives on the interface thread: it takes the events in
//! (an engine thread hands them over through the event loop), gives each
//! notice its own timer (5 seconds, an error 9, an "Undo" 10; "Transcribe
//! anyway" stays), keeps the quiet spell after a lost microphone, and runs
//! "Transcribe anyway" on a thread of its own. A page says what it did
//! itself with [`Toasts::say`] and [`Toasts::offer_undo`].
#![forbid(unsafe_code)]

pub mod engine;
/// Engine events for the tests and pictures; not in the shell anybody runs.
#[cfg(any(test, feature = "toast-fixtures"))]
pub mod fixtures;
pub mod model;
#[cfg(test)]
mod tests;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::thread::JoinHandle;

use scribe_core::{error::CommandError, settings::AppSettings};
use slint::{ComponentHandle, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};

use crate::state::ShellState;
use crate::ui::{ScribeWindow, ToastItem, ToastTone, Toasts as ToastSlots};
use engine::ToastEngine;
use model::{Action, Gates, Heard, Notice, QUIET_SPELL, Stack, Toast, Tone, Transcribed};

thread_local! {
    /// The notices of the interface thread, for what arrives through the
    /// event loop from other threads.
    static CENTER: RefCell<Weak<Center>> = const { RefCell::new(Weak::new()) };
}

fn with_center(run: impl FnOnce(&Rc<Center>)) {
    let center = CENTER.with(|center| center.borrow().upgrade());
    if let Some(center) = center {
        run(&center);
    }
}

/// What an "Undo" does.
type Undo = Box<dyn FnOnce()>;

struct Center {
    stack: RefCell<Stack>,
    /// What each "Undo" on screen does, by its notice's number.
    undos: RefCell<HashMap<u64, Undo>>,
    gates: RefCell<Gates>,
    /// What the window shows, changed in place: a notice that stays keeps
    /// its row (and a screen reader does not hear it again).
    items: Rc<VecModel<ToastItem>>,
    timers: RefCell<HashMap<u64, Timer>>,
    quiet: Timer,
    engine: RefCell<Option<Arc<dyn ToastEngine>>>,
    /// The running "Transcribe anyway", for the tests to wait on.
    job: RefCell<Option<JoinHandle<()>>>,
    /// The open window, to give it the focus back from a notice that goes.
    window: RefCell<slint::Weak<ScribeWindow>>,
}

/// The notices; made once, with the main window, on the interface thread.
#[derive(Clone)]
pub struct Toasts(Rc<Center>);

impl Toasts {
    /// Notices that follow `state`'s engine events from now on.
    pub fn new(state: &ShellState) -> Self {
        let center = Rc::new(Center {
            stack: RefCell::default(),
            undos: RefCell::default(),
            gates: RefCell::new(Gates::new()),
            items: Rc::new(VecModel::default()),
            timers: RefCell::default(),
            quiet: Timer::default(),
            engine: RefCell::default(),
            job: RefCell::default(),
            window: RefCell::default(),
        });
        CENTER.with(|slot| *slot.borrow_mut() = Rc::downgrade(&center));
        state.on_event(|event| {
            let Some(heard) = Heard::of(event) else {
                return;
            };
            // On the interface thread (a test, a page) at once; from an
            // engine thread through the event loop, in order.
            if CENTER.with(|center| center.borrow().upgrade().is_some()) {
                with_center(|center| center.hear(heard));
            } else {
                let _ =
                    slint::invoke_from_event_loop(move || with_center(|center| center.hear(heard)));
            }
        });
        Self(center)
    }

    /// "Transcribe anyway" runs on `engine`.
    pub fn use_engine(&self, engine: Arc<dyn ToastEngine>) {
        *self.0.engine.borrow_mut() = Some(engine);
    }

    /// Takes in the stored settings ("Notifications" and History), as read
    /// at startup; later changes arrive as events.
    pub fn set_settings(&self, settings: &AppSettings) {
        self.0
            .gates
            .borrow_mut()
            .set_settings(settings.notifications_enabled, settings.history_enabled);
    }

    /// Takes in what an engine event means to the notices.
    pub fn hear(&self, heard: Heard) {
        self.0.hear(heard);
    }

    /// Shows what a page has to say that no engine event does.
    pub fn say(&self, tone: Tone, message: impl Into<String>) {
        self.0.push(Notice::new(tone, message));
    }

    /// Says that something was deleted, with "Undo" for 10 seconds
    /// ([`model::UNDO_DURATION`]). `undo` runs on the interface thread, once,
    /// when the button is used, and is dropped with the notice.
    pub fn offer_undo(&self, message: impl Into<String>, undo: impl FnOnce() + 'static) {
        let id = self.0.push(Notice {
            action: Some(Action::Undo),
            ..Notice::new(Tone::Success, message)
        });
        self.0.undos.borrow_mut().insert(id, Box::new(undo));
    }

    /// Shows the notices in `ui` and sends its buttons here.
    pub fn show_in(&self, ui: &ScribeWindow) {
        // What was on screen before the window opened again is shown, not
        // said again: only a notice that arrives from now on is announced.
        for row in 0..self.0.items.row_count() {
            if let Some(mut item) = self.0.items.row_data(row)
                && item.announce
            {
                item.announce = false;
                self.0.items.set_row_data(row, item);
            }
        }
        *self.0.window.borrow_mut() = ui.as_weak();
        let slots = ui.global::<ToastSlots>();
        slots.set_items(ModelRc::from(self.0.items.clone()));
        let weak = Rc::downgrade(&self.0);
        slots.on_act(move |id| {
            if let Some(center) = weak.upgrade() {
                center.act(u64::try_from(id).unwrap_or_default());
            }
        });
        let weak = Rc::downgrade(&self.0);
        slots.on_dismiss(move |id| {
            if let Some(center) = weak.upgrade() {
                center.dismiss(u64::try_from(id).unwrap_or_default());
            }
        });
    }

    /// The notices on screen, oldest first.
    pub fn toasts(&self) -> Vec<Toast> {
        self.0.stack.borrow().toasts().to_vec()
    }

    /// Uses notice `id`'s button, as a click does.
    pub fn act(&self, id: u64) {
        self.0.act(id);
    }

    /// Takes notice `id` away, as its dismiss button does.
    pub fn dismiss(&self, id: u64) {
        self.0.dismiss(id);
    }

    /// Waits for a running "Transcribe anyway" to finish; its notice then
    /// waits in the event loop.
    pub fn wait_idle(&self) {
        let job = self.0.job.borrow_mut().take();
        if let Some(job) = job {
            let _ = job.join();
        }
    }
}

impl Center {
    fn hear(self: &Rc<Self>, heard: Heard) {
        let outcome = self.gates.borrow_mut().take(heard);
        if outcome.quiet {
            let weak = Rc::downgrade(self);
            self.quiet
                .start(TimerMode::SingleShot, QUIET_SPELL, move || {
                    if let Some(center) = weak.upgrade() {
                        center.gates.borrow_mut().quiet = false;
                    }
                });
        }
        if let Some(notice) = outcome.notice {
            self.push(notice);
        }
    }

    fn push(self: &Rc<Self>, notice: Notice) -> u64 {
        let lifetime = notice.lifetime();
        let id = self.stack.borrow_mut().push(notice);
        if let Some(lifetime) = lifetime {
            let timer = Timer::default();
            let weak = Rc::downgrade(self);
            timer.start(TimerMode::SingleShot, lifetime, move || {
                if let Some(center) = weak.upgrade() {
                    center.dismiss(id);
                }
            });
            self.timers.borrow_mut().insert(id, timer);
        }
        self.sync();
        id
    }

    fn dismiss(&self, id: u64) {
        if self.stack.borrow_mut().dismiss(id) {
            self.sync();
        }
    }

    fn act(self: &Rc<Self>, id: u64) {
        let action = self
            .stack
            .borrow()
            .get(id)
            .and_then(|toast| toast.notice.action);
        let Some(action) = action else {
            return;
        };
        let undo = self.undos.borrow_mut().remove(&id);
        // Using the button dismisses its notice, as today.
        self.dismiss(id);
        if action == Action::Undo {
            if let Some(undo) = undo {
                undo();
            }
            return;
        }
        let Some(engine) = self.engine.borrow().clone() else {
            self.finish(Err(engine::not_ready()));
            return;
        };
        let spawned = std::thread::Builder::new()
            .name("transcribe-anyway".into())
            .spawn(move || {
                let result = engine.transcribe_anyway();
                let _ = slint::invoke_from_event_loop(move || {
                    with_center(|center| center.finish(result));
                });
            });
        match spawned {
            // An earlier one is let go: the worker runs them in turn, and
            // its notice still arrives through the event loop.
            Ok(job) => drop(self.job.borrow_mut().replace(job)),
            Err(error) => log::warn!("\"Transcribe anyway\" could not start: {error}"),
        }
    }

    /// The notice after "Transcribe anyway", said with History as it is
    /// now.
    fn finish(self: &Rc<Self>, result: Result<Transcribed, CommandError>) {
        let history = self.gates.borrow().history;
        self.push(model::transcribed_notice(result, history));
    }

    /// Brings the window's rows to the stack: gone notices are removed,
    /// new ones added at the end (a notice only ever arrives on top), and
    /// the timers of gone notices stopped.
    fn sync(&self) {
        let stack = self.stack.borrow();
        let ids: Vec<u64> = stack.toasts().iter().map(|toast| toast.id).collect();
        self.timers.borrow_mut().retain(|id, _| ids.contains(id));
        self.undos.borrow_mut().retain(|id, _| ids.contains(id));
        for row in (0..self.items.row_count()).rev() {
            let shown = self.items.row_data(row).map(|item| row_id(&item));
            if shown.is_none_or(|id| !ids.contains(&id)) {
                self.items.remove(row);
            }
        }
        let last = (self.items.row_count() > 0)
            .then(|| self.items.row_data(self.items.row_count() - 1))
            .flatten()
            .map(|item| row_id(&item))
            .unwrap_or(0);
        for toast in stack.toasts().iter().filter(|toast| toast.id > last) {
            self.items.push(item(toast));
        }
        drop(stack);
        self.give_focus_back();
    }

    /// A notice whose button had the keyboard focus is gone without that
    /// button handing it back (a newer offer replaced it): the window takes
    /// it, as today's page does when the focused element goes.
    fn give_focus_back(&self) {
        let Some(ui) = self.window.borrow().upgrade() else {
            return;
        };
        let slots = ui.global::<ToastSlots>();
        let focused = u64::try_from(slots.get_focused()).unwrap_or_default();
        if focused != 0 && self.stack.borrow().get(focused).is_none() {
            slots.set_focused(0);
            ui.invoke_take_focus_back();
        }
    }
}

fn row_id(item: &ToastItem) -> u64 {
    u64::try_from(item.id).unwrap_or_default()
}

fn item(toast: &Toast) -> ToastItem {
    ToastItem {
        id: i32::try_from(toast.id).unwrap_or(i32::MAX),
        message: SharedString::from(toast.notice.message.as_str()),
        tone: match toast.notice.tone {
            Tone::Info => ToastTone::Info,
            Tone::Success => ToastTone::Success,
            Tone::Error => ToastTone::Error,
        },
        action: toast
            .notice
            .action
            .map(|action| SharedString::from(action.label()))
            .unwrap_or_default(),
        announce: true,
    }
}
