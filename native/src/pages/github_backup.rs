//! The GitHub backup page (Stage 4 of `docs/NATIVE-PHASE3.md`): today's
//! `GitHubBackupPage` (`app/src/views/pages.tsx`), `SyncView part="github"`
//! (`views/Sync.tsx`): the "Connection" card (sign in with GitHub's device
//! flow, or disconnect), "What to back up" (the repository, the two backup
//! switches and "Sync now") and "Backup status", on the real engine.
//!
//! - `engine`: what the page asks of the engine, the trait and the real one,
//!   which calls the same `scribe_core` functions today's commands call.
//! - `model`: what the page shows, in today's words and rules.
//! - `fixtures`: a fixture engine for the proofs and tests; it never reaches
//!   GitHub or the system's credential store.
//! - `show`: the model handed to Slint (`ui/pages/github_backup.slint`) and
//!   its controls wired back.
//!
//! [`GitHubBackupController`] holds the model and runs the settings and the
//! reads on one job thread of its own, in order. The GitHub work (a sign-in,
//! which waits minutes for the user; a disconnect; a backup) runs on a thread
//! of its own each, so it never holds up a save, and is tracked by
//! [`Network`], which the window keeps while the page is closed: leaving the
//! page does not stop a sign-in or a backup, and coming back shows it still
//! running (the code to enter, "Syncing…"). A queued job holds the engine;
//! only the page's model is held weakly. The window builds a controller when
//! the page opens and drops it when the page or the window closes.
//!
//! No token is ever in the page: the engine stores it in the system's
//! credential store. The sign-in's device code lives in [`Network`] only
//! while the sign-in runs, and is never shown or logged.

pub mod engine;
pub mod fixtures;
pub mod model;
pub mod show;
#[cfg(test)]
mod tests;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak, mpsc};
use std::time::{Duration, Instant};

use scribe_core::error::CommandError;
use scribe_core::events::CoreEvent;

use crate::shutdown::QuitWait;

use engine::{BackupSettings, GitHubBackupEngine, SignIn};
use model::{CANCELED, GitHubBackupModel, STOPPED, Save, ShownSignIn, error_text, synced_text};

type Hook = Arc<dyn Fn() + Send + Sync>;
type Job = Box<dyn FnOnce() + Send>;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Default)]
struct NetState {
    /// A sign-in, a disconnect or a backup is running.
    busy: bool,
    /// The sign-in waiting for the user.
    sign_in: Option<SignIn>,
    /// The engine that issued it, to cancel it when the page closes or the
    /// app quits (`Network::detach`).
    sign_in_engine: Option<Arc<dyn GitHubBackupEngine>>,
    /// Bumped by every new action and by Cancel: an answer for an older
    /// one is ignored (today's `connectEpoch`).
    epoch: u64,
    /// GitHub threads still running, and settings saves queued and not yet
    /// run, by [`Work`].
    running: [usize; Work::ALL.len()],
    /// How many sign-ins wait for the user to authorize (a canceled poll
    /// can still be ending while a new sign-in waits).
    waiting_user: usize,
}

impl NetState {
    /// The work still busy, for tests and proofs ([`Network::wait_settled`]):
    /// a sign-in waiting for the user is not.
    fn working(&self) -> Vec<Work> {
        Work::ALL
            .into_iter()
            .filter(|work| {
                let running = self.running[*work as usize];
                match work {
                    Work::SignIn => running > self.waiting_user,
                    Work::Disconnect | Work::Sync | Work::Save => running > 0,
                }
            })
            .collect()
    }

    /// The work a quit waits for: what writes the database or the
    /// credential store (a disconnect, a backup, a queued settings save).
    /// Never a sign-in: before the user authorizes it only asks GitHub for
    /// a code and opens the browser, and after it only reads; the quit
    /// cancels it instead ([`Network::detach`]).
    fn holding_quit(&self) -> Vec<Work> {
        [Work::Disconnect, Work::Sync, Work::Save]
            .into_iter()
            .filter(|work| self.running[*work as usize] > 0)
            .collect()
    }
}

/// What the page's GitHub work does: a thread of its own each, but a
/// settings save, which queues on the page's job thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Work {
    SignIn,
    Disconnect,
    Sync,
    Save,
}

impl Work {
    const ALL: [Work; 4] = [Work::SignIn, Work::Disconnect, Work::Sync, Work::Save];

