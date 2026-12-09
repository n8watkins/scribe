//! The Developer page (Stage 4 of `docs/NATIVE-PHASE3.md`): today's
//! `DeveloperView` (`app/src/views/Developer.tsx`), shown in the sidebar
//! just before About while General > "Developer settings" is on (`nav.rs`).
//! A "Window resolution" card with the window's size, live, and in Scribe
//! Dev a "Developer hotkeys" card whose button loads the production hotkeys.
//!
//! - `engine`: what the page asks of the engine, the trait and the real one.
//! - `model`: what the hotkeys card shows, as today's.
//! - `fixtures`: a fixture engine for the proofs; no real settings change.
//! - `show`: the model handed to Slint (`ui/pages/developer.slint`) and the
//!   button wired back.
//!
//! [`DeveloperController`] holds the model and runs every engine call on
//! one thread of its own, in order, so the interface never waits on the
//! database or the hotkey registration. The window builds one when the page
//! opens and drops it when the page or the window closes.

pub mod engine;
pub mod fixtures;
pub mod model;
pub mod show;
#[cfg(test)]
mod tests;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak, mpsc};
use std::time::Duration;

use engine::DeveloperEngine;
use model::DeveloperModel;
use scribe_core::error::CommandError;

type Hook = Arc<dyn Fn() + Send + Sync>;
type Job = Box<dyn FnOnce() + Send>;

struct Inner {
    engine: Arc<dyn DeveloperEngine>,
    model: Mutex<DeveloperModel>,
    changed: Mutex<Option<Hook>>,
    jobs: Mutex<mpsc::Sender<Job>>,
}

/// The page's state and the engine behind it. Clones share one state.
#[derive(Clone)]
pub struct DeveloperController {
    inner: Arc<Inner>,
}

/// See [`DeveloperController::downgrade`].
#[derive(Clone)]
pub struct WeakDeveloper(Weak<Inner>);

impl WeakDeveloper {
    pub fn upgrade(&self) -> Option<DeveloperController> {
        self.0.upgrade().map(|inner| DeveloperController { inner })
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs `job`; a panic in it is logged and stops only that job, so the
/// page's thread goes on with the next one (the Hotkeys page's own).
fn contained<R>(what: &str, job: impl FnOnce() -> R) -> Option<R> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)) {
        Ok(result) => Some(result),
        Err(_) => {
            log::error!("A Developer page job ({what}) panicked; the page goes on");
            None
        }
    }
}

impl DeveloperController {
    pub fn new(engine: Arc<dyn DeveloperEngine>) -> Self {
        let (send, receive) = mpsc::channel::<Job>();
        // The page's one engine thread; it ends when the controller goes
        // and every job sent before has run.
        let spawned = std::thread::Builder::new()
            .name("developer".into())
            .spawn(move || {
                for job in receive {
                    contained("a queued job", job);
                }
            });
        if let Err(error) = spawned {
            log::warn!("The Developer page's thread could not start: {error}");
        }
        Self {
            inner: Arc::new(Inner {
                engine,
                model: Mutex::new(DeveloperModel::default()),
                changed: Mutex::new(None),
                jobs: Mutex::new(send),
            }),
        }
    }

    /// A handle that does not keep the page alive.
    pub fn downgrade(&self) -> WeakDeveloper {
        WeakDeveloper(Arc::downgrade(&self.inner))
    }

    /// Called (on any thread) each time what the page shows changed.
    pub fn on_change(&self, hook: impl Fn() + Send + Sync + 'static) {
        *lock(&self.inner.changed) = Some(Arc::new(hook));
    }

    pub fn model(&self) -> DeveloperModel {
        lock(&self.inner.model).clone()
    }

    fn change<R>(&self, edit: impl FnOnce(&mut DeveloperModel) -> R) -> R {
        let result = edit(&mut lock(&self.inner.model));
        let hook = lock(&self.inner.changed).clone();
        if let Some(hook) = hook {
            hook();
        }
        result
    }

    /// Runs `call` on the page's engine thread, after what was asked before.
    /// The job holds the engine, so the call reaches it even when the page
    /// closes before its turn (a load the user asked for is never dropped);
    /// only showing its answer needs the page. A call that panics shows
    /// `None`, so the page never waits on it for good.
    fn run<T: Send + 'static>(
        &self,
        call: impl FnOnce(&dyn DeveloperEngine) -> T + Send + 'static,
        show: impl FnOnce(&DeveloperController, Option<T>) + Send + 'static,
    ) {
        let engine = self.inner.engine.clone();
        let weak: Weak<Inner> = Arc::downgrade(&self.inner);
        let sent = lock(&self.inner.jobs).send(Box::new(move || {
            let answer = contained("an engine call", || call(engine.as_ref()));
            if let Some(inner) = weak.upgrade() {
                show(&DeveloperController { inner }, answer);
            }
        }));
        if sent.is_err() {
            log::warn!("The Developer page's thread is gone; an action was dropped");
        }
    }

    /// Waits until every job asked for so far has run (tests and proofs).
    pub fn wait_idle(&self) {
        let (done, wait) = mpsc::channel::<()>();
        self.run(
            |_| (),
            move |_, _| {
                let _ = done.send(());
            },
        );
        let _ = wait.recv_timeout(Duration::from_secs(20));
    }

    /// The page opened: whether this is Scribe Dev, and whether this copy
    /// takes global hotkeys.
    pub fn start(&self) {
        self.run(
            |engine| (engine.dev_flavor(), engine.hotkeys_enabled()),
            |this, answer| {
                // A call that panicked leaves the page as it opened: no
                // hotkeys card.
                if let Some((dev, hotkeys)) = answer {
                    this.change(|m| {
                        m.dev_flavor = dev;
                        m.hotkeys_off = !hotkeys;
                    });
                }
            },
        );
    }

    /// "Load production defaults" was pressed.
    pub fn load_production_defaults(&self) {
        if !self.change(DeveloperModel::load) {
            return;
        }
        self.run(
            |engine| {
                let answer = engine.load_production_defaults();
                if let Err(error) = &answer {
                    log::warn!("Could not load the production hotkeys. {}", error.message);
                }
                answer
            },
            |this, answer| {
                let answer = answer.unwrap_or_else(|| {
                    Err(CommandError::new(
                        "developer_load_failed",
                        "The production hotkeys could not be loaded. The log says why.",
                    ))
                });
                this.change(|m| m.loaded(answer));
            },
        );
    }
}
