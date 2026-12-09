//! The General page (Stage 4 of `docs/NATIVE-PHASE3.md`): today's
//! `GeneralPage` (`app/src/views/pages.tsx`), its "App" card of six switches
//! (`AppBehaviorSettings`, `views/Settings.tsx`) beside the "Updates" card
//! (`UpdatesPanel.tsx`), on the real engine.
//!
//! - `engine`: what the page asks of the engine, the trait and the real one.
//! - `model`: what the page shows and how a flip is saved, as today's.
//! - `fixtures`: a fixture engine for the proofs; no real settings are read.
//! - `show`: the model handed to Slint (`ui/pages/general.slint`) and the
//!   switches wired back.
//!
//! The "Updates" card is the update screens' (`update_view`), which the
//! window runs whether or not the page is open; the page only places it.
//!
//! [`GeneralController`] holds the model and runs every engine call on one
//! thread of its own, in order, so the interface never waits on the
//! database. The window builds one when General opens and drops it when the
//! page or the window closes.

pub mod engine;
pub mod fixtures;
pub mod model;
pub mod show;
#[cfg(test)]
mod tests;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak, mpsc};
use std::time::Duration;

use scribe_core::events::CoreEvent;

use engine::{GeneralEngine, GeneralSettings, Switch};
use model::{GeneralModel, error_text};

type Hook = Arc<dyn Fn() + Send + Sync>;
type Job = Box<dyn FnOnce() + Send>;

struct Inner {
    engine: Arc<dyn GeneralEngine>,
    model: Mutex<GeneralModel>,
    changed: Mutex<Option<Hook>>,
    jobs: Mutex<mpsc::Sender<Job>>,
}

/// The page's state and the engine behind it. Clones share one state.
#[derive(Clone)]
pub struct GeneralController {
    inner: Arc<Inner>,
}

/// See [`GeneralController::downgrade`].
#[derive(Clone)]
pub struct WeakGeneral(Weak<Inner>);

impl WeakGeneral {
    pub fn upgrade(&self) -> Option<GeneralController> {
        self.0.upgrade().map(|inner| GeneralController { inner })
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl GeneralController {
    pub fn new(engine: Arc<dyn GeneralEngine>) -> Self {
        let (send, receive) = mpsc::channel::<Job>();
        // The page's one engine thread; it ends when the controller goes.
        let spawned = std::thread::Builder::new()
            .name("general".into())
            .spawn(move || {
                for job in receive {
                    job();
                }
            });
        if let Err(error) = spawned {
            log::warn!("The General page's thread could not start: {error}");
        }
        Self {
            inner: Arc::new(Inner {
                engine,
                model: Mutex::new(GeneralModel::default()),
                changed: Mutex::new(None),
                jobs: Mutex::new(send),
            }),
        }
    }

    /// A handle that does not keep the page alive.
    pub fn downgrade(&self) -> WeakGeneral {
        WeakGeneral(Arc::downgrade(&self.inner))
    }

    /// Called (on any thread) each time what the page shows changed.
    pub fn on_change(&self, hook: impl Fn() + Send + Sync + 'static) {
        *lock(&self.inner.changed) = Some(Arc::new(hook));
    }

    pub fn model(&self) -> GeneralModel {
        lock(&self.inner.model).clone()
    }

    fn change<R>(&self, edit: impl FnOnce(&mut GeneralModel) -> R) -> R {
        let result = edit(&mut lock(&self.inner.model));
        let hook = lock(&self.inner.changed).clone();
        if let Some(hook) = hook {
            hook();
        }
        result
    }

    /// Runs `job` on the page's engine thread, after what was asked before.
    /// It is skipped when the page has gone by then.
    fn run(&self, job: impl FnOnce(&GeneralController) + Send + 'static) {
        let weak: Weak<Inner> = Arc::downgrade(&self.inner);
        self.send(Box::new(move || {
            if let Some(inner) = weak.upgrade() {
                job(&GeneralController { inner });
            }
        }));
    }

    /// Queues `job` on the page's engine thread. The thread runs every job
    /// queued before the page went, then ends.
    fn send(&self, job: Job) {
        if lock(&self.inner.jobs).send(job).is_err() {
            log::warn!("The General page's thread is gone; an action was dropped");
        }
    }

    /// Waits until every job asked for so far has run (tests and proofs).
    pub fn wait_idle(&self) {
        let (done, wait) = mpsc::channel::<()>();
        self.run(move |_| {
            let _ = done.send(());
        });
        let _ = wait.recv_timeout(Duration::from_secs(20));
    }

    /// The page opened, or Refresh: the stored settings.
    pub fn start(&self) {
        self.run(|this| {
            let heard = this.model().heard();
            match this.inner.engine.settings() {
                Ok(settings) => this.change(|m| m.loaded(settings, heard)),
                Err(error) => {
                    log::warn!("General could not read the settings: {}", error.message);
                    this.change(|m| m.error = Some(error_text(&error)));
                }
            }
        });
    }

    /// The user flipped a switch.
    pub fn flip(&self, switch: Switch, on: bool) {
        let Some(flip) = self.change(|m| m.flip(switch, on)) else {
            // Nothing to save; the switch shows the model again.
            self.change(|_| ());
            return;
        };
        // The save holds the engine itself: the page showed the flip as
        // done, so it is saved even when the page or the window goes before
        // the job runs. Only showing the answer needs the page.
        let engine = self.inner.engine.clone();
        let weak: Weak<Inner> = Arc::downgrade(&self.inner);
        self.send(Box::new(move || {
            let answer = engine.set(flip.switch, flip.on);
            if let Err(error) = &answer {
                log::warn!(
                    "Could not change {}. {}",
                    flip.switch.label(),
                    error.message
                );
            }
            if let Some(inner) = weak.upgrade() {
                let page = GeneralController { inner };
                let again = page.change(|m| {
                    m.saved(flip, answer);
                    m.read_again()
                });
                if again {
                    page.start();
                }
            }
        }));
    }

    /// The engine's events while the page is open: the stored settings
    /// changed (the tray's "Launch at startup", another window).
    pub fn on_event(&self, event: &CoreEvent) {
        if let CoreEvent::SettingsChanged(settings) = event {
            let settings = GeneralSettings::from_settings(settings);
            self.change(|m| m.follow(settings));
        }
    }
}
