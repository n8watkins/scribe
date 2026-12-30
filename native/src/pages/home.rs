//! The Home page (Stage 4 of `docs/NATIVE-PHASE3.md`): today's
//! `DashboardView` (`app/src/views/Dashboard.tsx`), the first page of the
//! window: the model banner, four status cards, the setup strip, the stats
//! row, the last transcript (or, while dictating, its live words) and the
//! hotkeys, on the real engine.
//!
//! - `engine`: what the page asks of the engine, the trait and the real one.
//! - `model`: what the page shows and how its actions are kept, as today's.
//! - `fixtures`: a fixture engine for the proofs, with invented text only.
//! - `show`: the model handed to Slint (`ui/pages/home.slint`) and the
//!   controls wired back.
//!
//! [`HomeController`] holds the model. Database reads and saves run on one
//! thread of its own, in order; the microphones, the GPU probe and Insert
//! and Copy (the clipboard, the dictation worker) each run on a thread of
//! their own, so a slow one never holds up the rest, and nothing waits on
//! the interface thread. Everything live (the dictation state, its words,
//! the speech engine's state, counts after a dictation) follows the
//! engine's events ([`HomeController::on_event`]). No event says that a new
//! day began, so the page's own thread compares the date once a minute
//! (`DAY_CHECK`) and reads the numbers again when it changed. A queued job
//! holds the engine, so an action asked for just before the page closes
//! still reaches it; only showing its answer needs the page.
//!
//! The window builds one when Home opens and drops it when the page or the
//! window closes. Dictated text is shown, never logged.

pub mod engine;
pub mod fixtures;
pub mod model;
pub mod show;
#[cfg(test)]
mod tests;

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak, mpsc};
use std::time::{Duration, Instant};

use chrono::NaiveDate;
use scribe_core::{
    app_state::AppStatus, events::CoreEvent, output::OutputAction, settings::AppSettings,
};

use engine::{Fix, HomeEngine, Replacements};
use model::{Busy, HomeModel, error_text};

use crate::pages::history::model::Zone;

/// How long today's window waits after an event before it reads the
/// dashboard again (`scheduleRefresh` in `App.tsx`), so a burst of events
/// reads it once.
pub const DEBOUNCE: Duration = Duration::from_millis(250);

/// How often an open page compares the date with the one its numbers for
/// today were read on. A short wait rather than one until midnight, so a PC
/// that slept, or whose clock or time zone was changed, is noticed too.
const DAY_CHECK: Duration = Duration::from_secs(60);

type Hook = Arc<dyn Fn() + Send + Sync>;
type Job = Box<dyn FnOnce() + Send>;

struct Inner {
    engine: Arc<dyn HomeEngine>,
    model: Mutex<HomeModel>,
    changed: Mutex<Option<Hook>>,
    jobs: Mutex<crate::jobs::Sender<Job>>,
    debounce: Duration,
    /// The one thread that waits out the debounce, and for the next day.
    debouncer: Arc<Debouncer>,
    /// The date the numbers for today were last read on.
    day: Mutex<Option<NaiveDate>>,
    /// Threads of the page's own still running (`wait_idle`).
    running: Arc<(Mutex<usize>, Condvar)>,
    /// What the hotkey list was last read for: the bindings and the Local
    /// AI switch (`useHotkeyHealth`'s dependencies).
    hotkeys_for: Mutex<Option<String>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        // The debouncer's thread ends (it may be the thread dropping this).
        lock(&self.debouncer.state).closed = true;
        self.debouncer.signal.notify_all();
    }
}

/// When the dashboard is read again: each event moves the time on, as
/// today's `scheduleRefresh` clears its timer and sets a new one. One
/// thread per page waits for it, and looks at the date in between.
#[derive(Default)]
struct Debouncer {
    state: Mutex<Due>,
    signal: Condvar,
}

#[derive(Default)]
struct Due {
    at: Option<Instant>,
    /// The time came and the refresh is being asked for (`wait_idle`).
    firing: bool,
    /// The page is gone: the thread ends.
    closed: bool,
}