    /// Its thread's name.
    fn thread(self) -> &'static str {
        match self {
            Work::SignIn => "github-sign-in",
            Work::Disconnect => "github-disconnect",
            Work::Sync => "github-sync",
            Work::Save => "github-backup",
        }
    }

    /// What the log calls it: the kind only, never an account, a
    /// repository or a code.
    fn words(self) -> &'static str {
        match self {
            Work::SignIn => "a GitHub sign-in",
            Work::Disconnect => "a GitHub disconnect",
            Work::Sync => "a GitHub backup",
            Work::Save => "a GitHub backup setting being saved",
        }
    }
}

/// A settings save queued on the page's job thread, counted until it has
/// run, or was dropped without running (no job thread), so the quit waits
/// for a switch flipped just before it.
struct Saving(Arc<Network>);

impl Saving {
    fn new(network: &Arc<Network>) -> Self {
        lock(&network.state).running[Work::Save as usize] += 1;
        Self(network.clone())
    }
}

impl Drop for Saving {
    fn drop(&mut self) {
        lock(&self.0.state).running[Work::Save as usize] -= 1;
        self.0.settled.notify_all();
    }
}

/// The page's GitHub work, kept by the window while the page is closed.
#[derive(Default)]
pub struct Network {
    state: Mutex<NetState>,
    settled: Condvar,
    /// The open page, told of each change and of each answer.
    page: Mutex<Weak<Inner>>,
}

impl Network {
    pub fn new() -> Arc<Self> {
        Arc::default()
    }

    /// The page closed, or the app is quitting (the window drops its pages
    /// on both): no page is told of answers until one opens again, and a
    /// sign-in still waiting for the user is canceled, so the engine stops
    /// polling GitHub and stores nothing. `Core::shutdown` does not cancel
    /// device flows, so nothing else would.
    pub fn detach(&self) {
        *lock(&self.page) = Weak::new();
        self.cancel_waiting_sign_in();
    }

    /// Cancels the sign-in waiting for the user, if there is one.
    fn cancel_waiting_sign_in(&self) {
        let waiting = {
            let mut state = lock(&self.state);
            match (state.sign_in.take(), state.sign_in_engine.take()) {
                (Some(sign_in), Some(engine)) => {
                    state.epoch += 1;
                    state.busy = false;
                    Some((sign_in, engine))
                }
                _ => None,
            }
        };
        if let Some((sign_in, engine)) = waiting {
            engine.cancel_sign_in(&sign_in);
        }
    }

    /// A sign-in is waiting for the user.
    pub fn signing_in(&self) -> bool {
        lock(&self.state).sign_in.is_some()
    }

    /// Something is running.
    pub fn busy(&self) -> bool {
        lock(&self.state).busy
    }

    fn page(&self) -> Option<GitHubBackupController> {
        lock(&self.page)
            .upgrade()
            .map(|inner| GitHubBackupController { inner })
    }

    /// Tells the open page, if any, that what it shows changed.
    fn redraw(&self) {
        if let Some(page) = self.page() {
            page.change(|_| ());
        }
    }

    /// Changes the open page's model, if a page is open.
    fn to_page(&self, edit: impl FnOnce(&mut GitHubBackupModel)) {
        if let Some(page) = self.page() {
            page.change(edit);
        }
    }

    /// Starts an action, unless one is running: its epoch.
    fn begin(&self) -> Option<u64> {
        let mut state = lock(&self.state);
        if state.busy {
            return None;
        }
        state.busy = true;
        state.epoch += 1;
        Some(state.epoch)
    }

    fn current(&self, epoch: u64) -> bool {
        lock(&self.state).epoch == epoch
    }

    /// Ends the action of `epoch`, if it is still the current one and has
    /// not ended yet.
    fn end(&self, epoch: u64) -> bool {
        let mut state = lock(&self.state);
        if state.epoch != epoch || !state.busy {
            return false;
        }
        state.busy = false;
        state.sign_in = None;
        state.sign_in_engine = None;
        true
    }

