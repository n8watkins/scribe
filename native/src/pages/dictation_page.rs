//! The Dictation page (Stage 4 of `docs/NATIVE-PHASE3.md`): today's
//! `DictationPage` (`app/src/views/pages.tsx`), its "After you dictate" card
//! (`OutputSettingRows`, `app/src/components/OutputSettings.tsx`) above its
//! "Floating pill" card (`PillSettings`, `app/src/views/Settings.tsx`), on
//! the real engine. The tray's "Settings" item and the route `settings`
//! open it, as today's (`nav::route_to_page`).
//!
//! - `engine`: what the page asks of the engine, the trait and the real one.
//! - `model`: what the page shows and how a change is saved, as today's.
//! - `fixtures`: a fixture engine for the proofs; no real settings are read.
//! - `show`: the model handed to Slint (`ui/pages/dictation_page.slint`) and
//!   the controls wired back.
//!
//! The module is `dictation_page`, not `dictation`: `scripts/dictation.ps1`
//! is Stage 2's real dictation through the pill and the tray, and a page's
//! files are found by its name (`.github/scripts/native-ci.mjs`).
//!
//! [`DictationController`] holds the model and runs every engine call on
//! one thread of its own, in order, so the interface never waits on the
//! database. The window builds one when the page opens and drops it when
//! the page or the window closes.

pub mod engine;
pub mod fixtures;
pub mod model;
pub mod show;
#[cfg(test)]
mod tests;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak, mpsc};
use std::time::Duration;

use scribe_core::events::CoreEvent;

use engine::{Change, DictationEngine, DictationSettings};
use model::{DictationModel, error_text};

type Hook = Arc<dyn Fn() + Send + Sync>;
type Job = Box<dyn FnOnce() + Send>;

struct Inner {
    engine: Arc<dyn DictationEngine>,
    model: Mutex<DictationModel>,
    changed: Mutex<Option<Hook>>,
    jobs: Mutex<mpsc::Sender<Job>>,
}

/// The page's state and the engine behind it. Clones share one state.
#[derive(Clone)]
pub struct DictationController {
    inner: Arc<Inner>,
}

/// See [`DictationController::downgrade`].
#[derive(Clone)]
pub struct WeakDictation(Weak<Inner>);

impl WeakDictation {
    pub fn upgrade(&self) -> Option<DictationController> {
        self.0.upgrade().map(|inner| DictationController { inner })
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl DictationController {
    pub fn new(engine: Arc<dyn DictationEngine>) -> Self {
        let (send, receive) = mpsc::channel::<Job>();
        // The page's one engine thread; it ends when the controller goes.
        let spawned = std::thread::Builder::new()
            .name("dictation-page".into())
            .spawn(move || {
                for job in receive {
                    job();
                }
            });
        if let Err(error) = spawned {
            log::warn!("The Dictation page's thread could not start: {error}");
        }
        Self {
            inner: Arc::new(Inner {
                engine,
                model: Mutex::new(DictationModel::default()),
                changed: Mutex::new(None),
                jobs: Mutex::new(send),
            }),
        }
    }

    /// A handle that does not keep the page alive.
    pub fn downgrade(&self) -> WeakDictation {
        WeakDictation(Arc::downgrade(&self.inner))
    }

    /// Called (on any thread) each time what the page shows changed.
    pub fn on_change(&self, hook: impl Fn() + Send + Sync + 'static) {
        *lock(&self.inner.changed) = Some(Arc::new(hook));
    }

    pub fn model(&self) -> DictationModel {
        lock(&self.inner.model).clone()
    }

    fn edit<R>(&self, edit: impl FnOnce(&mut DictationModel) -> R) -> R {
        let result = edit(&mut lock(&self.inner.model));
        let hook = lock(&self.inner.changed).clone();
        if let Some(hook) = hook {
            hook();
        }
        result
    }

    /// Runs `job` on the page's engine thread, after what was asked before.
    fn run(&self, job: impl FnOnce(&DictationController) + Send + 'static) {
        let weak: Weak<Inner> = Arc::downgrade(&self.inner);
        let sent = lock(&self.inner.jobs).send(Box::new(move || {
            if let Some(inner) = weak.upgrade() {
                job(&DictationController { inner });
            }
        }));
        if sent.is_err() {
            log::warn!("The Dictation page's thread is gone; an action was dropped");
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

    /// The page opened, or Refresh: the stored settings, unless a settings
    /// event came while they were read (it is newer: `pages::settings_sync`).
    pub fn start(&self) {
        self.run(|this| {
            let asked = this.model_heard();
            this.read(asked);
        });
    }

    fn model_heard(&self) -> u64 {
        lock(&self.inner.model).heard()
    }

    fn read(&self, asked: u64) {
        match self.inner.engine.settings() {
            Ok(settings) => self.edit(|m| m.loaded(settings, asked)),
            Err(error) => {
                log::warn!(
                    "The Dictation page could not read the settings: {}",
                    error.message
                );
                self.edit(|m| m.error = Some(error_text(&error)));
            }
        }
    }

    /// The user changed a control.
    pub fn change(&self, change: Change) {
        let Some(save) = self.edit(|m| m.change(&change)) else {
            // Nothing to save; the controls show the model again.
            self.edit(|_| ());
            return;
        };
        // The save holds the engine itself: the page showed the change as
        // made, so it is saved even when the page or the window closes
        // before its turn comes. Only the page's answer needs the page.
        let engine = self.inner.engine.clone();
        let weak = Arc::downgrade(&self.inner);
        let sent = lock(&self.inner.jobs).send(Box::new(move || {
            let answer = engine.save(&save.patch);
            if let Err(error) = &answer {
                let keys: Vec<&str> = save.patch.keys().map(String::as_str).collect();
                log::warn!("Could not change {}. {}", keys.join(", "), error.message);
            }
            if let Some(inner) = weak.upgrade() {
                let page = DictationController { inner };
                let again = page.edit(|m| {
                    m.saved(save, answer);
                    m.read_again()
                });
                if again {
                    // On the page's thread already: read now.
                    page.read(page.model_heard());
                }
            }
        }));
        if sent.is_err() {
            log::warn!("The Dictation page's thread is gone; a save was dropped");
        }
    }

    /// The engine's events while the page is open: the stored settings
    /// changed (the Hotkeys page, another window).
    pub fn on_event(&self, event: &CoreEvent) {
        if let CoreEvent::SettingsChanged(settings) = event {
            let settings = DictationSettings::from_settings(settings);
            self.edit(|m| m.follow(settings));
        }
    }
}
