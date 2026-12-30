//! The Hotkeys page (Stage 4 of `docs/NATIVE-PHASE3.md`): today's
//! `HotkeysView` (`app/src/views/Hotkeys.tsx`), one card with Reset to
//! defaults, Refresh and a row per action, each row's shortcut a button
//! that records a new one, on the real engine.
//!
//! - `engine`: what the page asks of the engine, the trait and the real one.
//! - `model`: what the page shows, how keys become a shortcut, how a change
//!   is saved, as today's.
//! - `fixtures`: a fixture engine for the proofs; no hotkey is registered.
//! - `show`: the model handed to Slint (`ui/pages/hotkeys.slint`) and the
//!   controls wired back.
//!
//! While a row records, the global hotkeys are released
//! ([`engine::HotkeysEngine::suspend`]) so the keys reach the page instead of
//! starting a dictation; they are registered again however the recording
//! ends: a combination saved (the rebind registers the set), Escape, the
//! button pressed again, the focus leaving the button or the window, the
//! page closing or the window closing (the controller going).
//!
//! [`HotkeysController`] holds the model and runs every engine call on one
//! thread of its own, in order, so the interface never waits on the engine.
//! Every job holds the engine itself, so a change asked for reaches it even
//! when the page closes before the job's turn; only showing the answer needs
//! the page.

pub mod engine;
pub mod fixtures;
pub mod model;
pub mod show;
#[cfg(test)]
mod tests;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak, mpsc};
use std::time::Duration;

use scribe_core::{
    events::CoreEvent,
    hotkeys::{HotkeyAction, HotkeyStatus},
    settings::TriggerEdge,
};

use engine::HotkeysEngine;
use model::{HotkeysModel, Keystroke, Recorded};

type Hook = Arc<dyn Fn() + Send + Sync>;
type Job = Box<dyn FnOnce() + Send>;
type Shown = Box<dyn FnOnce(&HotkeysController) + Send>;

struct Inner {
    engine: Arc<dyn HotkeysEngine>,
    model: Mutex<HotkeysModel>,
    changed: Mutex<Option<Hook>>,
    jobs: Mutex<crate::jobs::Sender<Job>>,
}

impl Drop for Inner {
    /// The page or the window closed while a row recorded: the hotkeys are
    /// registered again. The job runs on the page's thread, which ends once
    /// it has run what was queued.
    fn drop(&mut self) {
        let recording = lock(&self.model).capture.action.is_some();
        if recording {
            let engine = self.engine.clone();
            let _ = lock(&self.jobs).send(Box::new(move || {
                resume(engine.as_ref());
            }));
        }
    }
}

/// Registers the released hotkeys again. True when some could not be (the
/// engine also announces them); the page then reads the status, whose rows
/// say which and why.
fn resume(engine: &dyn HotkeysEngine) -> bool {
    let failures = engine.resume();
    if !failures.is_empty() {
        log::warn!(
            "After recording, {} hotkeys could not be registered again",
            failures.len()
        );
    }
    !failures.is_empty()
}

/// Runs `job`; a panic in it is logged and stops only that job, so the
/// page's thread goes on with the next one (a queued resume above all).
fn contained<R>(what: &str, job: impl FnOnce() -> R) -> Option<R> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)) {
        Ok(result) => Some(result),
        Err(_) => {
            log::error!("A Hotkeys page job ({what}) panicked; the page goes on");
            None
        }
    }
}

/// The page's state and the engine behind it. Clones share one state.
#[derive(Clone)]
pub struct HotkeysController {
    inner: Arc<Inner>,
}

/// See [`HotkeysController::downgrade`].
#[derive(Clone)]
pub struct WeakHotkeys(Weak<Inner>);