    /// Runs `work`, the action of `epoch`, on a thread of its own. However
    /// it ends (an answer, a panic, or no thread at all), the action ends
    /// with it: "busy" never stays on.
    fn spawn(self: &Arc<Self>, kind: Work, epoch: u64, work: impl FnOnce() + Send + 'static) {
        struct Done {
            network: Arc<Network>,
            epoch: u64,
            kind: Work,
        }
        impl Drop for Done {
            fn drop(&mut self) {
                // Only if `work` ended without ending its action (it panicked).
                if self.network.end(self.epoch) {
                    self.network.redraw();
                }
                lock(&self.network.state).running[self.kind as usize] -= 1;
                self.network.settled.notify_all();
            }
        }
        lock(&self.state).running[kind as usize] += 1;
        let done = Done {
            network: self.clone(),
            epoch,
            kind,
        };
        let name = kind.thread();
        let network = self.clone();
        let spawned = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let _done = done;
                // A panic stays in the work: the action ends and the page
                // says there is nothing to show. The panic's own words are
                // not logged: they can quote what the work held.
                if catch_unwind(AssertUnwindSafe(work)).is_err() {
                    log::error!("The GitHub backup page's {name} work stopped unexpectedly");
                    if network.end(epoch) {
                        network.to_page(|m| {
                            m.error = Some(crate::friendly_error::NOTHING_TO_SHOW.into())
                        });
                    }
                }
            });
        if let Err(error) = spawned {
            // The closure, and the guard in it, are dropped with the error.
            log::warn!("The GitHub backup page's {name} thread could not start: {error}");
        }
    }

    fn set_waiting_user(&self, on: bool) {
        {
            let mut state = lock(&self.state);
            if on {
                state.waiting_user += 1;
            } else {
                state.waiting_user = state.waiting_user.saturating_sub(1);
            }
        }
        self.settled.notify_all();
    }

    /// Waits until no GitHub thread is working (those waiting for the user
    /// to authorize count as settled), for 20 seconds at most (tests,
    /// proofs).
    pub fn wait_settled(&self) {
        if !self
            .settle_by(Instant::now() + Duration::from_secs(20), NetState::working)
            .is_empty()
        {
            log::warn!("The GitHub backup page's work did not settle");
        }
    }

    /// Waits until `busy` names no work, or until `deadline`: the work
    /// still running then, by kind.
    fn settle_by(&self, deadline: Instant, busy: fn(&NetState) -> Vec<Work>) -> Vec<Work> {
        let mut state = lock(&self.state);
        loop {
            let working = busy(&state);
            let left = deadline.saturating_duration_since(Instant::now());
            if working.is_empty() || left.is_zero() {
                return working;
            }
            state = self
                .settled
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

/// The shell is quitting: a sign-in waiting for the user is canceled
/// (`Network::detach`; `Core::shutdown` does not cancel device flows; the
/// canceled poll stores nothing) and never waited for, at any step: before
/// the user authorizes it writes nothing (it asks GitHub for a code and
/// opens the browser, which the host refuses once the shell is quitting,
/// `NativeHost::open_url`), and after it only reads. A disconnect, a backup
/// or a queued settings save is waited for, until `deadline`: each holds
/// the engine and writes its database or the credential store. Only the
/// quit waits: closing the page or the window to the tray never does, and
/// a backup goes on there.
impl QuitWait for Network {
    fn wait_until(&self, deadline: Instant) -> Vec<&'static str> {
        self.detach();
        self.settle_by(deadline, NetState::holding_quit)
            .into_iter()
            .map(Work::words)
            .collect()
    }
}

/// A sign-in's thread waiting for the user, counted while it lives (also
/// when the wait panics).
struct Waiting<'a>(&'a Network);

impl<'a> Waiting<'a> {
    fn new(network: &'a Network) -> Self {
        network.set_waiting_user(true);
        Self(network)
    }
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.set_waiting_user(false);
    }
}

struct Inner {
    engine: Arc<dyn GitHubBackupEngine>,
    network: Arc<Network>,
    model: Mutex<GitHubBackupModel>,
    changed: Mutex<Option<Hook>>,
    jobs: Mutex<mpsc::Sender<Job>>,
}

/// The page's state and the engine behind it. Clones share one state.
#[derive(Clone)]
pub struct GitHubBackupController {
    inner: Arc<Inner>,
}

/// See [`GitHubBackupController::downgrade`].
#[derive(Clone)]
pub struct WeakGitHubBackup(Weak<Inner>);

impl WeakGitHubBackup {
    pub fn upgrade(&self) -> Option<GitHubBackupController> {
        self.0
            .upgrade()
            .map(|inner| GitHubBackupController { inner })
    }
}

/// What a job reaches: the engine and the network, held, so that a job
/// asked for before the page closed still runs; and the page, if it is
/// still open, to show the answer.
struct Task {
    engine: Arc<dyn GitHubBackupEngine>,
    page: Weak<Inner>,
}