impl Debouncer {
    /// The thread: waits for the time, then reads the dashboard through
    /// the page, while the page is open; every `day_check` it has the page
    /// look at the date.
    fn run(&self, page: Weak<Inner>, day_check: Duration) {
        let mut due = lock(&self.state);
        let mut next_day_check = Instant::now() + day_check;
        loop {
            if due.closed {
                return;
            }
            let now = Instant::now();
            let refresh = due.at.is_some_and(|at| at <= now);
            if !refresh && now < next_day_check {
                let next = due.at.map_or(next_day_check, |at| at.min(next_day_check));
                due = self
                    .signal
                    .wait_timeout(due, next.saturating_duration_since(now))
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
                continue;
            }
            if refresh {
                due.at = None;
            } else {
                next_day_check = now + day_check;
            }
            due.firing = true;
            drop(due);
            if let Some(inner) = page.upgrade() {
                let page = HomeController { inner };
                if refresh {
                    page.refresh();
                } else {
                    page.follow_day(page.today());
                }
            }
            due = lock(&self.state);
            due.firing = false;
            self.signal.notify_all();
        }
    }

    /// Moves the time to `wait` from now.
    fn push(&self, wait: Duration) {
        lock(&self.state).at = Some(Instant::now() + wait);
        self.signal.notify_all();
    }

