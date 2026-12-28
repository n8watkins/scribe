//! The Models and language page (Stage 4 of `docs/NATIVE-PHASE3.md`):
//! today's `ModelsAndLanguagePage` (`app/src/views/pages.tsx`), the
//! "Models" card and the "Browse models" catalog (`ModelsView`,
//! `views/Models.tsx`) over the "Language" card (`LanguageSettings`,
//! `views/Settings.tsx`) beside the "GPU acceleration" card (`GpuSettings`,
//! `views/Audio.tsx`), on the real engine.
//!
//! - `engine`: what the page asks of the engine, the trait and the real one.
//! - `model`: what the page shows, its words, and how a change is saved.
//! - `fixtures`: a fixture engine for the proofs; no network, no real models.
//! - `show`: the model handed to Slint (`ui/pages/models.slint`) and the
//!   controls wired back.
//!
//! [`ModelsController`] holds the model. Reading the settings and the list
//! and saving a setting run on one thread of its own, in order. Everything
//! that can take long runs on a thread of its own, so it never holds up
//! that thread or the interface: a download (for its whole transfer), a
//! retry, a cancel, a selection (which hashes the model file), a delete (a
//! large file), opening the models folder or a license link, and the GPU
//! probe. Each such thread holds the engine, not the page: a download goes
//! on when the page or the window closes, and its progress reaches the page
//! that is open when it arrives (the engine's events, `window.rs`); only
//! showing a command's answer needs the page that asked.

pub mod engine;
pub mod fixtures;
pub mod model;
pub mod show;
#[cfg(test)]
mod tests;

use std::sync::{
    Arc, Mutex, MutexGuard, PoisonError, Weak,
    atomic::{AtomicU64, Ordering},
    mpsc,
};
use std::time::Duration;

use scribe_core::{app_state::AppStatus, error::CommandError, events::CoreEvent};

use crate::friendly_error::friendly_message;
use engine::{Change, ModelsEngine, ModelsSettings};
use model::{Filter, ListRead, ModelsModel, Save};

/// Logs a failed engine command by its name and error code. Never the
/// error's message: a model command's can carry the models folder's path.
fn log_failed(command: &str, error: &CommandError) {
    log::warn!("Models and language: {command} failed ({})", error.code);
}

/// Runs `job`; a panic in it is logged and stops only that job, so the
/// page's thread goes on with the next one and a command's own thread
/// still lets the page know it ended.
fn contained<R>(what: &str, job: impl FnOnce() -> R) -> Option<R> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)) {
        Ok(result) => Some(result),
        Err(_) => {
            log::error!("A Models and language page job ({what}) panicked; the page goes on");
            None
        }
    }
}

/// An engine call, with a panic in it turned into a refusal, so the page
/// shows that it ended (a row stops waiting, a save rolls back).
fn call<T>(what: &str, job: impl FnOnce() -> Result<T, CommandError>) -> Result<T, CommandError> {
    contained(what, job).unwrap_or_else(|| {
        Err(CommandError::new(
            "internal_error",
            crate::friendly_error::NOTHING_TO_SHOW,
        ))
    })
}

type Hook = Arc<dyn Fn() + Send + Sync>;
type Job = Box<dyn FnOnce() + Send>;
type Shown = Box<dyn FnOnce(&ModelsController) + Send>;

/// The one way the page reads the list. The reads run on several threads
/// (the page's own, each command's) and their answers can arrive in any
/// order, so each is numbered just before it starts, and the page never
/// shows an older one over a newer ([`ModelsModel::listed`]).
#[derive(Default)]
struct ListReads(AtomicU64);

impl ListReads {
    fn read(&self, engine: &dyn ModelsEngine) -> ListRead {
        let number = self.0.fetch_add(1, Ordering::SeqCst) + 1;
        let answer = call("list_models", || engine.models());
        if let Err(error) = &answer {
            log_failed("list_models", error);
        }
        ListRead { number, answer }
    }
}

struct Inner {
    engine: Arc<dyn ModelsEngine>,
    model: Mutex<ModelsModel>,
    changed: Mutex<Option<Hook>>,
    jobs: Mutex<crate::jobs::Sender<Job>>,
    reads: Arc<ListReads>,
}

/// The page's state and the engine behind it. Clones share one state.
#[derive(Clone)]
pub struct ModelsController {
    inner: Arc<Inner>,
}