impl Task {
    /// Changes the page's model, if the page is still open.
    fn change<R>(&self, edit: impl FnOnce(&mut GitHubBackupModel) -> R) -> Option<R> {
        let inner = self.page.upgrade()?;
        Some(GitHubBackupController { inner }.change(edit))
    }

    /// Reads the stored settings and shows them, unless a settings event
    /// came meanwhile (it is newer: `pages::settings_sync`), a save runs, or
    /// the page closed.
    fn reload(&self) -> Result<(), CommandError> {
        let Some(asked) = self.page.upgrade().map(|inner| lock(&inner.model).heard()) else {
            return Ok(());
        };
        let settings = self.engine.settings()?;
        self.change(|m| m.loaded(settings, asked));
        Ok(())
    }

    /// [`Self::reload`], with a refusal on the page's save error line (with
    /// Refresh), as today's view shows it.
    fn refresh(&self) {
        if let Err(error) = self.reload() {
            log::warn!("GitHub backup could not read the settings: {}", error.code);
            self.change(|m| m.save_error = Some(error_text(&error)));
        }
    }
}

/// Runs one of the page's jobs so that a panic in it stays in it: the job
/// thread goes on, and the page, still open, ends what the job was running
/// and shows the error line with Refresh instead of waiting for good. The
/// panic's own words are not logged: they can quote what the job held.
fn contained(what: &str, page: &Weak<Inner>, job: impl FnOnce()) {
    if catch_unwind(AssertUnwindSafe(job)).is_err() {
        log::error!(
            "A GitHub backup page job ({what}) stopped unexpectedly; the page offers Refresh"
        );
        if let Some(inner) = page.upgrade() {
            GitHubBackupController { inner }.change(GitHubBackupModel::job_failed);
        }
    }
}

impl GitHubBackupController {
    /// A page with a network of its own (tests).
    pub fn new(engine: Arc<dyn GitHubBackupEngine>) -> Self {
        Self::with_network(engine, Network::new())
    }

    /// A page on `network`, which the window keeps between openings.
    pub fn with_network(engine: Arc<dyn GitHubBackupEngine>, network: Arc<Network>) -> Self {
        let (send, receive) = mpsc::channel::<Job>();
        // The page's job thread. It runs what is queued, also after the
        // page closed, and ends when nothing more can be asked.
        let spawned = std::thread::Builder::new()
            .name("github-backup".into())
            .spawn(move || {
                for job in receive {
                    job();
                }
            });
        if let Err(error) = spawned {
            log::warn!("The GitHub backup page's thread could not start: {error}");
        }
        let controller = Self {
            inner: Arc::new(Inner {
                engine,
                network: network.clone(),
                model: Mutex::new(GitHubBackupModel::default()),
                changed: Mutex::new(None),
                jobs: Mutex::new(send),
            }),
        };
        *lock(&network.page) = Arc::downgrade(&controller.inner);
        controller
    }

    /// Shows times in `zone` (a fixed one for tests and pictures) instead of
    /// the system's.
    pub fn set_zone(&self, zone: Option<chrono::FixedOffset>) {
        self.change(|m| m.zone = zone);
    }

    /// A handle that does not keep the page alive.
    pub fn downgrade(&self) -> WeakGitHubBackup {
        WeakGitHubBackup(Arc::downgrade(&self.inner))
    }

    /// Called (on any thread) each time what the page shows changed.
    pub fn on_change(&self, hook: impl Fn() + Send + Sync + 'static) {
        *lock(&self.inner.changed) = Some(Arc::new(hook));
    }

    /// What the page shows, with the GitHub work in progress laid over it.
    pub fn model(&self) -> GitHubBackupModel {
        let mut model = lock(&self.inner.model).clone();
        let state = lock(&self.inner.network.state);
        model.busy = state.busy;
        model.sign_in = state.sign_in.as_ref().map(|s| ShownSignIn {
            user_code: s.user_code.clone(),
            verification_uri: s.verification_uri.clone(),
        });
        model
    }

