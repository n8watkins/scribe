//! The Transcribe a file page (Stage 4 of `docs/NATIVE-PHASE3.md`): today's
//! `TranscribeFilePage` (`app/src/views/pages.tsx`), the one card of
//! `FileTranscribeCard` (`app/src/views/Transcribe.tsx`), on the real
//! engine.
//!
//! - `engine`: what the page asks of the engine, the trait and the real one.
//! - `model`: what the page shows, as today's.
//! - `fixtures`: a fixture engine for the proofs; no real file is read.
//! - `show`: the model handed to Slint (`ui/pages/transcribe.slint`) and the
//!   controls wired back.
//!
//! Unlike the settings pages, the window keeps [`TranscribeController`]
//! for as long as the shell runs, not only while the page is open: a
//! transcription takes minutes, and it goes on, and its text is still
//! there, after the user leaves the page or closes the window.
//!
//! Each engine call runs on a thread of its own, holding the controller:
//! a transcription never holds up a Copy or a Save, the clipboard never
//! waits behind a transcription, and nothing runs on the interface thread.
//!
//! The text and the file's path are the user's: neither is ever logged,
//! only the error's code.

pub mod engine;
pub mod fixtures;
pub mod model;
pub mod show;
#[cfg(test)]
mod tests;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use engine::TranscribeEngine;
use model::TranscribeModel;
use scribe_core::error::CommandError;
use slint::winit_030::winit::event::WindowEvent;

type Hook = Arc<dyn Fn() + Send + Sync>;

struct Inner {
    engine: Arc<dyn TranscribeEngine>,
    model: Mutex<TranscribeModel>,
    changed: Mutex<Option<Hook>>,
    /// Calls still running, for [`TranscribeController::wait_idle`].
    running: Mutex<usize>,
    idle: Condvar,
    /// Held while a save writes. A save asked after a new transcription
    /// of the same file writes the same `<file>.txt`; two truncate-then-write
    /// calls at once could leave a longer text's tail under "Saved to".
    saving: Mutex<()>,
    /// Browse's dialog is open: a second click opens no second one.
    picking: AtomicBool,
}

/// A drag of files over the window, as winit reports it on Windows: every
/// file by name as the drag comes in, and again as it is let go. It says no
/// place, so the whole window is the target while the page is open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileDrag {
    Over(PathBuf),
    Left,
    /// The mouse moved in the window, so nothing is held over it.
    MouseMoved,
    Dropped(PathBuf),
}

impl FileDrag {
    /// What a window event says of a drag, if anything. While the button is
    /// held, Windows sends the mouse to the app the files come from, so a
    /// mouse move here says it is up. Either the files were let go a moment
    /// ago, and the drop is still to come, or that app closed, which Windows
    /// does not say, and the sign would stay.
    pub fn of(event: &WindowEvent) -> Option<Self> {
        match event {
            WindowEvent::HoveredFile(path) => Some(Self::Over(path.clone())),
            WindowEvent::DroppedFile(path) => Some(Self::Dropped(path.clone())),
            WindowEvent::HoveredFileCancelled => Some(Self::Left),
            WindowEvent::CursorMoved { .. } => Some(Self::MouseMoved),
            _ => None,
        }
    }
}

/// The page's state and the engine behind it. Clones share one state.
#[derive(Clone)]
pub struct TranscribeController {
    inner: Arc<Inner>,
}

/// See [`TranscribeController::downgrade`].
#[derive(Clone)]
pub struct WeakTranscribe(Weak<Inner>);

impl WeakTranscribe {
    pub fn upgrade(&self) -> Option<TranscribeController> {
        self.0.upgrade().map(|inner| TranscribeController { inner })
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn no_dialog() -> CommandError {
    CommandError::new(
        "open_dialog_failed",
        "The file dialog could not be opened. Try again, or type the path.",
    )
}

impl TranscribeController {
    pub fn new(engine: Arc<dyn TranscribeEngine>) -> Self {
        Self {
            inner: Arc::new(Inner {
                engine,
                model: Mutex::new(TranscribeModel::default()),
                changed: Mutex::new(None),
                running: Mutex::new(0),
                idle: Condvar::new(),
                saving: Mutex::new(()),
                picking: AtomicBool::new(false),
            }),
        }
    }

    /// A handle that does not keep the page's state alive.
    pub fn downgrade(&self) -> WeakTranscribe {
        WeakTranscribe(Arc::downgrade(&self.inner))
    }

    /// Called (on any thread) each time what the page shows changed.
    pub fn on_change(&self, hook: impl Fn() + Send + Sync + 'static) {
        *lock(&self.inner.changed) = Some(Arc::new(hook));
    }

    pub fn model(&self) -> TranscribeModel {
        lock(&self.inner.model).clone()
    }

    fn change<R>(&self, edit: impl FnOnce(&mut TranscribeModel) -> R) -> R {
        let result = edit(&mut lock(&self.inner.model));
        let hook = lock(&self.inner.changed).clone();
        if let Some(hook) = hook {
            hook();
        }
        result
    }

    /// Runs `job` on a thread of its own named `name`. The job holds the
    /// controller, so its answer always reaches the page's state. A job
    /// that panics gets `recover` instead, which answers the page with an
    /// error, so nothing waits on it forever (the controller lives as
    /// long as the shell); either way the call stops counting as running.
    /// False when no thread could be started, so nothing will answer.
    fn spawn(
        &self,
        name: &str,
        job: impl FnOnce(&TranscribeController) + Send + 'static,
        recover: impl FnOnce(&TranscribeController) + Send + 'static,
    ) -> bool {
        *lock(&self.inner.running) += 1;
        let this = self.clone();
        let label = name.to_string();
        let spawned = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let ran = catch_unwind(AssertUnwindSafe(|| job(&this)));
                if ran.is_err() {
                    // The shell's panic hook has already logged the panic,
                    // its words included; this line names the call.
                    log::error!("Transcribe a file: {label} stopped unexpectedly");
                    if catch_unwind(AssertUnwindSafe(|| recover(&this))).is_err() {
                        log::error!("Transcribe a file: {label} could not answer the page");
                    }
                }
                *lock(&this.inner.running) -= 1;
                this.inner.idle.notify_all();
            });
        if let Err(error) = &spawned {
            *lock(&self.inner.running) -= 1;
            self.inner.idle.notify_all();
            log::warn!("Transcribe a file could not start a thread: {error}");
        }
        spawned.is_ok()
    }

