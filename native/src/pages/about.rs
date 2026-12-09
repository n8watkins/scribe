//! The About page (Stage 4 of `docs/NATIVE-PHASE3.md`): today's `AboutView`
//! (`app/src/views/About.tsx`) with its four tabs, the release history
//! (`ReleaseHistory` in `ReleaseNotes.tsx`) and Copy diagnostics
//! (`CopyDiagnostics.tsx`), on the real engine.
//!
//! - `engine`: what the page asks of the engine, the trait and the real one.
//! - `model`: what the page shows: the tab, the releases, the copy's state.
//! - `fixtures`: a fixture engine for the proofs; nothing real is read.
//! - `show`: the model handed to Slint (`ui/pages/about.slint`) and the
//!   page's buttons wired back.
//!
//! The release notes are drawn by the update screens' notes
//! (`ui/update/`), from `update_view`'s parsing.
//!
//! [`AboutController`] holds the model and runs every engine call on one
//! thread of its own, in order, so the interface never waits on the engine.
//! The window builds one when About opens (a fresh page, on App details
//! unless it was asked for another tab) and drops it when the page or the
//! window closes.

pub mod engine;
pub mod fixtures;
pub mod model;
pub mod show;
#[cfg(test)]
mod tests;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak, mpsc};
use std::time::Duration;

use engine::AboutEngine;
use model::{AboutModel, Tab, diagnostics_text};

type Hook = Arc<dyn Fn() + Send + Sync>;
type Job = Box<dyn FnOnce() + Send>;

struct Inner {
    engine: Arc<dyn AboutEngine>,
    model: Mutex<AboutModel>,
    changed: Mutex<Option<Hook>>,
    jobs: Mutex<mpsc::Sender<Job>>,
    /// How long "Copied" shows (`model::COPIED_FOR`; a test's shorter).
    copied_for: Duration,
}

/// The page's state and the engine behind it. Clones share one state.
#[derive(Clone)]
pub struct AboutController {
    inner: Arc<Inner>,
}

/// See [`AboutController::downgrade`].
#[derive(Clone)]
pub struct WeakAbout(Weak<Inner>);

impl WeakAbout {
    pub fn upgrade(&self) -> Option<AboutController> {
        self.0.upgrade().map(|inner| AboutController { inner })
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl AboutController {
    pub fn new(engine: Arc<dyn AboutEngine>) -> Self {
        Self::with(engine, model::COPIED_FOR)
    }

    /// The same, with "Copied" shown for `copied_for`.
    pub fn with(engine: Arc<dyn AboutEngine>, copied_for: Duration) -> Self {
        let (send, receive) = mpsc::channel::<Job>();
        // The page's one engine thread; it ends when the controller goes.
        let spawned = std::thread::Builder::new()
            .name("about".into())
            .spawn(move || {
                for job in receive {
                    job();
                }
            });
        if let Err(error) = spawned {
            log::warn!("The About page's thread could not start: {error}");
        }
        Self {
            inner: Arc::new(Inner {
                engine,
                model: Mutex::new(AboutModel::default()),
                changed: Mutex::new(None),
                jobs: Mutex::new(send),
                copied_for,
            }),
        }
    }

    /// A handle that does not keep the page alive.
    pub fn downgrade(&self) -> WeakAbout {
        WeakAbout(Arc::downgrade(&self.inner))
    }

    /// Called (on any thread) each time what the page shows changed.
    pub fn on_change(&self, hook: impl Fn() + Send + Sync + 'static) {
        *lock(&self.inner.changed) = Some(Arc::new(hook));
    }

    pub fn model(&self) -> AboutModel {
        lock(&self.inner.model).clone()
    }

    fn change<R>(&self, edit: impl FnOnce(&mut AboutModel) -> R) -> R {
        let result = edit(&mut lock(&self.inner.model));
        let hook = lock(&self.inner.changed).clone();
        if let Some(hook) = hook {
            hook();
        }
        result
    }

    /// Runs `job` on the page's engine thread, after what was asked before.
    /// The job holds the engine itself, so what the user asked for (a copy,
    /// a link) still happens when the page closes before it runs, as a
    /// promise of today's page goes on after it unmounts; only what it
    /// shows needs the page, through the weak handle.
    fn run(&self, job: impl FnOnce(&dyn AboutEngine, &WeakAbout) + Send + 'static) {
        let engine = self.inner.engine.clone();
        let page = self.downgrade();
        let sent = lock(&self.inner.jobs).send(Box::new(move || job(engine.as_ref(), &page)));
        if sent.is_err() {
            log::warn!("The About page's thread is gone; an action was dropped");
        }
    }

    /// Waits until every job asked for so far has run (tests and proofs).
    pub fn wait_idle(&self) {
        let (done, wait) = mpsc::channel::<()>();
        self.run(move |_, _| {
            let _ = done.send(());
        });
        let _ = wait.recv_timeout(Duration::from_secs(20));
    }

    /// The page opened: the version and the releases.
    pub fn start(&self) {
        self.run(|engine, page| {
            let version = engine.version();
            let changelog = engine.changelog();
            if let Some(page) = page.upgrade() {
                page.change(|m| m.loaded(version, &changelog));
            }
        });
    }

    /// A tab was chosen (a click, the arrow keys, the "What's new" line).
    pub fn set_tab(&self, tab: Tab) {
        self.change(|m| m.tab = tab);
    }

    /// Copy diagnostics: the report on the clipboard, "Copied" for 2.5 s,
    /// or the reason under the button.
    pub fn copy_diagnostics(&self) {
        let Some(round) = self.change(AboutModel::begin_copy) else {
            return;
        };
        self.run(move |engine, page| {
            let answer = engine
                .diagnostics()
                .and_then(|report| engine.copy_text(&diagnostics_text(&report)));
            match &answer {
                Ok(()) => log::info!("Diagnostics copied"),
                Err(error) => log::warn!("Could not copy the diagnostics. {}", error.message),
            }
            // The page closed meanwhile: the copy is made, nothing to show.
            let Some(this) = page.upgrade() else {
                return;
            };
            let copied = answer.is_ok();
            this.change(|m| m.copied(round, answer));
            if copied {
                let weak = this.downgrade();
                let wait = this.inner.copied_for;
                let spawned = std::thread::Builder::new()
                    .name("about-copied".into())
                    .spawn(move || {
                        std::thread::sleep(wait);
                        if let Some(this) = weak.upgrade() {
                            this.change(|m| m.copied_shown(round));
                        }
                    });
                if let Err(error) = spawned {
                    log::warn!("\"Copied\" will stay: no thread to end it. {error}");
                }
            }
        });
    }

    /// "Releases on GitHub": the releases page in the browser. A failure is
    /// only logged, as today's (`.catch(() => {})`).
    pub fn open_releases(&self) {
        self.open(model::RELEASES_URL);
    }

    /// The Slint attribution: Slint's site in the browser.
    pub fn open_slint(&self) {
        self.open(model::SLINT_URL);
    }

    fn open(&self, url: &'static str) {
        self.run(move |engine, _| {
            if let Err(error) = engine.open_url(url) {
                log::warn!("Could not open {url}. {}", error.message);
            }
        });
    }
}