    fn change<R>(&self, edit: impl FnOnce(&mut GitHubBackupModel) -> R) -> R {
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
        let sent = lock(&self.inner.jobs).send(Box::new(move || {
            let page = task.page.clone();
            contained("queued", &page, || job(&task));
        }));
        if sent.is_err() {
            log::warn!("The GitHub backup page's thread is gone; an action was dropped");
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

    /// Waits until the job thread and the GitHub work are idle; a sign-in
    /// waiting for the user counts as idle (tests and proofs).
    pub fn wait_idle(&self) {
        self.wait_jobs();
        self.inner.network.wait_settled();
        self.wait_jobs();
    }

    /// The page opened, or Refresh: the stored settings, the connection and
    /// the last backup attempt, as today's view reads them when it mounts.
    pub fn start(&self) {
        self.refresh();
        self.run(|task| {
            let connection = task.engine.connection();
            let activity = task.engine.activity();
            task.change(|m| {
                match connection {
                    Ok(c) => m.connection = Some(c),
                    Err(error) => {
                        log::warn!(
                            "GitHub backup could not read the connection: {}",
                            error.code
                        );
                        m.error = Some(error_text(&error));
                    }
                }
                match activity {
                    Ok(a) => m.activity = a,
                    Err(error) => {
                        log::warn!(
                            "GitHub backup could not read the last attempt: {}",
                            error.code
                        );
                        m.error = Some(error_text(&error));
                    }
                }
            });
        });
    }

    /// Refresh (the save error line's): the stored settings again, unless an
    /// event came meanwhile (`pages::settings_sync`). The error line stays,
    /// as today's does.
    pub fn refresh(&self) {
        self.run(|task| task.refresh());
    }

    fn save(&self, save: Option<Save>) {
        let Some(save) = save else {
            // Nothing to save; the control shows the model again.
            self.change(|_| ());
            return;
        };
        // Counted until it has run, also after the page closed: the quit
        // waits for it (`QuitWait for Network`).
        let saving = Saving::new(&self.inner.network);
        self.run(move |task| {
            let _saving = saving;
            let answer = task.engine.set(&save.patch);
            if let Err(error) = &answer {
                let keys: Vec<&str> = save.patch.0.iter().map(|(key, _)| *key).collect();
                log::warn!("Could not change {}. {}", keys.join(", "), error.code);
            }
            // A read dropped while the save ran, and the save refused with
            // no event since: read again, or the page keeps its defaults.
            let again = task.change(|m| {
                m.saved(save, answer);
                m.read_again()
            });
            if again == Some(true) {
                task.refresh();
            }
        });
    }

    /// The repository field lost the focus with `draft` in it.
    pub fn repo_left(&self, draft: &str) {
        let save = self.change(|m| m.repo_left(draft));
        self.save(save);
    }

    /// "Back up notes" flipped.
    pub fn set_notes(&self, on: bool) {
        let save = self.change(|m| m.flip("githubSyncEnabled", on));
        self.save(save);
    }

    /// "Back up all transcripts" flipped.
    pub fn set_all_transcripts(&self, on: bool) {
        let save = self.change(|m| m.flip("githubSyncAllTranscripts", on));
        self.save(save);
    }

    /// "Connect GitHub": the code to enter, then the wait for the user,
    /// then the stored settings and the connection again.
    pub fn connect(&self) {
        let network = self.inner.network.clone();
        let Some(epoch) = network.begin() else {
            return;
        };
        let asked = self.change(|m| {
            m.action_started();
            m.heard()
        });
        let engine = self.inner.engine.clone();
        let net = network.clone();
        network.spawn(Work::SignIn, epoch, move || {
            let finished = match engine.start_sign_in() {
                Ok(sign_in) => {
                    {
                        let mut state = lock(&net.state);
                        if state.epoch != epoch {
                            // Canceled while the code was asked for.
                            drop(state);
                            engine.cancel_sign_in(&sign_in);
                            return;
                        }
                        state.sign_in = Some(sign_in.clone());
                        state.sign_in_engine = Some(engine.clone());
                    }
                    // The page closed while the code was asked for: nobody
                    // is there to enter it.
                    if lock(&net.page).upgrade().is_none() {
                        net.cancel_waiting_sign_in();
                        return;
                    }
                    net.redraw();
                    let _waiting = Waiting::new(&net);
                    engine.finish_sign_in(&sign_in)
                }
                Err(error) => Err(error),
            };
            // Cancel, or a newer attempt, already answered. But if the token
            // was stored all the same (GitHub gave it as the cancel came),
            // the page must not go on saying "Not connected": it shows the
            // connection the engine has.
            let stale = |engine: &Arc<dyn GitHubBackupEngine>, net: &Arc<Network>| {
                let connection = engine.connection();
                net.to_page(|m| match connection {
                    Ok(c) => m.connection = Some(c),
                    Err(error) => m.error = Some(error_text(&error)),
                });
            };
            if !net.current(epoch) {
                if finished.is_ok() {
                    stale(&engine, &net);
                }
                return;
            }
            let connection = match &finished {
                Ok(_) => Some(engine.connection()),
                Err(_) => None,
            };
            if !net.end(epoch) {
                if finished.is_ok() {
                    stale(&engine, &net);
                }
                return;
            }
            net.to_page(|m| {
                match finished {
                    Ok(settings) => m.loaded(settings, asked),
                    Err(error) => {
                        log::warn!("GitHub sign-in did not finish: {}", error.code);
                        m.error = Some(error_text(&error));
                    }
                }
                match connection {
                    Some(Ok(c)) => m.connection = Some(c),
                    Some(Err(error)) => m.error = Some(error_text(&error)),
                    None => {}
                }
            });
        });
    }

    /// Cancel, while a sign-in waits for the user: the page lets go at once
    /// and the engine stops polling and stores nothing. The engine is told
    /// here, on the calling thread (a lock and a flag), not queued behind
    /// the page's jobs: a poll answered in between must not store a token
    /// after the page said "canceled".
    pub fn cancel_sign_in(&self) {
        let network = &self.inner.network;
        let sign_in = {
            let mut state = lock(&network.state);
            let Some(sign_in) = state.sign_in.take() else {
                return;
            };
            state.sign_in_engine = None;
            state.epoch += 1;
            state.busy = false;
            sign_in
        };
        self.inner.engine.cancel_sign_in(&sign_in);
        self.change(|m| m.notice = Some(CANCELED.into()));
    }

    /// This controller is the one the window shows (a page reopened since
    /// has a controller of its own).
    pub fn is_current(&self) -> bool {
        Weak::ptr_eq(
            &lock(&self.inner.network.page),
            &Arc::downgrade(&self.inner),
        )
    }

    /// "Disconnect": the token cleared and the backup settings reset.
    pub fn disconnect(&self) {
        let network = self.inner.network.clone();
        let Some(epoch) = network.begin() else {
            return;
        };
        let asked = self.change(|m| {
            m.action_started();
            m.heard()
        });
        let engine = self.inner.engine.clone();
        let net = network.clone();
        network.spawn(Work::Disconnect, epoch, move || {
            let result = engine.disconnect();
            let connection = result.is_ok().then(|| engine.connection());
            if !net.end(epoch) {
                return;
            }
            net.to_page(|m| {
                match result {
                    Ok(settings) => {
                        m.loaded(settings, asked);
                        m.activity = None;
                    }
                    Err(error) => {
                        log::warn!("GitHub disconnect failed: {}", error.code);
                        m.error = Some(error_text(&error));
                    }
                }
                match connection {
                    Some(Ok(c)) => m.connection = Some(c),
                    Some(Err(error)) => m.error = Some(error_text(&error)),
                    None => {}
                }
            });
        });
    }

    /// "Sync now": the report, or the error and the connection again (a
    /// revoked token was cleared); the last attempt is read again either way.
    pub fn sync_now(&self) {
        if !self.model().can_sync() {
            return;
        }
        let network = self.inner.network.clone();
        let Some(epoch) = network.begin() else {
            return;
        };
        self.change(|m| m.action_started());
        let engine = self.inner.engine.clone();
        let net = network.clone();
        network.spawn(Work::Sync, epoch, move || {
            let result = engine.sync_now();
            let connection = result.is_err().then(|| engine.connection());
            let activity = engine.activity();
            if !net.end(epoch) {
                return;
            }
            net.to_page(|m| {
                match result {
                    // Turned off while it ran.
                    Ok(report) if report.stopped => m.notice = Some(STOPPED.into()),
                    Ok(report) => {
                        m.notice = Some(synced_text(report.synced_notes, report.files_written))
                    }
                    Err(error) => {
                        log::warn!("GitHub backup failed: {}", error.code);
                        m.error = Some(error_text(&error));
                    }
                }
                // As today's `reloadStatus`: a connection that cannot be
                // read is shown too.
                match connection {
                    Some(Ok(c)) => m.connection = Some(c),
                    Some(Err(error)) => m.error = Some(error_text(&error)),
                    None => {}
                }
                match activity {
                    Ok(a) => m.activity = a,
                    Err(error) => m.error = Some(error_text(&error)),
                }
            });
        });
    }

    /// The engine's events while the page is open: the stored settings
    /// changed (a sign-in finished, another window, a save elsewhere).
    pub fn on_event(&self, event: &CoreEvent) {
        if let CoreEvent::SettingsChanged(settings) = event {
            let settings = BackupSettings::from_settings(settings);
            self.change(|m| m.follow(settings));
        }
    }
}