    /// Waits until every call asked for so far has answered, at most
    /// `timeout`; true when they all did (tests and proofs).
    pub fn wait_idle(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut running = lock(&self.inner.running);
        while *running > 0 {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            running = self
                .inner
                .idle
                .wait_timeout(running, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        true
    }

    /// The path field changed.
    pub fn edit(&self, path: &str) {
        self.change(|m| m.edit(path));
    }

    /// Browse: the file dialog over the window `parent`; the file chosen
    /// there goes in the field.
    pub fn browse(&self, parent: Option<isize>) {
        let model = self.model();
        if model.busy || self.inner.picking.swap(true, Ordering::SeqCst) {
            return;
        }
        let started = self.spawn(
            "transcribe-browse",
            move |this| {
                let folder = model.folder.as_deref();
                this.browsed(this.inner.engine.pick_file(parent, folder));
            },
            |this| this.browsed(Err(no_dialog())),
        );
        if !started {
            self.browsed(Err(no_dialog()));
        }
    }

    fn browsed(&self, answer: Result<Option<PathBuf>, CommandError>) {
        self.inner.picking.store(false, Ordering::SeqCst);
        if let Err(error) = &answer {
            log::warn!("Transcribe a file could not browse: {}", error.code);
        }
        self.change(|m| m.picked(answer));
    }

    /// A drag of files over the window while the page is open. Files come
    /// one by one, thousands of them perhaps, so the page is drawn again
    /// only when what it shows changed.
    pub fn drag(&self, drag: FileDrag) {
        let changed = match drag {
            FileDrag::Over(path) => lock(&self.inner.model).drag_over(&path),
            FileDrag::Left => lock(&self.inner.model).drag_left(),
            FileDrag::MouseMoved => lock(&self.inner.model).mouse_moved(),
            FileDrag::Dropped(path) => {
                // The rest of a drop of several has no drag left to end.
                let awaited = lock(&self.inner.model).awaits_drop();
                if awaited && let Some(choice) = self.change(TranscribeModel::drop_first) {
                    self.look_at(choice, path);
                }
                false
            }
        };
        if changed {
            self.change(|_| ());
        }
    }

    /// Asks the disk about a dropped file away from the interface thread: a
    /// network drive may take its time.
    fn look_at(&self, choice: u64, path: PathBuf) {
        self.spawn(
            "transcribe-drop",
            move |this| {
                let is_folder = path.is_dir();
                this.change(|m| m.dropped(choice, &path, is_folder));
            },
            |_| (),
        );
    }

    /// Transcribe, or Enter in the field. Does nothing while one runs or
    /// with no path, as today's disabled button.
    pub fn start(&self) {
        let Some(path) = self.change(TranscribeModel::start) else {
            return;
        };
        let after_panic = path.clone();
        self.spawn(
            "transcribe-file",
            move |this| {
                let answer = this.inner.engine.transcribe(&path);
                if let Err(error) = &answer {
                    log::warn!("Transcribe a file failed: {}", error.code);
                }
                this.change(|m| m.finished(path, answer));
            },
            move |this| {
                this.change(|m| {
                    m.finished(
                        after_panic,
                        Err(CommandError::new(
                            "transcribe_failed",
                            "Transcribing the file stopped unexpectedly. Try again.",
                        )),
                    );
                });
            },
        );
    }

    /// Copy: the result onto the clipboard.
    pub fn copy(&self) {
        let Some((generation, text)) = self.model().copy() else {
            return;
        };
        self.spawn(
            "transcribe-copy",
            move |this| {
                let answer = this.inner.engine.copy_text(&text);
                if let Err(error) = &answer {
                    log::warn!("Transcribe a file could not copy: {}", error.code);
                }
                this.change(|m| m.copied(generation, answer));
            },
            move |this| {
                this.change(|m| {
                    m.copied(
                        generation,
                        Err(CommandError::new(
                            "copy_failed",
                            "Copying stopped unexpectedly. Try again.",
                        )),
                    );
                });
            },
        );
    }

    /// Save as .txt next to the file.
    pub fn save(&self) {
        let Some((generation, path, text)) = self.change(TranscribeModel::save) else {
            return;
        };
        self.spawn(
            "transcribe-save",
            move |this| {
                let answer = {
                    let _one_at_a_time = lock(&this.inner.saving);
                    this.inner.engine.save_text(&path, &text)
                };
                if let Err(error) = &answer {
                    log::warn!("Transcribe a file could not save: {}", error.code);
                }
                this.change(|m| m.saved(generation, answer));
            },
            move |this| {
                this.change(|m| {
                    m.saved(
                        generation,
                        Err(CommandError::new(
                            "save_failed",
                            "Saving the text stopped unexpectedly. Try again.",
                        )),
                    );
                });
            },
        );
    }
}
