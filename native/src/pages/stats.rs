//! The Stats page: how much was dictated, on which days and at which hours,
//! where it went and what Scribe changed in it, all from the daily totals
//! the engine keeps on this PC (`scribe_core::usage_stats`, "Keep usage
//! stats" on Your data). Home's map of the last six months is worked out by
//! this page's `model` too.
//!
//! - `engine`: what the page asks of the engine, the trait and the real one.
//! - `model`: what the page shows, for the days chosen in the title bar.
//! - `fixtures`: a fixture engine for the proofs, with invented numbers.
//! - `show`: the model handed to Slint (`ui/pages/stats.slint`) and its
//!   controls wired back.
//!
//! [`StatsController`] holds the model and runs every engine call on one
//! thread, in order. The window builds one when the page opens and drops it
//! when the page or the window closes. No timer runs: the page reads again
//! when the engine says a dictation ended or a setting changed, and when the
//! window comes to the front.

pub mod engine;
pub mod fixtures;
pub mod model;
pub mod show;
#[cfg(test)]
mod tests;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use scribe_core::{app_state::AppStatus, events::CoreEvent};

use engine::StatsEngine;
use model::{Range, StatsModel};

use crate::friendly_error::friendly_message;
use crate::jobs;

/// How long the page waits after an event before it reads again: one
/// dictation sends several.
const SETTLE: Duration = Duration::from_millis(250);

type Hook = Arc<dyn Fn() + Send + Sync>;
type Job = Box<dyn FnOnce() + Send>;

struct Inner {
    engine: Arc<dyn StatsEngine>,
    model: Mutex<StatsModel>,
    changed: Mutex<Option<Hook>>,
    jobs: Mutex<jobs::Sender<Job>>,
    settle: Duration,
    /// A read is to come: events before it need no other.
    reading: AtomicBool,
}

/// The page's state and the engine behind it. Clones share one state.
#[derive(Clone)]
pub struct StatsController {
    inner: Arc<Inner>,
}

/// See [`StatsController::downgrade`].
#[derive(Clone)]
pub struct WeakStats(Weak<Inner>);

impl WeakStats {
    pub fn upgrade(&self) -> Option<StatsController> {
        self.0.upgrade().map(|inner| StatsController { inner })
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl StatsController {
    pub fn new(engine: Arc<dyn StatsEngine>) -> Self {
        Self::settling(engine, SETTLE)
    }

    /// With a wait after an event of its own (the tests: none).
    pub fn settling(engine: Arc<dyn StatsEngine>, settle: Duration) -> Self {
        let (send, receive) = jobs::channel::<Job>();
        if let Err(error) = jobs::serve("stats", receive, |job| job()) {
            log::warn!("The Stats page's thread could not start: {error}");
        }
        Self {
            inner: Arc::new(Inner {
                engine,
                model: Mutex::default(),
                changed: Mutex::new(None),
                jobs: Mutex::new(send),
                settle,
                reading: AtomicBool::new(false),
            }),
        }
    }

    /// A handle that does not keep the page alive.
    pub fn downgrade(&self) -> WeakStats {
        WeakStats(Arc::downgrade(&self.inner))
    }

    /// Called (on any thread) each time what the page shows changed.
    pub fn on_change(&self, hook: impl Fn() + Send + Sync + 'static) {
        *lock(&self.inner.changed) = Some(Arc::new(hook));
    }

    pub fn model(&self) -> StatsModel {
        lock(&self.inner.model).clone()
    }

    fn change(&self, edit: impl FnOnce(&mut StatsModel)) {
        edit(&mut lock(&self.inner.model));
        let hook = lock(&self.inner.changed).clone();
        if let Some(hook) = hook {
            hook();
        }
    }

    /// Runs `job` on the page's thread, after what was asked before. It
    /// holds the engine, so what was asked just before the page closed still
    /// reaches it.
    fn run(&self, job: impl FnOnce(&dyn StatsEngine, &WeakStats) + Send + 'static) {
        let (engine, page) = (self.inner.engine.clone(), self.downgrade());
        let sent = lock(&self.inner.jobs).send(Box::new(move || job(engine.as_ref(), &page)));
        if sent.is_err() {
            log::warn!("The Stats page's thread is gone; an action was dropped");
        }
    }

    /// Waits until every job queued so far has run (tests and proofs).
    pub fn wait_idle(&self) {
        let (done, wait) = std::sync::mpsc::channel::<()>();
        self.run(move |_, _| {
            let _ = done.send(());
        });
        let _ = wait.recv_timeout(Duration::from_secs(20));
    }

    /// The page opened, or the window came to the front.
    pub fn refresh(&self) {
        if !self.inner.reading.swap(true, Ordering::SeqCst) {
            self.read();
        }
    }

    fn read(&self) {
        self.run(|engine, page| {
            let Some(page) = page.upgrade() else {
                return;
            };
            // From here on another event needs another read.
            page.inner.reading.store(false, Ordering::SeqCst);
            match engine.read() {
                Ok(read) => page.change(|m| {
                    m.read = Some(Arc::new(read));
                    m.error = None;
                }),
                Err(error) => {
                    log::warn!("Could not read the usage stats ({})", error.code);
                    page.change(|m| m.error = Some(friendly_message(&error)));
                }
            }
        });
    }

    /// The error line's Refresh.
    pub fn retry(&self) {
        self.change(|m| m.error = None);
        self.refresh();
    }

    pub fn choose(&self, range: Range) {
        self.change(|m| m.range = range);
    }

    /// "Turn on".
    pub fn turn_on(&self) {
        self.change(|m| {
            m.turning_on = true;
            m.error = None;
        });
        self.run(|engine, page| {
            let answer = engine.turn_on();
            if let Err(error) = &answer {
                log::warn!("Could not turn on the usage stats ({})", error.code);
            }
            let Some(page) = page.upgrade() else {
                return;
            };
            let turned_on = answer.is_ok();
            page.change(|m| {
                m.turning_on = false;
                m.error = answer.err().map(|error| friendly_message(&error));
            });
            if turned_on {
                page.refresh();
            }
        });
    }

    /// The engine's events while the page is open: what can have changed a
    /// number is read again, a moment later and once for all of them.
    pub fn on_event(&self, event: &CoreEvent) {
        let changes = match event {
            CoreEvent::AppState(state) => matches!(
                state.status,
                AppStatus::Idle | AppStatus::Ready | AppStatus::Error
            ),
            CoreEvent::OutputCompleted(_)
            | CoreEvent::SelectionTransformed(_)
            | CoreEvent::SettingsChanged(_)
            | CoreEvent::ReplacementsChanged(_) => true,
            _ => false,
        };
        if !changes || self.inner.reading.swap(true, Ordering::SeqCst) {
            return;
        }
        if self.inner.settle.is_zero() {
            self.read();
            return;
        }
        let page = self.downgrade();
        let waiting = jobs::after("stats-settle", self.inner.settle, move || {
            if let Some(page) = page.upgrade() {
                page.read();
            }
        });
        if let Err(error) = waiting {
            log::warn!("The Stats page could not wait for an event to settle: {error}");
            self.read();
        }
    }
}