impl WeakHotkeys {
    pub fn upgrade(&self) -> Option<HotkeysController> {
        self.0.upgrade().map(|inner| HotkeysController { inner })
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl HotkeysController {
    pub fn new(engine: Arc<dyn HotkeysEngine>) -> Self {
        let (send, receive) = crate::jobs::channel::<Job>();
        // The page's one engine thread; it ends when the controller goes.
        let spawned = crate::jobs::serve("hotkeys", receive, |job| {
            contained("a queued job", job);
        });
        if let Err(error) = spawned {
            log::warn!("The Hotkeys page's thread could not start: {error}");
        }
        let mut model = HotkeysModel::new();
        model.hotkeys_off = !engine.hotkeys_enabled();
        Self {
            inner: Arc::new(Inner {
                engine,
                model: Mutex::new(model),
                changed: Mutex::new(None),
                jobs: Mutex::new(send),
            }),
        }
    }

    /// A handle that does not keep the page alive.
    pub fn downgrade(&self) -> WeakHotkeys {
        WeakHotkeys(Arc::downgrade(&self.inner))
    }

    /// Called (on any thread) each time what the page shows changed.
    pub fn on_change(&self, hook: impl Fn() + Send + Sync + 'static) {
        *lock(&self.inner.changed) = Some(Arc::new(hook));
    }

    pub fn model(&self) -> HotkeysModel {
        lock(&self.inner.model).clone()
    }

    fn change<R>(&self, edit: impl FnOnce(&mut HotkeysModel) -> R) -> R {
        let result = edit(&mut lock(&self.inner.model));
        let hook = lock(&self.inner.changed).clone();
        if let Some(hook) = hook {
            hook();
        }
        result
    }

    /// Runs `work` on the page's engine thread, after what was asked
    /// before. The work holds the engine, so it runs even when the page has
    /// closed; what it returns is shown only while the page is open. When
    /// the work panics, the hotkeys are registered again if a recording had
    /// released them, nothing waits any more, and the status is read again.
    fn run(&self, work: impl FnOnce(&dyn HotkeysEngine) -> Shown + Send + 'static) {
        let engine = self.inner.engine.clone();
        let weak: Weak<Inner> = Arc::downgrade(&self.inner);
        let sent = lock(&self.inner.jobs).send(Box::new(move || {
            let shown = contained("an engine call", || work(engine.as_ref()));
            let Some(show) = shown else {
                contained("registering the hotkeys again", || resume(engine.as_ref()));
                let status =
                    contained("reading the status", || engine.status()).and_then(Result::ok);
                if let Some(inner) = weak.upgrade() {
                    HotkeysController { inner }.change(|m| {
                        m.job_failed();
                        m.refreshed(status);
                    });
                }
                return;
            };
            if let Some(inner) = weak.upgrade() {
                show(&HotkeysController { inner });
            }
        }));
        if sent.is_err() {
            log::warn!("The Hotkeys page's thread is gone; an action was dropped");
        }
    }

    /// Waits until every job asked for so far has run (tests and proofs).
    /// False when they did not within 20 seconds.
    pub fn wait_idle(&self) -> bool {
        let (done, wait) = mpsc::channel::<()>();
        self.run(move |_| {
            let _ = done.send(());
            Box::new(|_| ())
        });
        wait.recv_timeout(Duration::from_secs(20)).is_ok()
    }

    /// The page opened: the stored settings and the status.
    pub fn start(&self) {
        self.run(|engine| {
            let stored = engine.stored();
            if let Err(error) = &stored {
                log::warn!("Hotkeys could not read the settings. {}", error.message);
            }
            Box::new(move |this| {
                if let Ok(stored) = stored {
                    this.change(|m| m.set_settings(&stored));
                }
            })
        });
        self.refresh();
    }

    /// Refresh (and the error line's Refresh): the status again. Never
    /// while a row records: with the hotkeys released every row would read
    /// as unregistered, so a Refresh then (a screen reader's, which moves no
    /// focus) ends the recording first and reads the status once they are
    /// back.
    pub fn refresh(&self) {
        if self.model().capturing().is_some() {
            self.cancel_capture();
        }
        self.change(HotkeysModel::begin_load);
        self.run(|engine| {
            let answer = engine.status();
            if let Err(error) = &answer {
                log::warn!("Hotkeys could not read the status. {}", error.message);
            }
            Box::new(move |this| this.change(|m| m.loaded(answer)))
        });
    }

    /// A row's button was pressed (or clicked): recording starts and the
    /// hotkeys are released; pressed again while recording, it stops.
    pub fn press_bind(&self, action: HotkeyAction) {
        if self.model().capturing() == Some(action) {
            self.cancel_capture();
            return;
        }
        if self.change(|m| m.start_capture(action)) {
            self.run(|engine| {
                engine.suspend();
                Box::new(|_| ())
            });
        }
    }

    /// The recording ends without a change (Escape, the focus leaving the
    /// button or the window, a press elsewhere): the hotkeys come back.
    pub fn cancel_capture(&self) {
        if self.change(HotkeysModel::cancel_capture) {
            self.resume_then_show();
        }
    }

    /// Registers the hotkeys again; when some cannot be, reads the status,
    /// whose rows then say which and why.
    fn resume_then_show(&self) {
        self.run(|engine| -> Shown {
            if !resume(engine) {
                return Box::new(|_| ());
            }
            let status = engine.status().ok();
            Box::new(move |this| {
                if let Some(status) = status {
                    this.change(|m| m.status = Some(status));
                }
            })
        });
    }

    /// A key while a row records. True when the page took it (the window
    /// does nothing else with it).
    pub fn key(&self, stroke: &Keystroke) -> bool {
        if self.model().capturing().is_none() {
            return false;
        }
        match self.change(|m| m.key(stroke)) {
            Recorded::Nothing | Recorded::Held => {}
            Recorded::Cancelled => self.resume_then_show(),
            Recorded::Done(action, shortcut) => self.rebind(action, shortcut),
        }
        true
    }

    /// Saves a recorded combination (`applyRebind`), or none at all. The rebind registers
    /// the new set, or the working one again when Windows refuses the new
    /// key; a refusal before that (a duplicate, a key the engine does not
    /// know) leaves the hotkeys released, so they are registered again
    /// before the status is read.
    fn rebind(&self, action: HotkeyAction, shortcut: String) {
        self.change(|m| m.saving(Some(action)));
        self.run(move |engine| {
            let answer = engine.rebind(action, &shortcut);
            let resume_failed = resume(engine);
            let mut fresh = answer_then_status(engine, &answer);
            if resume_failed && fresh.is_none() {
                fresh = engine.status().ok();
            }
            Box::new(move |this| {
                this.change(|m| {
                    let refused = answer.is_err();
                    m.saved(action, answer);
                    if refused || resume_failed {
                        m.refreshed(fresh);
                    }
                })
            })
        });
    }

    /// Clear: the action has no shortcut from now on. Only for one that can
    /// do without ([`HotkeyAction::can_be_unset`]).
    pub fn clear(&self, action: HotkeyAction) {
        let model = self.model();
        if model.busy || model.capturing().is_some() || !action.can_be_unset() {
            return;
        }
        self.rebind(action, String::new());
    }

    /// Press or Release was chosen (`applyTrigger`).
    pub fn set_trigger(&self, action: HotkeyAction, trigger: TriggerEdge) {
        let model = self.model();
        if model.busy || model.capturing().is_some() {
            // The choice is disabled; draw the model again.
            self.change(|_| ());
            return;
        }
        self.change(|m| m.saving(Some(action)));
        self.run(move |engine| {
            let answer = engine.set_trigger(action, trigger);
            let fresh = answer_then_status(engine, &answer);
            Box::new(move |this| {
                this.change(|m| {
                    let failed = answer.is_err();
                    m.saved(action, answer);
                    if failed {
                        m.refreshed(fresh);
                    }
                })
            })
        });
    }

    /// Reset to defaults.
    pub fn reset(&self) {
        if !self.model().reset_enabled() {
            return;
        }
        self.change(|m| m.saving(None));
        self.run(|engine| {
            let answer = engine.reset();
            if let Err(error) = &answer {
                log::warn!("Could not reset the hotkeys. {}", error.message);
            }
            Box::new(move |this| this.change(|m| m.reset_done(answer)))
        });
    }

    /// The engine's events while the page is open: the stored settings
    /// changed (this page's saves, another window).
    pub fn on_event(&self, event: &CoreEvent) {
        if let CoreEvent::SettingsChanged(settings) = event {
            self.change(|m| m.set_settings(settings));
        }
    }
}

/// After a refused change, today's page reads the status again (a failed
/// read keeps the last one).
fn answer_then_status(
    engine: &dyn HotkeysEngine,
    answer: &Result<HotkeyStatus, scribe_core::error::CommandError>,
) -> Option<HotkeyStatus> {
    let Err(error) = answer else {
        return None;
    };
    log::warn!("A hotkey change was refused. {}", error.message);
    engine.status().ok()
}
