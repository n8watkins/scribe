//! The Your data page (Stage 4 of `docs/NATIVE-PHASE3.md`): today's
//! `YourDataPage` (`app/src/views/pages.tsx`), `DataPrivacyView`
//! (`views/DataPrivacy.tsx`) with the export and restore cards of
//! `SyncView part="files"` (`views/Sync.tsx`), on the real engine.
//!
//! - `engine`: what the page asks of the engine, the trait and the real one.
//! - `model`: what the page shows, in today's words and rules.
//! - `fixtures`: a fixture engine for the proofs; nothing real is read,
//!   opened or deleted.
//! - `show`: the model handed to Slint (`ui/pages/your_data.slint`) and its
//!   controls wired back, with the frame's danger dialog for the deletes.
//!
//! [`YourDataController`] holds the model and runs every engine call off
//! the interface thread: one job thread, in order, for the settings, the
//! folders and the deletes; a thread of its own for the sizes, which reads
//! whole folders and so must not hold up a save; and one for each file
//! dialog (export, choose a backup), as today's `on_dialog_thread` does, so
//! an open dialog never holds up a save or a clear. The window
//! builds one when the page opens and drops it when the page or the window
//! closes; what was already asked of the engine still reaches it then (a
//! queued job holds the engine, and only the page's model weakly).

pub mod engine;
pub mod fixtures;
pub mod model;
pub mod show;
#[cfg(test)]
mod tests;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use chrono::Utc;
use scribe_core::{error::CommandError, events::CoreEvent};

use engine::{
    Change, DataSettings, ExportFormat, ExportScope, Folder, OlderEntries, PastWindow,
    YourDataEngine,
};
use model::{Save, Shorter, YourDataModel, error_text, report_text};

use crate::pages::history::outstanding::Outstanding;

type Hook = Arc<dyn Fn() + Send + Sync>;
type Job = Box<dyn FnOnce() + Send>;

/// The read of the sizes, one at a time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Measuring {
    #[default]
    Idle,
    Running,
    /// Something was deleted since it began: its answer is old, and it
    /// reads once more.
    Again,
}

struct Inner {
    engine: Arc<dyn YourDataEngine>,
    model: Mutex<YourDataModel>,
    changed: Mutex<Option<Hook>>,
    jobs: Mutex<mpsc::Sender<Job>>,
    /// The threads of the file dialogs and of the sizes, each until it is
    /// waited for.
    others: Mutex<Vec<JoinHandle<()>>>,
    measuring: Mutex<Measuring>,
    /// The deletes asked for and not done yet, which a quit waits for.
    deletes: Outstanding,
}

/// The page's state and the engine behind it. Clones share one state.
#[derive(Clone)]
pub struct YourDataController {
    inner: Arc<Inner>,
}

/// See [`YourDataController::downgrade`].
#[derive(Clone)]
pub struct WeakYourData(Weak<Inner>);

impl WeakYourData {
    pub fn upgrade(&self) -> Option<YourDataController> {
        self.0.upgrade().map(|inner| YourDataController { inner })
    }
}

/// What a job reaches: the engine, held, so that a job asked for before
/// the page closed still runs; and the page, if it is still open, to show
/// the answer.
struct Task {
    engine: Arc<dyn YourDataEngine>,
    page: Weak<Inner>,
}

impl Task {
    /// Changes what the page shows, if it is still open.
    fn change<R>(&self, edit: impl FnOnce(&mut YourDataModel) -> R) -> Option<R> {
        self.page
            .upgrade()
            .map(|inner| YourDataController { inner }.change(edit))
    }

    /// Reads the settings and shows them, or the error line when they
    /// cannot be read (Refresh, and the read made again after a refused
    /// save).
    fn refresh(&self) {
        if let Err(error) = self.reload() {
            log::warn!("Your data could not read the settings: {}", error.message);
            self.change(|m| m.error = Some(error_text(&error)));
        }
    }

    /// Reads how much space everything takes, on its own thread (the page
    /// opened, Refresh, and after anything that deletes or adds).
    fn measure(&self) {
        if let Some(inner) = self.page.upgrade() {
            YourDataController { inner }.measure();
        }
    }

