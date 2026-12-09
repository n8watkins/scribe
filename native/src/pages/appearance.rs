//! The Appearance page (Stage 4 of `docs/NATIVE-PHASE3.md`): today's
//! `AppearancePage` (`app/src/views/pages.tsx`), the "Color theme" card
//! (`ThemesView`, `views/Themes.tsx`, with the custom theme's five colors)
//! over the "Pill colors" card (`PillColorSettings`, `views/Settings.tsx`)
//! beside the "Window size" card (`WindowSizeSettings`,
//! `views/DataPrivacy.tsx`), on the real engine.
//!
//! - `engine`: what the page asks of the engine, the trait and the real one.
//! - `model`: what the page shows and how a change is saved, as today's.
//! - `fixtures`: a fixture engine for the proofs; no real settings are read.
//! - `show`: the model handed to Slint (`ui/pages/appearance.slint`) and the
//!   controls wired back.
//!
//! A theme picked here repaints the whole window as today's does: the page
//! saves the setting, the engine says the settings changed, and the window
//! follows that event (`window.rs`); the page does not paint the window.
//!
//! [`AppearanceController`] holds the model and runs every engine call on
//! one thread of its own, in order, so the interface never waits on the
//! database. The window builds one when Appearance opens and drops it when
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

use engine::{AppearanceEngine, AppearanceSettings};
use model::{AppearanceModel, Field, Save, WindowPreset, error_text};

type Hook = Arc<dyn Fn() + Send + Sync>;
type Job = Box<dyn FnOnce() + Send>;

struct Inner {
    engine: Arc<dyn AppearanceEngine>,
    model: Mutex<AppearanceModel>,
    changed: Mutex<Option<Hook>>,
    jobs: Mutex<mpsc::Sender<Job>>,
}

/// The page's state and the engine behind it. Clones share one state.
#[derive(Clone)]
pub struct AppearanceController {
    inner: Arc<Inner>,
}

/// See [`AppearanceController::downgrade`].
#[derive(Clone)]
pub struct WeakAppearance(Weak<Inner>);