/// See [`ModelsController::downgrade`].
#[derive(Clone)]
pub struct WeakModels(Weak<Inner>);

impl WeakModels {
    pub fn upgrade(&self) -> Option<ModelsController> {
        self.0.upgrade().map(|inner| ModelsController { inner })
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A dictation records, stops or transcribes: a model picked now applies
/// from the next one (today's `dictating`, `App.tsx`).
pub fn is_dictating(status: &str) -> bool {
    matches!(status, "Recording" | "Stopping" | "Transcribing")
}

impl ModelsController {
    /// The page on `engine`; `dictating` is the dictation's state as the
    /// page opens (the engine's `AppState` events move it after).
    pub fn new(engine: Arc<dyn ModelsEngine>, dictating: bool) -> Self {
        let (send, receive) = crate::jobs::channel::<Job>();
        // The page's one engine thread; it ends when the controller goes.
        let spawned = crate::jobs::serve("models", receive, |job| {
            contained("a queued job", job);
        });
        if let Err(error) = spawned {
            log::warn!("The Models and language page's thread could not start: {error}");
        }
        let mut model = ModelsModel::default();
        model.dictating = dictating;
        Self {
            inner: Arc::new(Inner {
                engine,
                model: Mutex::new(model),
                changed: Mutex::new(None),
                jobs: Mutex::new(send),
                reads: Arc::default(),
            }),
        }
    }

    /// A handle that does not keep the page alive.
    pub fn downgrade(&self) -> WeakModels {
        WeakModels(Arc::downgrade(&self.inner))
    }

    /// Called (on any thread) each time what the page shows changed.
    pub fn on_change(&self, hook: impl Fn() + Send + Sync + 'static) {
        *lock(&self.inner.changed) = Some(Arc::new(hook));
    }

    pub fn model(&self) -> ModelsModel {
        lock(&self.inner.model).clone()
    }

    fn change_model<R>(&self, edit: impl FnOnce(&mut ModelsModel) -> R) -> R {
        let result = edit(&mut lock(&self.inner.model));
        let hook = lock(&self.inner.changed).clone();
        if let Some(hook) = hook {
            hook();
        }
        result
    }

    /// Runs `job` on the page's engine thread, after what was asked before.
    /// The job holds the engine, so a save reaches it even when the page
    /// closes before its turn; only showing its answer needs the page.
    fn run(&self, job: impl FnOnce(&dyn ModelsEngine) -> Shown + Send + 'static) {
        let engine = self.inner.engine.clone();
        let weak = Arc::downgrade(&self.inner);
        let sent = lock(&self.inner.jobs).send(Box::new(move || {
            let show = job(engine.as_ref());
            if let Some(inner) = weak.upgrade() {
                show(&ModelsController { inner });
            }
        }));
        if sent.is_err() {
            log::warn!("The Models and language page's thread is gone; an action was dropped");
        }
    }

    /// Runs `job` on a thread of its own: a call that can take long (a
    /// download, hashing or deleting a model file, a process launch, the
    /// GPU probe). It holds the engine, so it finishes when the page or the
    /// window closes first.
    fn spawn(&self, name: &str, job: impl FnOnce(&dyn ModelsEngine) -> Shown + Send + 'static) {
        let engine = self.inner.engine.clone();
        let weak = Arc::downgrade(&self.inner);
        let spawned = crate::jobs::spawn(&format!("models-{name}"), move || {
            contained("a command's thread", move || {
                let show = job(engine.as_ref());
                if let Some(inner) = weak.upgrade() {
                    show(&ModelsController { inner });
                }
            });
        });
        if let Err(error) = spawned {
            log::warn!("The Models and language page could not start its {name} thread: {error}");
        }
    }

    /// Waits until every job asked of the page's own thread so far has run
    /// (tests and proofs). The commands on threads of their own are not
    /// waited for.
    pub fn wait_idle(&self) {
        let (done, wait) = mpsc::channel::<()>();
        self.run(move |_| {
            let _ = done.send(());
            Box::new(|_| ())
        });
        let _ = wait.recv_timeout(Duration::from_secs(20));
    }

    /// The page opened: the settings, the models, the speech engine's
    /// status, and the GPU probe (which runs on its own thread).
    pub fn start(&self) {
        self.read_settings();
        self.refresh();
        self.run(|engine| {
            let status = call("get_engine_status", || engine.engine_status());
            Box::new(move |this| {
                // An event may have come first; it is newer.
                if let Ok(status) = status {
                    this.change_model(|m| {
                        if m.engine.is_none() {
                            m.engine = Some(status);
                        }
                    });
                }
            })
        });
        self.probe_gpu();
    }

    /// The stored settings are read. An event heard since the read was
    /// asked for is newer, and a running save's answer comes next
    /// (`pages::settings_sync`).
    fn read_settings(&self) {
        let asked = lock(&self.inner.model).heard();
        self.run(move |engine| {
            let settings = call("get_settings", || engine.settings());
            Box::new(move |this| match settings {
                Ok(settings) => {
                    if this.change_model(|m| m.loaded(settings, asked)) {
                        this.refresh();
                    }
                }
                Err(error) => {
                    log_failed("get_settings", &error);
                    this.change_model(|m| m.save_error = Some(friendly_message(&error)));
                }
            })
        });
    }

    /// The models are read again (`loadModels`; the Refresh buttons).
    pub fn refresh(&self) {
        self.change_model(ModelsModel::loading);
        let reads = self.inner.reads.clone();
        self.run(move |engine| {
            let models = reads.read(engine);
            Box::new(move |this| this.change_model(|m| m.listed(models)))
        });
    }

    fn probe_gpu(&self) {
        self.change_model(|m| m.gpu.probing = true);
        self.spawn("gpu", |engine| {
            // A probe that panicked shows as not probed.
            let probe = contained("probe_gpu_devices", || engine.probe_gpu());
            Box::new(move |this| {
                this.change_model(|m| {
                    m.gpu.probing = false;
                    m.gpu.probe = probe;
                })
            })
        });
    }

    /// A model command for `id` (`runModelAction`), on its own thread: the
    /// row waits, then the list is read again and the answer shown.
    fn command(
        &self,
        id: &str,
        name: &str,
        action: impl FnOnce(&dyn ModelsEngine) -> Result<(), CommandError> + Send + 'static,
    ) {
        self.change_model(|m| m.begin(id));
        let id = id.to_string();
        let what = name.to_string();
        let reads = self.inner.reads.clone();
        self.spawn(name, move |engine| {
            let answer = call(&what, || action(engine));
            if let Err(error) = &answer
                && !model::is_cancelled(error)
            {
                log_failed(&what, error);
            }
            // The list is read again whatever the answer, so a download
            // that failed or was cancelled shows its row as it now is.
            let models = reads.read(engine);
            Box::new(move |this| {
                this.change_model(|m| {
                    m.ended(&id, answer);
                    m.listed(models);
                })
            })
        });
    }

    /// Download was clicked.
    pub fn download(&self, id: &str) {
        let model = id.to_string();
        self.command(id, "download_model", move |e| {
            e.download(&model).map(|_| ())
        });
    }

    /// Retry was clicked on a failed download.
    pub fn retry(&self, id: &str) {
        let model = id.to_string();
        self.command(id, "retry_model_download", move |e| {
            e.retry(&model).map(|_| ())
        });
    }

    /// Cancel was clicked on a running download.
    pub fn cancel(&self, id: &str) {
        let model = id.to_string();
        self.command(id, "cancel_model_download", move |e| e.cancel(&model));
    }

    /// A downloaded model's radio was chosen.
    pub fn select(&self, id: &str) {
        let model = self.model();
        let Some(info) = model.model(id) else {
            return;
        };
        let row_waits = model.busy.as_deref() == Some(id);
        if row_waits || model.is_selected(info) || !model::is_downloaded(model.status_of(info)) {
            return;
        }
        let chosen = id.to_string();
        self.command(id, "select_model", move |e| e.select(&chosen).map(|_| ()));
    }

    /// The delete dialog's confirm: deletes the model on a thread of its
    /// own (a model file can be gigabytes), shows the answer, then runs
    /// `done` (closes the dialog), whatever the answer and even when the
    /// page closed meanwhile.
    pub fn delete(&self, id: &str, done: impl FnOnce() + Send + 'static) {
        self.change_model(|m| m.begin(id));
        let model = id.to_string();
        let engine = self.inner.engine.clone();
        let reads = self.inner.reads.clone();
        let weak = Arc::downgrade(&self.inner);
        let spawned = crate::jobs::spawn("models-delete", move || {
            let answer = call("delete_model", || engine.delete(&model).map(|_| ()));
            if let Err(error) = &answer {
                log_failed("delete_model", error);
            }
            let models = reads.read(engine.as_ref());
            if let Some(inner) = weak.upgrade() {
                contained("showing a delete", || {
                    ModelsController { inner }.change_model(|m| {
                        m.ended(&model, answer);
                        m.listed(models);
                    })
                });
            }
            done();
        });
        if let Err(error) = spawned {
            log::warn!("The Models and language page could not start its delete thread: {error}");
        }
    }

    /// The suggestion's "Download and switch" or "Switch to Small English":
    /// the suggestion goes for good, the model downloads when it is not on
    /// this device yet, then becomes the one in use.
    pub fn accept_suggestion(&self) {
        let model = self.model();
        let Some(suggestion) = model.view().suggestion else {
            return;
        };
        if !suggestion.enabled {
            return;
        }
        self.dismiss_suggestion();
        let target = suggestion.to_id.clone();
        let downloaded = model
            .model(&target)
            .is_some_and(|m| model::is_downloaded(model.status_of(m)));
        let id = target.clone();
        self.command(&target, "download_model, select_model", move |e| {
            if !downloaded {
                e.download(&id)?;
            }
            e.select(&id).map(|_| ())
        });
    }

    /// The suggestion's "Keep ..." (and the first step of accepting it).
    pub fn dismiss_suggestion(&self) {
        self.set(Change::DismissSuggestion);
    }

    /// "Open models folder": the file manager starts on a thread of its own.
    pub fn open_folder(&self) {
        self.spawn("folder", |engine| {
            let answer = call("open_models_folder", || engine.open_folder());
            Box::new(move |this| {
                if let Err(error) = answer {
                    log_failed("open_models_folder", &error);
                    this.change_model(|m| m.error = Some(friendly_message(&error)));
                }
            })
        });
    }

    /// A model's license link (Parakeet's credit).
    pub fn open_license(&self, id: &str) {
        let model = self.model();
        let Some(url) = model
            .model(id)
            .and_then(|m| m.credit)
            .map(|c| c.license_url)
        else {
            return;
        };
        self.spawn("link", move |engine| {
            if let Err(error) = call("open_link", || engine.open_link(url)) {
                log_failed("open_link", &error);
            }
            Box::new(|_| ())
        });
    }

    /// "Browse models" was clicked.
    pub fn toggle_catalog(&self) {
        self.change_model(ModelsModel::toggle_catalog);
    }

    /// The catalog's "Show" filter changed.
    pub fn filter(&self, filter: Filter) {
        self.change_model(|m| m.filter = filter);
    }

    /// A setting's control changed: shown at once, saved on the page's
    /// thread; a refused save rolls it back and says why.
    pub fn set(&self, change: Change) {
        let save = self.change_model(|m| m.change(change));
        if let Some(save) = save {
            self.save(save);
        }
    }

    fn save(&self, save: Save) {
        self.run(move |engine| {
            let what = format!("patch_settings ({})", save.change.describe());
            let answer = call(&what, || engine.change(&save.change));
            if let Err(error) = &answer {
                log_failed(&what, error);
            }
            Box::new(move |this| {
                let saved = this.change_model(|m| m.saved(save, answer));
                // A dismissal that waited for this save runs next.
                if let Some(next) = saved.next {
                    this.save(next);
                }
                if saved.read_again {
                    this.read_settings();
                }
                if saved.moved {
                    this.refresh();
                }
            })
        });
    }

    /// The engine's events while the page is open.
    pub fn on_event(&self, event: &CoreEvent) {
        match event {
            CoreEvent::ModelDownloadProgress(progress) => {
                let ended = self.change_model(|m| m.progressed(progress.clone()));
                if ended {
                    self.refresh();
                }
            }
            CoreEvent::SettingsChanged(settings) => {
                let moved =
                    self.change_model(|m| m.follow(ModelsSettings::from_settings(settings)));
                if moved {
                    self.refresh();
                }
            }
            CoreEvent::EngineStatus(status) => {
                let status = status.clone();
                self.change_model(|m| m.engine = Some(status));
            }
            CoreEvent::AppState(snapshot) => {
                let dictating = matches!(
                    snapshot.status,
                    AppStatus::Recording | AppStatus::Stopping | AppStatus::Transcribing
                );
                if self.model().dictating != dictating {
                    self.change_model(|m| m.dictating = dictating);
                }
            }
            _ => {}
        }
    }
}