    /// Waits until no refresh is waiting or being asked for, or `deadline`.
    fn wait_quiet(&self, deadline: Instant) {
        let mut due = lock(&self.state);
        while (due.at.is_some() || due.firing) && !due.closed && Instant::now() < deadline {
            due = self
                .signal
                .wait_timeout(due, deadline.saturating_duration_since(Instant::now()))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

/// The page's state and the engine behind it. Clones share one state.
#[derive(Clone)]
pub struct HomeController {
    inner: Arc<Inner>,
}

/// See [`HomeController::downgrade`].
#[derive(Clone)]
pub struct WeakHome(Weak<Inner>);

impl WeakHome {
    pub fn upgrade(&self) -> Option<HomeController> {
        self.0.upgrade().map(|inner| HomeController { inner })
    }

    /// Whether this is a handle to `page`.
    pub fn is(&self, page: &HomeController) -> bool {
        std::ptr::eq(self.0.as_ptr(), Arc::as_ptr(&page.inner))
    }

    /// Changes the page's model if the page is still open.
    fn change(&self, edit: impl FnOnce(&mut HomeModel)) {
        if let Some(page) = self.upgrade() {
            page.change(edit);
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs one of the page's jobs so that a panic in it stays in it: the
/// thread goes on, and the page, still open, ends what the job was running
/// and shows the error line with Refresh instead of waiting (or showing
/// nothing) for good. The panic's own words are not logged: they can quote
/// what the job held.
fn contained(what: &str, page: &WeakHome, job: impl FnOnce()) {
    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)).is_err() {
        log::error!("A Home page job ({what}) stopped unexpectedly; the page offers Refresh");
        page.change(HomeModel::job_failed);
    }
}

/// The settings the hotkey list depends on.
fn hotkeys_key(settings: &AppSettings) -> String {
    format!(
        "{}|{}",
        serde_json::to_string(&settings.hotkeys).unwrap_or_default(),
        settings.notes_analysis_enabled
    )
}

impl HomeController {
    pub fn new(engine: Arc<dyn HomeEngine>) -> Self {
        Self::with(engine, Zone::Local, DEBOUNCE)
    }

    /// With a time zone and a debounce of its own (the tests and pictures:
    /// a fixed zone and none).
    pub fn with(engine: Arc<dyn HomeEngine>, zone: Zone, debounce: Duration) -> Self {
        Self::with_day_check(engine, zone, debounce, DAY_CHECK)
    }

    /// [`Self::with`], comparing the date every `day_check` (the tests').
    /// With no debounce there is no thread to do it.
    fn with_day_check(
        engine: Arc<dyn HomeEngine>,
        zone: Zone,
        debounce: Duration,
        day_check: Duration,
    ) -> Self {
        let (send, receive) = crate::jobs::channel::<Job>();
        // The page's one engine thread; it ends when the controller goes.
        // Each job is contained (`contained`), so a panic in one never ends
        // the thread and the jobs after it still run.
        let spawned = crate::jobs::serve("home", receive, |job| job());
        if let Err(error) = spawned {
            log::warn!("The Home page's thread could not start: {error}");
        }
        let inner = Arc::new_cyclic(|page: &Weak<Inner>| {
            let debouncer = Arc::<Debouncer>::default();
            // The page's one debounce thread; it ends when the controller
            // goes. Without it, events read the dashboard at once.
            let debounce = if debounce.is_zero() {
                debounce
            } else {
                let (thread, page) = (debouncer.clone(), page.clone());
                let spawned = std::thread::Builder::new()
                    .name("home-debounce".into())
                    .spawn(move || thread.run(page, day_check));
                match spawned {
                    Ok(_) => debounce,
                    Err(error) => {
                        log::warn!("The Home page's debounce thread could not start: {error}");
                        Duration::ZERO
                    }
                }
            };
            Inner {
                engine,
                model: Mutex::new(HomeModel::new(zone)),
                changed: Mutex::new(None),
                jobs: Mutex::new(send),
                debounce,
                debouncer,
                day: Mutex::new(None),
                running: Arc::default(),
                hotkeys_for: Mutex::new(None),
            }
        });
        Self { inner }
    }

    /// A handle that does not keep the page alive.
    pub fn downgrade(&self) -> WeakHome {
        WeakHome(Arc::downgrade(&self.inner))
    }

    /// Called (on any thread) each time what the page shows changed.
    pub fn on_change(&self, hook: impl Fn() + Send + Sync + 'static) {
        *lock(&self.inner.changed) = Some(Arc::new(hook));
    }

    pub fn model(&self) -> HomeModel {
        lock(&self.inner.model).clone()
    }

    fn change<R>(&self, edit: impl FnOnce(&mut HomeModel) -> R) -> R {
        let (result, hotkeys, gpu) = {
            let mut model = lock(&self.inner.model);
            let result = edit(&mut model);
            let key = model.loaded.then(|| hotkeys_key(&model.settings));
            (result, key, model.wants_gpu())
        };
        let hook = lock(&self.inner.changed).clone();
        if let Some(hook) = hook {
            hook();
        }
        // The hotkey list is read again when what it depends on changed,
        // from wherever the settings came.
        if let Some(key) = hotkeys {
            let mut seen = lock(&self.inner.hotkeys_for);
            if seen.as_deref() != Some(key.as_str()) {
                *seen = Some(key);
                drop(seen);
                self.read_hotkeys();
            }
        }
        if gpu {
            self.probe_gpu();
        }
        result
    }

    /// Runs `job` on the page's engine thread, after what was asked before.
    /// It holds the engine; its answer reaches the page only while it is
    /// open.
    fn queue(&self, job: impl FnOnce(&dyn HomeEngine, &WeakHome) + Send + 'static) {
        let engine = self.inner.engine.clone();
        let page = self.downgrade();
        let sent = lock(&self.inner.jobs).send(Box::new(move || {
            contained("queued", &page, || job(engine.as_ref(), &page));
        }));
        if sent.is_err() {
            log::warn!("The Home page's thread is gone; an action was dropped");
        }
    }

    /// Runs `job` on a thread of its own: a call that can block (the
    /// clipboard, device enumeration, a process, a wait).
    fn aside(&self, name: &str, job: impl FnOnce(&dyn HomeEngine, &WeakHome) + Send + 'static) {
        let engine = self.inner.engine.clone();
        let page = self.downgrade();
        let running = self.inner.running.clone();
        *lock(&running.0) += 1;
        let done = running.clone();
        let what = name.to_string();
        let spawned = crate::jobs::spawn(&format!("home-{name}"), move || {
            contained(&what, &page, || job(engine.as_ref(), &page));
            *lock(&done.0) -= 1;
            done.1.notify_all();
        });
        if let Err(error) = spawned {
            *lock(&running.0) -= 1;
            log::warn!("The Home page could not start its {name} thread: {error}");
        }
    }

    /// Waits until every job and thread asked for so far has run, a refresh
    /// an event asked for included, and what they asked for in turn (tests
    /// and proofs).
    pub fn wait_idle(&self) {
        let deadline = Instant::now() + Duration::from_secs(20);
        for _ in 0..4 {
            self.inner.debouncer.wait_quiet(deadline);
            let (done, wait) = mpsc::channel::<()>();
            self.queue(move |_, _| {
                let _ = done.send(());
            });
            let _ = wait.recv_timeout(deadline.saturating_duration_since(Instant::now()));
            let (count, signal) = &*self.inner.running;
            let mut running = lock(count);
            while *running > 0 && Instant::now() < deadline {
                running = signal
                    .wait_timeout(running, deadline.saturating_duration_since(Instant::now()))
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
            }
        }
    }

    /// The page opened: everything it shows.
    pub fn start(&self) {
        self.read_dashboard();
        self.queue(|engine, page| {
            match engine.engine_status() {
                Ok(status) => page.change(|m| {
                    // An event that came first is newer (`known ?? current`).
                    if m.engine.is_none() {
                        m.engine = Some(status);
                    }
                }),
                Err(error) => log::warn!(
                    "Home could not read the speech engine's state: {}",
                    error.code
                ),
            }
            match engine.replacements() {
                Ok(replacements) => page.change(|m| m.replacements = Some(replacements)),
                // The code only: the message can quote the file.
                Err(error) => log::warn!("Home could not read the replacements: {}", error.code),
            }
        });
    }

    /// Refresh, and what today's `refresh` reads after an action or event:
    /// the dashboard, the microphones and the models.
    pub fn refresh(&self) {
        self.read_dashboard();
    }

    fn read_dashboard(&self) {
        self.refresh_then(|_| ());
    }

    /// [`Self::refresh`], then `then` on the model once the dashboard and
    /// the models are read: an action's answer, which ends its busy state
    /// after the read as today's `finally` does.
    fn refresh_then(&self, then: impl FnOnce(&mut HomeModel) + Send + 'static) {
        self.queue(move |engine, page| {
            // Before the read: one that midnight falls into is made again.
            if let Some(page) = page.upgrade() {
                let today = page.today();
                *lock(&page.inner.day) = Some(today);
            }
            match engine.dashboard() {
                Ok(dashboard) => page.change(|m| m.follow(dashboard)),
                Err(error) => {
                    log::warn!("Home could not read the dashboard: {}", error.code);
                    page.change(|m| m.error = Some(error_text(&error)));
                }
            }
            // Failures keep what was shown (today's `.catch(() => null)`).
            match engine.models() {
                Ok(models) => page.change(|m| m.models = Some(models)),
                Err(error) => log::warn!("Home could not list the models: {}", error.code),
            }
            page.change(then);
        });
        self.aside("microphones", |engine, page| match engine.microphones() {
            Ok(mics) => page.change(|m| m.microphones = Some(mics)),
            // The code only: the message can name a device.
            Err(error) => log::warn!("Home could not list the microphones: {}", error.code),
        });
    }

    /// The date where the page is shown.
    fn today(&self) -> NaiveDate {
        let zone = lock(&self.inner.model).zone;
        zone.today()
    }

    /// It is `today`: the page reads everything again when its numbers are
    /// from another day.
    fn follow_day(&self, today: NaiveDate) {
        {
            let mut day = lock(&self.inner.day);
            // Not read yet, or read today.
            if day.is_none_or(|read| read == today) {
                return;
            }
            // Asked for: not again while the read waits.
            *day = Some(today);
        }
        self.refresh();
    }

    /// Reads the dashboard again once the events stop for a moment.
    fn schedule_refresh(&self) {
        if self.inner.debounce.is_zero() {
            self.refresh();
        } else {
            self.inner.debouncer.push(self.inner.debounce);
        }
    }

    fn read_hotkeys(&self) {
        self.queue(|engine, page| match engine.hotkeys() {
            Ok(health) => page.change(|m| m.hotkeys = health),
            // Left to the Hotkeys page, which reports them in full.
            Err(error) => log::warn!("Home could not read the hotkeys: {}", error.code),
        });
    }

    /// The GPU probe, asked once while the GPU is off (it can start a
    /// process and load a model).
    fn probe_gpu(&self) {
        {
            let mut model = lock(&self.inner.model);
            if model.gpu.is_some() {
                return;
            }
            // Asked: not again while it runs.
            model.gpu = Some(engine::Gpu::default());
        }
        self.aside("gpu", |engine, page| match engine.gpu() {
            Ok(gpu) => page.change(|m| m.gpu = Some(gpu)),
            Err(error) => log::warn!("Home could not probe the graphics cards: {}", error.code),
        });
    }

    /// "Insert into focused app": the last transcript pasted again.
    pub fn paste(&self) {
        if !self.change(|m| m.begin(Busy::Paste)) {
            return;
        }
        self.aside("paste", |engine, page| {
            let answer = engine.paste_last();
            if let Err(error) = &answer {
                log::warn!("Home could not insert the last transcript: {}", error.code);
            }
            if let Some(page) = page.upgrade() {
                page.refresh_then(move |m| m.output(answer));
            }
        });
    }

    /// "Copy to clipboard".
    pub fn copy(&self) {
        if !self.change(|m| m.begin(Busy::Copy)) {
            return;
        }
        self.aside("copy", |engine, page| {
            let answer = engine.copy_last();
            if let Err(error) = &answer {
                log::warn!("Home could not copy the last transcript: {}", error.code);
            }
            if let Some(page) = page.upgrade() {
                page.refresh_then(move |m| m.output(answer));
            }
        });
    }

    /// "Clear".
    pub fn clear(&self) {
        if !self.change(|m| m.begin(Busy::Clear)) {
            return;
        }
        self.queue(|engine, page| {
            let answer = engine.clear_last();
            if let Err(error) = &answer {
                log::warn!("Home could not clear the last transcript: {}", error.code);
            }
            if let Some(page) = page.upgrade() {
                page.refresh_then(move |m| m.cleared(answer));
            }
        });
    }

    /// A one-click fix (a setup cell's "Turn on", "Make this my
    /// microphone").
    pub fn fix(&self, fix: Fix) {
        let Some(save) = self.change(|m| m.fix(fix)) else {
            return;
        };
        self.queue(move |engine, page| {
            let answer = engine.fix(&save.fix);
            if let Err(error) = &answer {
                log::warn!("Could not save {}: {}", save.fix.describe(), error.code);
            }
            let turned_on = save.fix == Fix::StatsOn && answer.is_ok();
            page.change(|m| m.saved(save, answer));
            // The days there are, those in the history included.
            if turned_on && let Some(page) = page.upgrade() {
                page.refresh();
            }
        });
    }

    /// "Make this my microphone": the microphone in use becomes the saved
    /// one.
    pub fn keep_microphone(&self) {
        if let Some(id) = self.model().fallback_microphone() {
            self.fix(Fix::Microphone(id));
        }
    }

    /// A setup cell's fix, by the cell's key.
    pub fn fix_cell(&self, key: &str) {
        let fix = self
            .model()
            .cells()
            .into_iter()
            .find(|c| c.key == key)
            .and_then(|c| c.fix)
            .map(|(_, fix)| fix);
        if let Some(fix) = fix {
            self.fix(fix);
        }
    }

    /// The engine's events while the page is open, from any thread. Each
    /// is what today's window listens for.
    pub fn on_event(&self, event: &CoreEvent) {
        match event {
            CoreEvent::AppState(snapshot) => {
                let status: AppStatus = snapshot.status.clone();
                self.change(|m| m.status_changed(status));
                self.schedule_refresh();
            }
            CoreEvent::SettingsChanged(settings) => {
                let settings = settings.clone();
                self.change(|m| m.settings_changed(settings));
            }
            CoreEvent::RecordingStarted(_) => self.change(|m| m.live = None),
            CoreEvent::PartialTranscript(partial) => {
                let live = (!partial.finalized).then(|| partial.text.clone());
                self.change(|m| m.live = live);
            }
            CoreEvent::EngineStatus(status) => {
                let status = status.clone();
                self.change(|m| m.engine = Some(status));
            }
            // Copy audio says nothing about where the text went, which is
            // what the Last transcript card's badge tells.
            CoreEvent::OutputCompleted(result) if result.action != OutputAction::CopyAudio => {
                let result = result.clone();
                self.change(|m| m.last_output = Some(result));
                self.schedule_refresh();
            }
            CoreEvent::ReplacementsChanged(info) => {
                let replacements = Replacements {
                    rows: info.rows.len(),
                    skipped: info.skipped_lines.len(),
                };
                self.change(|m| m.replacements = Some(replacements));
            }
            CoreEvent::RecordingStopped(_)
            | CoreEvent::RecordingError(_)
            | CoreEvent::DictationTranscribed(_)
            | CoreEvent::ModelDownloadProgress(_)
            | CoreEvent::DictationSaveFailed(_)
            | CoreEvent::DictationEmpty(_)
            | CoreEvent::MicrophoneOff(_)
            | CoreEvent::OutputFailed(_) => self.schedule_refresh(),
            _ => {}
        }
    }
}