impl WeakAppearance {
    pub fn upgrade(&self) -> Option<AppearanceController> {
        self.0.upgrade().map(|inner| AppearanceController { inner })
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl AppearanceController {
    pub fn new(engine: Arc<dyn AppearanceEngine>) -> Self {
        let (send, receive) = mpsc::channel::<Job>();
        // The page's one engine thread; it ends when the controller goes.
        let spawned = std::thread::Builder::new()
            .name("appearance".into())
            .spawn(move || {
                for job in receive {
                    job();
                }
            });
        if let Err(error) = spawned {
            log::warn!("The Appearance page's thread could not start: {error}");
        }
        Self {
            inner: Arc::new(Inner {
                engine,
                model: Mutex::new(AppearanceModel::default()),
                changed: Mutex::new(None),
                jobs: Mutex::new(send),
            }),
        }
    }

    /// A handle that does not keep the page alive.
    pub fn downgrade(&self) -> WeakAppearance {
        WeakAppearance(Arc::downgrade(&self.inner))
    }

    /// Called (on any thread) each time what the page shows changed.
    pub fn on_change(&self, hook: impl Fn() + Send + Sync + 'static) {
        *lock(&self.inner.changed) = Some(Arc::new(hook));
    }

    pub fn model(&self) -> AppearanceModel {
        lock(&self.inner.model).clone()
    }

    fn change<R>(&self, edit: impl FnOnce(&mut AppearanceModel) -> R) -> R {
        let result = edit(&mut lock(&self.inner.model));
        let hook = lock(&self.inner.changed).clone();
        if let Some(hook) = hook {
            hook();
        }
        result
    }

    /// Runs `job` on the page's engine thread, after what was asked before.
    fn run(&self, job: impl FnOnce(&AppearanceController) + Send + 'static) {
        let weak: Weak<Inner> = Arc::downgrade(&self.inner);
        let sent = lock(&self.inner.jobs).send(Box::new(move || {
            if let Some(inner) = weak.upgrade() {
                job(&AppearanceController { inner });
            }
        }));
        if sent.is_err() {
            log::warn!("The Appearance page's thread is gone; an action was dropped");
        }
    }

    /// Runs a save on the page's engine thread, after what was asked
    /// before. The save holds the engine, so it reaches the engine even when
    /// the page closes before its turn (a change the user made is never
    /// dropped); only showing its answer needs the page.
    fn run_save(
        &self,
        save: impl FnOnce(&dyn AppearanceEngine) -> Box<dyn FnOnce(&AppearanceController) + Send>
        + Send
        + 'static,
    ) {
        let engine = self.inner.engine.clone();
        let weak: Weak<Inner> = Arc::downgrade(&self.inner);
        let sent = lock(&self.inner.jobs).send(Box::new(move || {
            let show = save(engine.as_ref());
            if let Some(inner) = weak.upgrade() {
                show(&AppearanceController { inner });
            }
        }));
        if sent.is_err() {
            log::warn!("The Appearance page's thread is gone; a save was dropped");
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
                    log::warn!("Appearance could not read the settings: {}", error.message);
                    this.change(|m| m.error = Some(error_text(&error)));
                }
            }
        });
    }

    fn save(&self, save: Option<Save>) {
        let Some(save) = save else {
            // Nothing to save; the controls show the model again.
            self.change(|_| ());
            return;
        };
        self.run_save(move |engine| {
            let answer = engine.change(&save.change);
            if let Err(error) = &answer {
                log::warn!(
                    "Could not save {}. {}",
                    save.change.describe(),
                    error.message
                );
            }
            Box::new(move |this| {
                let again = this.change(|m| {
                    m.saved(save, answer);
                    m.read_again()
                });
                if again {
                    this.start();
                }
            })
        });
    }

    /// A theme card was clicked.
    pub fn pick_theme(&self, key: &str) {
        let save = self.change(|m| m.pick_theme(key));
        self.save(save);
    }

    /// A color field's text changed.
    pub fn edit(&self, field: Field, text: &str) {
        let save = self.change(|m| m.edit(field, text));
        self.save(save);
    }

    /// A swatch of a color field's palette was picked.
    pub fn pick_color(&self, field: Field, value: String) {
        let save = self.change(|m| m.pick_color(field, value));
        self.save(save);
    }

    /// A color's palette opened or closed: a code half typed in it goes.
    pub fn palette(&self, field: Field) {
        self.change(|m| m.drop_draft(field));
    }

    /// The window's size changed (logical pixels). A preset waiting for
    /// this resize saves the size the window got.
    pub fn resized(&self, size: (u32, u32)) {
        if self.model().size != size
            && let Some(size) = self.change(|m| m.resized(size))
        {
            self.save_window_size(size);
        }
    }

    /// A preset was clicked: the size the window is to be given now, or
    /// `None` while the card is saving. The caller resizes the window; the
    /// size it gets is saved when its resize arrives ([`Self::resized`]),
    /// or by [`Self::resize_settled`] when none comes (the window was
    /// already at that size).
    pub fn preset(&self, id: &str) -> Option<WindowPreset> {
        self.change(|m| m.preset(id))
    }

    /// A preset's resize had its time: if it never came, the window's size
    /// now is saved.
    pub fn resize_settled(&self) {
        if let Some(size) = self.change(AppearanceModel::resize_arrived) {
            self.save_window_size(size);
        }
    }

    /// Keep the current size was clicked.
    pub fn keep_size(&self) {
        if self.change(AppearanceModel::keep) {
            let size = self.model().size;
            self.save_window_size(size);
        }
    }

    /// Saves `size` (logical pixels) as the size Scribe opens at.
    pub fn save_window_size(&self, size: (u32, u32)) {
        let page = self.downgrade();
        self.run_save(move |engine| {
            let answer = engine.save_window_size(size);
            if let Err(error) = &answer {
                log::warn!("Could not save the window size. {}", error.message);
            }
            // Today's card reloads everything after it saved; a closed page
            // has nothing to reload. The read is older than any event heard
            // after it starts (`loaded`).
            let reload = page.upgrade().and_then(|page| {
                let heard = page.model().heard();
                engine.settings().ok().map(|settings| (settings, heard))
            });
            // One change: the card is never seen done before its reload is
            // shown.
            Box::new(move |this| {
                this.change(|m| {
                    m.window_saved(answer);
                    if let Some((settings, heard)) = reload {
                        m.loaded(settings, heard);
                    }
                })
            })
        });
    }

    /// The engine's events while the page is open: the stored settings
    /// changed (another window, this page's own saves).
    pub fn on_event(&self, event: &CoreEvent) {
        if let CoreEvent::SettingsChanged(settings) = event {
            let settings = AppearanceSettings::from_settings(settings);
            self.change(|m| m.follow(settings));
        }
    }
}