    /// Reads whether the backup from before the native switch is kept, and
    /// shows it (the page opened, and after anything that removes it).
    fn read_backup(&self) {
        let backup = self.engine.switch_backup();
        self.change(|m| m.switch_backup = backup);
    }

    /// Deletes the usage stats: what to say when that failed.
    fn delete_usage_stats(&self) -> Option<String> {
        let error = self.engine.delete_usage_stats().err()?;
        log::warn!("Could not delete the usage stats. {}", error.message);
        let why = error_text(&error);
        Some(format!("The usage stats could not be deleted. {why}"))
    }

    /// Stores the change and shows the answer.
    fn save(&self, save: Save) {
        self.saved(save, self.engine.set(save.change));
    }

    /// Shows what became of `save`, and what it changed besides.
    fn saved(&self, save: Save, answer: Result<DataSettings, CommandError>) {
        self.answer(save, answer);
        // History off, or a shorter window, can remove the backup.
        self.read_backup();
    }

    /// Shows what became of `save`.
    fn answer(&self, save: Save, answer: Result<DataSettings, CommandError>) {
        if let Err(error) = &answer {
            log::warn!("Could not change {}. {}", save.change.key(), error.message);
        }
        let again = self.change(|m| {
            m.saved(save, answer);
            m.read_again()
        });
        if again == Some(true) {
            self.refresh();
        }
    }

    /// Reads the stored settings and shows them, unless a settings event
    /// came meanwhile (it is newer: `pages::settings_sync`) or the page
    /// closed.
    fn reload(&self) -> Result<(), CommandError> {
        let Some(asked) = self.page.upgrade().map(|inner| lock(&inner.model).heard()) else {
            return Ok(());
        };
        let settings = self.engine.settings()?;
        self.change(|m| m.loaded(settings, asked));
        Ok(())
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl YourDataController {
    pub fn new(engine: Arc<dyn YourDataEngine>) -> Self {
        Self::keeping(engine, Outstanding::default())
    }

    /// The page with the window's `deletes`, which every opening shares.
    pub fn keeping(engine: Arc<dyn YourDataEngine>, deletes: Outstanding) -> Self {
        let (send, receive) = mpsc::channel::<Job>();
        // The page's job thread. It runs what is queued, also after the
        // page closed, and ends when nothing more can be asked.
        let spawned = std::thread::Builder::new()
            .name("your-data".into())
            .spawn(move || {
                for job in receive {
                    job();
                }
            });
        if let Err(error) = spawned {
            log::warn!("The Your data page's thread could not start: {error}");
        }
        Self {
            inner: Arc::new(Inner {
                engine,
                model: Mutex::new(YourDataModel::default()),
                changed: Mutex::new(None),
                jobs: Mutex::new(send),
                others: Mutex::new(Vec::new()),
                measuring: Mutex::default(),
                deletes,
            }),
        }
    }

    /// A handle that does not keep the page alive.
    pub fn downgrade(&self) -> WeakYourData {
        WeakYourData(Arc::downgrade(&self.inner))
    }

    /// Called (on any thread) each time what the page shows changed.
    pub fn on_change(&self, hook: impl Fn() + Send + Sync + 'static) {
        *lock(&self.inner.changed) = Some(Arc::new(hook));
    }

    pub fn model(&self) -> YourDataModel {
        lock(&self.inner.model).clone()
    }

    fn change<R>(&self, edit: impl FnOnce(&mut YourDataModel) -> R) -> R {
        let result = edit(&mut lock(&self.inner.model));
        let hook = lock(&self.inner.changed).clone();
        if let Some(hook) = hook {
            hook();
        }
        result
    }

    fn task(&self) -> Task {
        Task {
            engine: self.inner.engine.clone(),
            page: Arc::downgrade(&self.inner),
        }
    }

    /// Runs `job` on the page's job thread, after what was asked before.
    fn run(&self, job: impl FnOnce(&Task) + Send + 'static) {
        let task = self.task();
        let sent = lock(&self.inner.jobs).send(Box::new(move || job(&task)));
        if sent.is_err() {
            log::warn!("The Your data page's thread is gone; an action was dropped");
        }
    }

    /// [`Self::run`] for a delete the user asked for: a quit waits for it.
    /// `job` answers what to say when it failed; with the page closed
    /// meanwhile, the one open by then is told ([`Outstanding::settled`]).
    fn run_delete(&self, job: impl FnOnce(&Task) -> Option<String> + Send + 'static) {
        let deletes = self.inner.deletes.clone();
        let running = deletes.begin("a delete on Your data");
        self.run(move |task| {
            let _running = running;
            let error = job(task);
            if task.page.upgrade().is_none() {
                deletes.settled(error);
            }
        });
    }

    /// A delete that an earlier opening asked for ended: what the page
    /// shows is read again, and a failure shown. False when this page
    /// cannot say it.
    fn settled(&self, error: Option<String>) -> bool {
        let task = self.task();
        let deletes = self.inner.deletes.clone();
        let show: Job = Box::new(move || {
            if task.page.upgrade().is_none() {
                // Closed before its turn: the next opening is told.
                return deletes.settled(error);
            }
            task.refresh();
            task.read_backup();
            task.measure();
            if error.is_some() {
                task.change(|m| m.data_error = error);
            }
        });
        lock(&self.inner.jobs).send(show).is_ok()
    }

    /// Runs `job`, which shows a file dialog, on a thread of its own.
    fn run_dialog(&self, job: impl FnOnce(&Task) + Send + 'static) {
        let task = self.task();
        match std::thread::Builder::new()
            .name("your-data-dialog".into())
            .spawn(move || job(&task))
        {
            Ok(handle) => self.keep(handle),
            Err(error) => log::warn!("The Your data page's dialog could not start: {error}"),
        }
    }

    /// Keeps a thread to wait for, and lets go of those that ended.
    fn keep(&self, handle: JoinHandle<()>) {
        let mut others = lock(&self.inner.others);
        others.retain(|other| !other.is_finished());
        others.push(handle);
    }

    /// See [`Task::measure`]. Asked for while a read runs, that read is made
    /// again: its answer may be from before a delete.
    fn measure(&self) {
        let mut measuring = lock(&self.inner.measuring);
        if *measuring != Measuring::Idle {
            *measuring = Measuring::Again;
            return;
        }
        let engine = self.inner.engine.clone();
        let page = self.downgrade();
        let spawned = std::thread::Builder::new()
            .name("your-data-sizes".into())
            .spawn(move || {
                loop {
                    let sizes = engine.sizes();
                    let Some(page) = page.upgrade() else {
                        return;
                    };
                    let mut measuring = lock(&page.inner.measuring);
                    if *measuring == Measuring::Again {
                        *measuring = Measuring::Running;
                        continue;
                    }
                    *measuring = Measuring::Idle;
                    if let Err(error) = &sizes {
                        log::warn!(
                            "Could not measure the space Scribe takes. {}",
                            error.message
                        );
                    }
                    // Still under the lock: a later read's answer comes after.
                    page.change(|m| m.sized(sizes));
                    return;
                }
            });
        match spawned {
            Ok(handle) => {
                *measuring = Measuring::Running;
                self.keep(handle);
            }
            Err(error) => log::warn!("The Your data page's sizes could not start: {error}"),
        }
    }

    /// Waits until every job queued so far has run (tests and proofs).
    pub fn wait_jobs(&self) {
        let (done, wait) = mpsc::channel::<()>();
        self.run(move |_| {
            let _ = done.send(());
        });
        let _ = wait.recv_timeout(Duration::from_secs(20));
    }

    /// Waits until every job queued so far has run, every file dialog asked
    /// for has closed and the sizes are read (tests and proofs).
    pub fn wait_idle(&self) {
        self.wait_jobs();
        loop {
            let open: Vec<JoinHandle<()>> = lock(&self.inner.others).drain(..).collect();
            if open.is_empty() {
                break;
            }
            for handle in open {
                let _ = handle.join();
            }
        }
        self.wait_jobs();
    }

    /// The page opened: the stored settings, and the sizes.
    pub fn start(&self) {
        let (weak, deletes) = (self.downgrade(), self.inner.deletes.clone());
        self.run(move |_| {
            // A delete that ends from here on is heard, after these reads;
            // one that ended before is in them, or left its failure.
            deletes.opened(move |error| weak.upgrade().is_some_and(|page| page.settled(error)));
        });
        self.refresh();
        let deletes = self.inner.deletes.clone();
        self.run(move |task| {
            task.read_backup();
            if let Some(error) = deletes.take_left() {
                task.change(|m| m.data_error = Some(error));
            }
        });
    }

    /// "Remove now" on the backup from before the native switch, once its
    /// dialog was confirmed: `done` runs on the job thread when it is over
    /// (also when the page closed meanwhile); a failure goes to the card's
    /// error line.
    pub fn remove_backup(&self, done: impl FnOnce() + Send + 'static) {
        let started = self.change(|m| {
            if m.removing_backup || m.switch_backup.is_none() {
                return false;
            }
            m.removing_backup = true;
            m.data_error = None;
            true
        });
        if !started {
            done();
            return;
        }
        self.run_delete(move |task| {
            let result = task.engine.remove_switch_backup();
            if let Err(error) = &result {
                log::warn!(
                    "Could not remove the backup from before the update. {}",
                    error.message
                );
            }
            // The engine's own message already says what was not removed.
            let error = result.err().map(|error| error_text(&error));
            task.change(|m| {
                m.removing_backup = false;
                if error.is_some() {
                    m.data_error = error.clone();
                }
            });
            task.read_backup();
            task.measure();
            done();
            error
        });
    }

    /// Refresh (either error line's): the stored settings and the sizes
    /// again. Today's `refresh` reloads all the window's data; this page
    /// shows only these from it. The error lines stay, as today's do.
    pub fn refresh(&self) {
        self.run(|task| {
            task.refresh();
            task.measure();
        });
    }

    /// The user changed a setting. A shorter window that would delete
    /// something is not stored yet: the page asks first
    /// ([`Self::take_shorter`]), and [`Self::set_confirmed`] stores it.
    pub fn set(&self, change: Change) {
        let (shortens, save) = self.change(|m| (m.shortens(change), m.change(change)));
        let Some(save) = save else {
            // Nothing to save; the control shows the model again.
            self.change(|_| ());
            return;
        };
        self.run(move |task| {
            if !shortens {
                return task.save(save);
            }
            match task.engine.past_window(change) {
                Ok(past) if past == PastWindow::default() => task.save(save),
                Ok(past) => {
                    let again = task.change(|m| {
                        m.ask_first(save, past);
                        m.read_again()
                    });
                    if again == Some(true) {
                        task.refresh();
                    }
                }
                // What it deletes is not known, so nothing is.
                Err(error) => task.answer(save, Err(error)),
            }
        });
    }

    /// The shorter window waiting for its dialog, once.
    pub fn take_shorter(&self) -> Option<Shorter> {
        lock(&self.inner.model).shorter.take()
    }

    /// The user agreed to what the shorter window deletes: it is stored.
    /// `done` runs on the job thread when it is over (also when the page
    /// closed meanwhile); a refusal goes to the page's error line.
    pub fn set_confirmed(&self, change: Change, done: impl FnOnce() + Send + 'static) {
        let Some(save) = self.change(|m| m.change(change)) else {
            done();
            return;
        };
        self.run_delete(move |task| {
            let answer = task.engine.set(save.change);
            let error = answer.as_ref().err().map(|error| {
                let why = error_text(error);
                format!("The shorter time could not be saved. {why}")
            });
            task.saved(save, answer);
            task.measure();
            if error.is_some() {
                task.change(|m| m.error = error.clone());
            }
            done();
            error
        });
    }

    /// A folder's open button.
    pub fn open(&self, folder: Folder) {
        self.change(|m| m.data_error = None);
        self.run(move |task| {
            if let Err(error) = task.engine.open(folder) {
                log::warn!(
                    "Could not open the {} folder. {}",
                    folder.key(),
                    error.message
                );
                task.change(|m| m.data_error = Some(error_text(&error)));
            }
        });
    }

    /// "Last transcript" (`clearLastTranscript`): a failure goes to the
    /// window's error line.
    pub fn clear_last(&self) {
        let started = self.change(|m| {
            if m.clearing_last {
                return false;
            }
            m.clearing_last = true;
            m.error = None;
            true
        });
        if !started {
            return;
        }
        self.run_delete(|task| {
            let result = task.engine.clear_last_transcript();
            if let Err(error) = &result {
                log::warn!("Could not clear the last transcript. {}", error.message);
            }
            let error = result.err().map(|error| {
                let why = error_text(&error);
                format!("The last transcript could not be cleared. {why}")
            });
            task.change(|m| {
                m.clearing_last = false;
                if error.is_some() {
                    m.error = error.clone();
                }
            });
            task.read_backup();
            task.measure();
            error
        });
    }

    /// "Delete all audio" in the dialog: as [`Self::clear_history`], for the
    /// recordings alone.
    pub fn delete_audio(&self, done: impl FnOnce(bool) + Send + 'static) {
        let confirmed = Utc::now();
        self.change(|m| {
            m.deleting_audio = true;
            m.data_error = None;
        });
        self.run_delete(move |task| {
            let result = task.engine.delete_audio(confirmed);
            if let Err(error) = &result {
                log::warn!("Could not delete the audio. {}", error.message);
            }
            let ok = result.is_ok();
            let error = result.err().map(|error| {
                let why = error_text(&error);
                format!("The audio could not be deleted. {why}")
            });
            task.change(|m| {
                m.deleting_audio = false;
                if error.is_some() {
                    m.data_error = error.clone();
                }
            });
            task.read_backup();
            task.measure();
            done(ok);
            error
        });
    }

    /// "Delete usage stats" in the dialog: as [`Self::clear_history`].
    pub fn delete_usage_stats(&self, done: impl FnOnce(bool) + Send + 'static) {
        self.change(|m| {
            m.deleting_stats = true;
            m.data_error = None;
        });
        self.run_delete(move |task| {
            let error = task.delete_usage_stats();
            task.change(|m| {
                m.deleting_stats = false;
                if error.is_some() {
                    m.data_error = error.clone();
                }
            });
            task.measure();
            done(error.is_none());
            error
        });
    }

    /// "Clear history" in the dialog, and the usage stats once that worked
    /// when they were chosen too (`stats_too`): `done` runs on the job
    /// thread with whether it worked, also when the page closed meanwhile; a
    /// failure stays on the card's error line. It can wait behind the page's
    /// other work; what is dictated meanwhile stays.
    pub fn clear_history(&self, stats_too: bool, done: impl FnOnce(bool) + Send + 'static) {
        let confirmed = Utc::now();
        self.change(|m| {
            m.clearing_history = true;
            m.data_error = None;
        });
        self.run_delete(move |task| {
            let result = task.engine.clear_history(confirmed);
            if let Err(error) = &result {
                log::warn!("Could not clear the history. {}", error.message);
            }
            let cleared = result.is_ok();
            let error = match result {
                Ok(()) if stats_too => task.delete_usage_stats(),
                Ok(()) => None,
                Err(error) => {
                    let why = error_text(&error);
                    Some(format!(
                        "The transcript history could not be cleared. {why}"
                    ))
                }
            };
            let ok = error.is_none();
            task.change(|m| {
                m.clearing_history = false;
                if error.is_some() {
                    m.data_error = error.clone();
                }
            });
            if cleared {
                // Today's `actions.refresh()` after the clear, for what this
                // page shows of it: the settings.
                let _ = task.reload();
            }
            // Clearing the history removes the backup from before the
            // native switch, which holds it too.
            task.read_backup();
            task.measure();
            done(ok);
            error
        });
    }

    pub fn set_export_format(&self, format: ExportFormat) {
        self.change(|m| m.export_format = format);
    }

    pub fn set_export_scope(&self, scope: ExportScope) {
        self.change(|m| m.export_scope = scope);
    }

    /// "Export…": the save dialog, then "Exported to <path>"; a cancelled
    /// dialog says nothing.
    pub fn export(&self) {
        let asked = self.change(|m| {
            if m.exporting {
                return None;
            }
            m.exporting = true;
            m.sync_started();
            Some((m.export_scope, m.export_format))
        });
        let Some((scope, format)) = asked else {
            return;
        };
        self.run_dialog(move |task| {
            let result = task.engine.export(scope, format);
            task.change(|m| {
                m.exporting = false;
                match result {
                    Ok(Some(path)) => m.notice = Some(format!("Exported to {path}")),
                    Ok(None) => {}
                    Err(error) => {
                        log::warn!("Could not export. {}", error.message);
                        m.sync_error = Some(error_text(&error));
                    }
                }
            });
        });
    }

    /// "Choose backup…": the open dialog, then the restore dialog with what
    /// the backup holds.
    pub fn choose_backup(&self) {
        let started = self.change(|m| {
            if m.importing {
                return false;
            }
            m.importing = true;
            m.sync_started();
            true
        });
        if !started {
            return;
        }
        self.run_dialog(|task| {
            let result = task.engine.preview_import();
            task.change(|m| {
                m.importing = false;
                match result {
                    Ok(Some(preview)) => {
                        m.preview = Some(preview);
                        m.replace = false;
                        m.keep_older = true;
                    }
                    Ok(None) => {}
                    Err(error) => {
                        log::warn!("Could not read the backup. {}", error.message);
                        m.sync_error = Some(error_text(&error));
                    }
                }
            });
        });
    }

    /// "Replace existing transcript data" in the restore dialog.
    pub fn set_replace(&self, on: bool) {
        self.change(|m| {
            if !m.importing {
                m.replace = on;
            }
        });
    }

    /// "Keep dictations forever" in the restore dialog.
    pub fn set_keep_older(&self, on: bool) {
        self.change(|m| {
            if !m.importing {
                m.keep_older = on;
            }
        });
    }

    /// Cancel, Escape or a click beside the restore dialog.
    pub fn cancel_restore(&self) {
        self.change(|m| {
            if !m.importing {
                m.preview = None;
                m.replace = false;
            }
        });
    }

    /// "Restore" (or "Restore and replace"): the dialog shows "Working…"
    /// until done; it closes with the report, or stays with the error.
    pub fn restore(&self) {
        let asked = self.change(|m| {
            if m.importing {
                return None;
            }
            let preview = m.preview.clone()?;
            m.importing = true;
            m.sync_started();
            let older = if m.keep_older {
                OlderEntries::KeepForever
            } else {
                OlderEntries::FollowWindow
            };
            Some((preview.file, m.replace, older))
        });
        let Some((file, replace, older)) = asked else {
            return;
        };
        self.run(move |task| {
            let result = task
                .engine
                .restore(&file.path, replace, &file.fingerprint, older);
            // Today's `actions.refresh()` after a restore, for what this
            // page shows of it: the settings.
            if result.is_ok() {
                let _ = task.reload();
                task.measure();
            }
            task.change(|m| {
                m.importing = false;
                match result {
                    Ok(report) => {
                        m.notice = Some(report_text(&report));
                        m.preview = None;
                        m.replace = false;
                    }
                    Err(error) => {
                        log::warn!("Could not restore the backup. {}", error.message);
                        m.sync_error = Some(error_text(&error));
                    }
                }
            });
        });
    }

    /// The engine's events while the page is open: the stored settings
    /// changed (another window, a retention change elsewhere).
    pub fn on_event(&self, event: &CoreEvent) {
        if let CoreEvent::SettingsChanged(settings) = event {
            let settings = DataSettings::from_settings(settings);
            self.change(|m| m.follow(settings));
        }
    }
}
