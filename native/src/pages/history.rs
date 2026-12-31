//! The History page (Stage 4 of `docs/NATIVE-PHASE3.md`, the pathfinder):
//! today's `HistoryPage` (`app/src/views/pages.tsx`) with its two tabs and
//! `HistoryView` (`views/History.tsx`) on the real engine.
//!
//! - `engine`: what the page asks of the engine, the trait and the real one.
//! - `model`: what the page shows, decided as today's view decides it.
//! - `kind`: a dictation made a note, and a note a dictation.
//! - `words`, `fix`: a word clicked in an entry, and the box that fixes it.
//! - `player`: clip playback.
//! - `fixtures`: invented transcripts and a fixture engine and player for
//!   the proofs; no real history is ever read.
//! - `show`: the model handed to Slint (`ui/pages/history.slint`) and the
//!   page's buttons wired back.
//!
//! - `outstanding`: the confirmed deletes still running, for the quit.
//! - `space`: the space the recordings take, and the question a delete asks.
//!
//! [`HistoryController`] holds the model and runs its engine calls on one
//! thread of its own, in order, so the interface never waits on the
//! database; each change of the model calls the change hook, which `show`
//! turns into a redraw on the interface thread. The window builds one when
//! History opens and drops it when the page or the window closes, so the
//! page's memory goes back.
//!
//! Three kinds of call do not run there. An analysis can take minutes (a
//! local LLM), so analyses have a queue of their own and hold up nothing.
//! Measuring the space reads whole folders, on a thread of its own. And a
//! confirmed delete or clear starts at once on its own thread, which
//! holds the engine: it happens whatever the page is doing and even when
//! the page closes, and never late, when it could meet newer dictations.

pub mod engine;
pub mod fix;
pub mod fixtures;
pub mod kind;
pub mod model;
pub mod outstanding;
pub mod player;
pub mod show;
pub mod space;
#[cfg(test)]
mod tests;
pub mod words;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use chrono::{DateTime, NaiveDate, Utc};
use scribe_core::{error::CommandError, events::CoreEvent, transcript::TranscriptSort};

use engine::HistoryEngine;
use model::{HistoryModel, PAGE_SIZE, Tab, Zone, error_text};
use outstanding::Outstanding;
use player::ClipPlayer;
use space::{Removal, SpaceRead, Target};

/// How long typing (and any other filter change) waits before the search
/// runs, as today's view debounces it.
pub const DEBOUNCE: Duration = Duration::from_millis(180);

type Hook = Arc<dyn Fn() + Send + Sync>;
type Job = Box<dyn FnOnce() + Send>;

/// What a delete has to tell besides whether it was done, shown as an error
/// is: that the Timeline kept its copies.
type StillToSay = Option<String>;

/// Whether the space is being measured.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Measuring {
    #[default]
    Idle,
    Running,
    /// Something changed since it began: its answer is old, and it reads
    /// once more.
    Again,
}

struct Inner {
    engine: Arc<dyn HistoryEngine>,
    player: Arc<dyn ClipPlayer>,
    model: Mutex<HistoryModel>,
    changed: Mutex<Option<Hook>>,
    /// The newest load asked for; an older one's answer is dropped.
    generation: AtomicU64,
    /// Which play is current, so a clip that ended after another started
    /// does not reset the row.
    play_token: AtomicU64,
    /// Which opening of the fix box is current (`fix`).
    fix_token: AtomicU64,
    jobs: Mutex<crate::jobs::Sender<Job>>,
    /// The analyses' own queue, one after another.
    analyses: Mutex<crate::jobs::Sender<Job>>,
    /// The analyses asked for and not answered yet (`wait_idle`).
    analyzing: Outstanding,
    measuring: Mutex<Measuring>,
    /// The measuring that runs (`wait_idle`).
    measures: Outstanding,
    /// The confirmed deletes, which outlive the page.
    deletes: Outstanding,
    debounce: Duration,
    /// The debounce waits still running, so `wait_idle` waits for the load
    /// each of them may queue, not for a guess at how long they take.
    debouncing: Mutex<Vec<JoinHandle<()>>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.player.stop();
    }
}

/// The page's state and the engine behind it. Clones share one state.
#[derive(Clone)]
pub struct HistoryController {
    inner: Arc<Inner>,
}

/// See [`HistoryController::downgrade`].
#[derive(Clone)]
pub struct WeakHistory(Weak<Inner>);

impl WeakHistory {
    pub fn upgrade(&self) -> Option<HistoryController> {
        self.0.upgrade().map(|inner| HistoryController { inner })
    }
}

/// The Timeline could not erase its copies of these entries. They are gone
/// from History, or, when it `stopped` before the last, some of them are.
fn copies_kept(entries: usize, stopped: bool) -> StillToSay {
    let says = if stopped {
        // One that could not go is still there, and so is its copy.
        if entries == 1 {
            return None;
        }
        "The Timeline may still have copies of those that are gone."
    } else if entries == 1 {
        "It is gone from History, but its copy on the Timeline could not be deleted. You can delete it there."
    } else {
        "They are gone from History, but their copies on the Timeline could not be deleted. You can delete them there."
    };
    Some(says.into())
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl HistoryController {
    pub fn new(engine: Arc<dyn HistoryEngine>, player: Arc<dyn ClipPlayer>) -> Self {
        Self::with(engine, player, Zone::Local, DEBOUNCE)
    }

    /// With a time zone and a debounce of its own (the tests: a fixed zone
    /// and none).
    pub fn with(
        engine: Arc<dyn HistoryEngine>,
        player: Arc<dyn ClipPlayer>,
        zone: Zone,
        debounce: Duration,
    ) -> Self {
        Self::keeping(engine, player, zone, debounce, Outstanding::default())
    }

    /// The page with the window's `deletes`, which every opening shares.
    pub fn keeping(
        engine: Arc<dyn HistoryEngine>,
        player: Arc<dyn ClipPlayer>,
        zone: Zone,
        debounce: Duration,
        deletes: Outstanding,
    ) -> Self {
        // The page's engine threads; they end when the controller goes.
        let queue = |name| {
            let (send, receive) = crate::jobs::channel::<Job>();
            if let Err(error) = crate::jobs::serve(name, receive, |job| job()) {
                log::warn!("The History page's thread could not start: {error}");
            }
            Mutex::new(send)
        };
        let model = HistoryModel {
            zone,
            ..HistoryModel::default()
        };
        Self {
            inner: Arc::new(Inner {
                engine,
                player,
                model: Mutex::new(model),
                changed: Mutex::new(None),
                generation: AtomicU64::new(0),
                play_token: AtomicU64::new(0),
                fix_token: AtomicU64::new(0),
                jobs: queue("history"),
                analyses: queue("history-analysis"),
                analyzing: Outstanding::default(),
                measuring: Mutex::default(),
                measures: Outstanding::default(),
                deletes,
                debounce,
                debouncing: Mutex::new(Vec::new()),
            }),
        }
    }

    /// A delete that an earlier opening asked for ended: the list is read
    /// again, and a failure shown. False when this page cannot say it.
    fn settled(&self, error: Option<String>) -> bool {
        let weak = self.downgrade();
        let deletes = self.inner.deletes.clone();
        let show: Job = Box::new(move || match weak.upgrade() {
            Some(this) => {
                this.reload_now();
                this.measure();
                if error.is_some() {
                    this.change(|m| m.error = error);
                }
            }
            // Closed before its turn: the next opening is told.
            None => deletes.settled(error),
        });
        lock(&self.inner.jobs).send(show).is_ok()
    }

    /// A handle that does not keep the page alive (for callbacks the window
    /// keeps longer than the page).
    pub fn downgrade(&self) -> WeakHistory {
        WeakHistory(Arc::downgrade(&self.inner))
    }

    /// Called (on any thread) each time what the page shows changed.
    pub fn on_change(&self, hook: impl Fn() + Send + Sync + 'static) {
        *lock(&self.inner.changed) = Some(Arc::new(hook));
    }

    pub fn model(&self) -> HistoryModel {
        lock(&self.inner.model).clone()
    }

    fn notify(&self) {
        let hook = lock(&self.inner.changed).clone();
        if let Some(hook) = hook {
            hook();
        }
    }

    fn change(&self, edit: impl FnOnce(&mut HistoryModel)) {
        edit(&mut lock(&self.inner.model));
        self.notify();
    }

    /// Runs `job` on the page's engine thread, after what was asked
    /// before it.
    fn run(&self, job: impl FnOnce(&HistoryController) + Send + 'static) {
        let weak: Weak<Inner> = Arc::downgrade(&self.inner);
        let sent = lock(&self.inner.jobs).send(Box::new(move || {
            if let Some(inner) = weak.upgrade() {
                job(&HistoryController { inner });
            }
        }));
        if sent.is_err() {
            log::warn!("The History page's thread is gone; an action was dropped");
        }
    }

    /// Runs a delete (or a change of kind) the user confirmed, now, on a
    /// thread of its own that holds the engine. Its answer goes to `then` on
    /// the page's thread: a failure as what to show (`refused` says what did
    /// not happen, and what else there is to say follows), or, when it was
    /// done, only what else there is to say; with
    /// the page closed, to the one open by then, or to the next
    /// ([`Outstanding::settled`]). `done` runs after either.
    fn run_confirmed(
        &self,
        refused: &'static str,
        act: impl FnOnce(&dyn HistoryEngine) -> (Result<(), CommandError>, StillToSay) + Send + 'static,
        then: impl FnOnce(&HistoryController, Result<StillToSay, String>) + Send + 'static,
        done: impl FnOnce() + Send + 'static,
    ) {
        let engine = self.inner.engine.clone();
        let deletes = self.inner.deletes.clone();
        let running = deletes.begin("a History delete");
        let weak = Arc::downgrade(&self.inner);
        let jobs = lock(&self.inner.jobs).clone();
        let work = move || {
            let act = std::panic::AssertUnwindSafe(|| act(engine.as_ref()));
            // A panic is a refusal, so the dialog closes and says so.
            let (result, also) = std::panic::catch_unwind(act).unwrap_or_else(|_| {
                let message = crate::friendly_error::NOTHING_TO_SHOW;
                (Err(CommandError::new("internal_error", message)), None)
            });
            let result = match result {
                Ok(()) => Ok(also),
                Err(error) => {
                    log::warn!("A confirmed change to History failed ({})", error.code);
                    let mut says = format!("{refused} {}", error_text(&error));
                    if let Some(also) = also {
                        says = format!("{says} {also}");
                    }
                    Err(says)
                }
            };
            let answer: Job = Box::new(move || {
                match weak.upgrade() {
                    Some(inner) => then(&HistoryController { inner }, result),
                    None => deletes.settled(result.unwrap_or_else(Some)),
                }
                done();
            });
            if let Err(mpsc::SendError(answer)) = jobs.send(answer) {
                answer();
            }
            drop(running);
        };
        let work: Arc<Mutex<Option<Job>>> = Arc::new(Mutex::new(Some(Box::new(work))));
        let run = |work: &Mutex<Option<Job>>| {
            let work = lock(work).take();
            if let Some(work) = work {
                work();
            }
        };
        let shared = work.clone();
        let spawned = crate::jobs::spawn("history-delete", move || run(&shared));
        if let Err(error) = spawned {
            // Without a thread for it, it runs here: slow, but not lost.
            log::warn!("The History page could not start a delete's thread: {error}");
            run(&work);
        }
    }

    /// Waits until every job asked for so far has run, a search still in
    /// its debounce included (tests and proofs).
    pub fn wait_idle(&self) {
        let waiting: Vec<JoinHandle<()>> = lock(&self.inner.debouncing).drain(..).collect();
        for handle in waiting {
            let _ = handle.join();
        }
        let until = crate::clock::Instant::now() + Duration::from_secs(20);
        self.inner.deletes.wait_until(until);
        self.inner.analyzing.wait_until(until);
        let (done, wait) = mpsc::channel::<()>();
        self.run(move |_| {
            let _ = done.send(());
        });
        let _ = wait.recv_timeout(Duration::from_secs(20));
        // What those jobs changed is measured last.
        self.inner.measures.wait_until(until);
    }

    // ---- the space ------------------------------------------------------------

    /// Measures the space History takes and shows it, once more when
    /// something changes meanwhile. The old numbers stay until then.
    fn measure(&self) {
        let mut measuring = lock(&self.inner.measuring);
        if *measuring != Measuring::Idle {
            *measuring = Measuring::Again;
            return;
        }
        let engine = self.inner.engine.clone();
        let page = self.downgrade();
        let running = self.inner.measures.begin("measuring History");
        let spawned = crate::jobs::spawn("history-space", move || {
            let _running = running;
            loop {
                let space = engine.space();
                let Some(page) = page.upgrade() else {
                    return;
                };
                let mut measuring = lock(&page.inner.measuring);
                if *measuring == Measuring::Again {
                    *measuring = Measuring::Running;
                    continue;
                }
                *measuring = Measuring::Idle;
                let space = match space {
                    Ok(space) => SpaceRead::Read(space),
                    Err(error) => {
                        log::warn!("History could not measure its space: {}", error.message);
                        SpaceRead::Failed
                    }
                };
                // Still under the lock: a later answer comes after this one.
                page.change(|m| m.space = space);
                return;
            }
        });
        match spawned {
            Ok(()) => *measuring = Measuring::Running,
            Err(error) => log::warn!("The History page could not measure its space: {error}"),
        }
    }

    /// Reads how large the recordings of the page that was just shown are.
    /// One look at one file each, on the page's engine thread.
    fn read_sizes(&self) {
        let ids: Vec<String> = lock(&self.inner.model)
            .transcripts
            .iter()
            .filter(|t| t.audio_path.is_some())
            .map(|t| t.id.clone())
            .collect();
        if ids.is_empty() {
            return;
        }
        match self.inner.engine.recording_sizes(&ids) {
            Ok(sizes) => self.change(|m| m.sized(&ids, &sizes)),
            Err(error) => log::warn!(
                "History could not read the recordings' sizes: {}",
                error.message
            ),
        }
    }

    /// The menu's "Open folder".
    pub fn open_audio_folder(&self) {
        self.change(|m| m.error = None);
        self.run(|this| {
            if let Err(error) = this.inner.engine.open_audio_folder() {
                this.change(|m| m.error = Some(error_text(&error)));
            }
        });
    }

    /// The page opened: the settings, then the first page; the space beside
    /// them.
    pub fn start(&self) {
        self.measure();
        self.run(|this| match this.inner.engine.settings() {
            Ok(settings) => this.change(|m| m.settings = settings),
            Err(error) => log::warn!("History could not read the settings: {}", error.message),
        });
        let generation = self.inner.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.run(move |this| {
            // A delete that ends from here on is heard, after this load;
            // one that ended before is in it, or left its failure.
            let (weak, deletes) = (this.downgrade(), &this.inner.deletes);
            deletes.opened(move |error| weak.upgrade().is_some_and(|page| page.settled(error)));
            this.load_now(generation, 0);
            if let Some(error) = deletes.take_left() {
                this.change(|m| m.error = Some(error));
            }
        });
    }

    // ---- loading --------------------------------------------------------------

    /// `loadHistory(offset)`, now.
    pub fn load(&self, offset: u32) {
        let generation = self.inner.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.run(move |this| this.load_now(generation, offset));
    }

    /// The same after the debounce, unless something newer was asked for
    /// meanwhile.
    fn load_soon(&self, offset: u32) {
        let generation = self.inner.generation.fetch_add(1, Ordering::SeqCst) + 1;
        if self.inner.debounce.is_zero() {
            self.run(move |this| this.load_now(generation, offset));
            return;
        }
        let weak = Arc::downgrade(&self.inner);
        let delay = self.inner.debounce;
        let spawned = std::thread::Builder::new()
            .name("history-debounce".into())
            .spawn(move || {
                std::thread::sleep(delay);
                if let Some(inner) = weak.upgrade()
                    && inner.generation.load(Ordering::SeqCst) == generation
                {
                    HistoryController { inner }.run(move |this| this.load_now(generation, offset));
                }
            });
        match spawned {
            Ok(handle) => {
                let mut waiting = lock(&self.inner.debouncing);
                waiting.retain(|h| !h.is_finished());
                waiting.push(handle);
            }
            Err(_) => self.run(move |this| this.load_now(generation, offset)),
        }
    }

    fn current(&self, generation: u64) -> bool {
        self.inner.generation.load(Ordering::SeqCst) == generation
    }

    fn load_now(&self, generation: u64, offset: u32) {
        if !self.current(generation) || self.waits_for_fix(offset) {
            return;
        }
        self.change(|m| {
            m.loading = true;
            m.error = None;
        });
        let query = lock(&self.inner.model).query_at(offset);
        let engine = &self.inner.engine;
        let began = crate::clock::Instant::now();
        let mut result = engine.search(&query);
        // A page past the end (rows deleted elsewhere): the one before it.
        if let Ok(found) = &result
            && found.total > 0
            && found.transcripts.is_empty()
            && offset > 0
        {
            let mut back = query.clone();
            back.offset = offset.saturating_sub(PAGE_SIZE);
            result = engine.search(&back);
        }
        if !self.current(generation) {
            return;
        }
        if let Ok(found) = &result {
            // How long the engine took, for the proofs' timings; never what
            // was searched for (the user's words).
            log::info!(
                "History: {} found, the page from {} shown, searched in {} ms",
                found.total,
                found.offset,
                began.elapsed().as_millis()
            );
        }
        self.change(|m| {
            match result {
                // A word was chosen meanwhile: the list stands still.
                _ if m.fix.is_some() => m.stale = Some(offset),
                Ok(found) => m.loaded(found),
                Err(error) => m.error = Some(error_text(&error)),
            }
            m.loading = false;
        });
        self.read_sizes();
    }

    /// While a word is being fixed no load moves the list: it is made when
    /// the box closes.
    fn waits_for_fix(&self, offset: u32) -> bool {
        let mut m = lock(&self.inner.model);
        let waits = m.fix.is_some();
        if waits {
            m.stale = Some(offset);
        }
        waits
    }

    fn reload(&self) {
        let offset = lock(&self.inner.model).offset;
        self.load(offset);
    }

    /// An engine event: a new dictation reloads the page it shows (today's
    /// view follows `lastTranscript` and the day's count); changed settings
    /// are taken.
    pub fn on_event(&self, event: &CoreEvent) {
        match event {
            CoreEvent::DictationTranscribed(_) => {
                self.reload();
                self.measure();
            }
            CoreEvent::SettingsChanged(settings) => {
                self.change(|m| m.settings = settings.into());
            }
            _ => {}
        }
    }

    // ---- the filters ----------------------------------------------------------

    /// Dictations or Notes: the view starts over, as today's remounts.
    pub fn set_tab(&self, tab: Tab) {
        if lock(&self.inner.model).tab == tab {
            return;
        }
        self.stop_playback();
        self.change(|m| m.reset_for(tab));
        self.load(0);
    }

    /// Each change of a filter empties the selection and searches again
    /// from the first page after the debounce.
    fn filter(&self, edit: impl FnOnce(&mut HistoryModel)) {
        self.change(|m| {
            edit(m);
            m.selected.clear();
        });
        self.load_soon(0);
    }

    pub fn set_query(&self, query: &str) {
        let query = query.to_string();
        self.filter(move |m| m.filters.query = query);
    }

    pub fn set_from(&self, day: Option<NaiveDate>) {
        self.filter(move |m| m.filters.from = day);
    }

    pub fn set_to(&self, day: Option<NaiveDate>) {
        self.filter(move |m| m.filters.to = day);
    }

    pub fn set_sort(&self, sort: TranscriptSort) {
        self.filter(move |m| m.filters.sort = sort);
    }

    pub fn previous(&self) {
        let m = lock(&self.inner.model).clone();
        if m.offset > 0 && !m.loading {
            self.load(m.offset.saturating_sub(PAGE_SIZE));
        }
    }

    pub fn next(&self) {
        let m = lock(&self.inner.model).clone();
        if m.offset + PAGE_SIZE < m.total && !m.loading {
            self.load(m.offset + PAGE_SIZE);
        }
    }

    /// The error line's Refresh.
    pub fn retry(&self) {
        self.reload();
    }

    // ---- the selection --------------------------------------------------------

    pub fn toggle_select(&self, id: &str) {
        self.change(|m| m.toggle_select(id));
    }

    pub fn toggle_select_all(&self) {
        self.change(HistoryModel::toggle_select_all);
    }

    pub fn toggle_expanded(&self, id: &str) {
        self.change(|m| m.toggle_expanded(id));
    }

    // ---- a row's buttons ------------------------------------------------------

    /// A row's action: the row is busy, the error line clears, and the page
    /// reloads after (`refreshAfterMutation`).
    fn row_action(
        &self,
        id: &str,
        act: impl FnOnce(
            &dyn HistoryEngine,
            &str,
        ) -> Result<Option<String>, scribe_core::error::CommandError>
        + Send
        + 'static,
        after: impl FnOnce(&mut HistoryModel, &str) + Send + 'static,
    ) {
        let id = id.to_string();
        self.change(|m| {
            m.busy = Some(id.clone());
            m.error = None;
        });
        self.run(move |this| {
            let result = act(this.inner.engine.as_ref(), &id);
            match result {
                Ok(note) => {
                    this.change(|m| {
                        after(m, &id);
                        m.error = note;
                    });
                    this.reload_now();
                }
                Err(error) => this.change(|m| m.error = Some(error_text(&error))),
            }
            this.change(|m| m.free(&id));
        });
    }

    /// A reload from the engine thread, in line (so the busy row is free
    /// only once the list is fresh, as today's `finally` runs after the
    /// awaited reload).
    fn reload_now(&self) {
        let offset = lock(&self.inner.model).offset;
        let generation = self.inner.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.load_now(generation, offset);
    }

    /// Copy to clipboard: the row leaves the selection.
    pub fn copy(&self, id: &str) {
        self.row_action(
            id,
            |engine, id| engine.copy(id).map(|()| None),
            |m, id| m.deselect(id),
        );
    }

    /// Copy audio: the recording on the clipboard as a file. The engine says
    /// it worked (a notice, as for Copy); a recording that is gone is said on
    /// the error line, as Play says it. Nothing about the row changes.
    pub fn copy_audio(&self, id: &str) {
        self.row_action(
            id,
            |engine, id| engine.copy_audio(id).map(|()| None),
            |_, _| {},
        );
    }

    /// Insert into focused app; a clipboard that could not be put back is
    /// said on the error line.
    pub fn paste(&self, id: &str) {
        self.row_action(id, |engine, id| engine.paste(id), |_, _| {});
    }

    /// Open in external editor.
    pub fn open_externally(&self, id: &str) {
        let id = id.to_string();
        self.change(|m| m.error = None);
        self.run(move |this| {
            if let Err(error) = this.inner.engine.open_externally(&id) {
                this.change(|m| m.error = Some(error_text(&error)));
            }
        });
    }

    /// Show file: the recording in the system's file manager. One that is
    /// gone is said on the error line, as Play says it.
    pub fn show_file(&self, id: &str) {
        let id = id.to_string();
        self.change(|m| m.error = None);
        self.run(move |this| {
            if let Err(error) = this.inner.engine.show_file(&id) {
                this.change(|m| m.error = Some(error_text(&error)));
            }
        });
    }

    // ---- deletes --------------------------------------------------------------

    /// Asks "Audio only" or "Text and audio" ([`HistoryModel::ask_delete`],
    /// [`HistoryModel::ask_clear`]).
    pub fn ask(&self, removal: Removal) {
        self.change(|m| m.removal = Some(removal));
    }

    /// Asks before these entries are deleted, once it is known what the
    /// Timeline has of them ([`HistoryModel::timeline_matters`]).
    pub fn ask_with_timeline(&self, ids: Vec<String>) {
        self.run(move |this| {
            let copies = this.inner.engine.timeline_copies(&ids);
            let copies = copies.map_err(|error| {
                log::warn!("History could not ask the Timeline ({})", error.code);
            });
            this.change(|m| {
                if m.removal.is_none() {
                    m.removal = m.ask_with_timeline(&ids, copies.ok());
                }
            });
        });
    }

    /// The box "Also delete it from the Timeline".
    pub fn tick_timeline(&self, on: bool) {
        self.change(|m| {
            if let Some(removal) = m.removal.as_mut().filter(|removal| !removal.busy)
                && let Some(timeline) = removal.timeline.as_mut()
            {
                timeline.ticked = on;
            }
        });
    }

    /// One of the two choices.
    pub fn choose_removal(&self, with_text: bool) {
        self.change(|m| {
            if let Some(removal) = m.removal.as_mut().filter(|removal| !removal.busy) {
                removal.with_text = with_text;
            }
        });
    }

    /// Cancel, Escape or a click outside; not while the delete runs.
    pub fn cancel_removal(&self) {
        self.change(|m| {
            m.removal.take_if(|removal| !removal.busy);
        });
    }

    /// The question's red button. It stays open, busy, until the delete is
    /// done.
    pub fn confirm_removal(&self) {
        let removal = {
            let mut m = lock(&self.inner.model);
            let Some(removal) = m.removal.as_mut().filter(|removal| !removal.busy) else {
                return;
            };
            removal.busy = true;
            removal.clone()
        };
        let timeline_too = removal.timeline_too();
        let weak = self.downgrade();
        let done = move || {
            if let Some(this) = weak.upgrade() {
                this.change(|m| m.removal = None);
            }
        };
        match (removal.target, removal.with_text) {
            (Target::Entries(ids), true) => self.delete_entries(&ids, timeline_too, done),
            (Target::Entries(ids), false) => self.delete_audio(&ids, done),
            (Target::Tab, true) => self.clear(done),
            (Target::Tab, false) => self.clear_audio(done),
        }
    }

    /// Deletes entries (after the question), also when the page closes
    /// meanwhile; `done` runs once they are gone and the page, if still
    /// open, is fresh, whatever happened, as today's dialog closes in
    /// `finally`. The Timeline keeps its copies.
    pub fn delete(&self, ids: &[String], done: impl FnOnce() + Send + 'static) {
        self.delete_entries(ids, false, done);
    }

    /// [`Self::delete`], and after it the Timeline's copies of what is gone,
    /// when the user wants that. That those could not go is told, and
    /// changes nothing here.
    fn delete_entries(
        &self,
        ids: &[String],
        timeline_too: bool,
        done: impl FnOnce() + Send + 'static,
    ) {
        let refused = if ids.len() == 1 {
            "The entry could not be deleted."
        } else {
            "Not every entry could be deleted."
        };
        let gone = ids.to_vec();
        self.change(|m| m.analyzing.retain(|a| !gone.contains(a)));
        let act = move |engine: &dyn HistoryEngine, ids: &[String]| {
            let deleted = engine.delete(ids);
            if !timeline_too {
                return (deleted, None);
            }
            // Also when not every entry could go: those before it did.
            let also = engine.delete_on_timeline(ids).err().and_then(|error| {
                log::warn!(
                    "The Timeline kept its copies of a History delete ({})",
                    error.code
                );
                copies_kept(ids.len(), deleted.is_err())
            });
            (deleted, also)
        };
        self.delete_from(ids, refused, act, done);
    }

    /// Deletes the recordings of entries and keeps their text. As
    /// [`Self::delete`].
    pub fn delete_audio(&self, ids: &[String], done: impl FnOnce() + Send + 'static) {
        let refused = "The audio could not be deleted.";
        let act = |engine: &dyn HistoryEngine, ids: &[String]| (engine.delete_audio(ids), None);
        self.delete_from(ids, refused, act, done);
    }

    fn delete_from(
        &self,
        ids: &[String],
        refused: &'static str,
        act: impl FnOnce(&dyn HistoryEngine, &[String]) -> (Result<(), CommandError>, StillToSay)
        + Send
        + 'static,
        done: impl FnOnce() + Send + 'static,
    ) {
        let ids = ids.to_vec();
        let playing = lock(&self.inner.model).playing.clone();
        if playing.is_some_and(|playing| ids.contains(&playing)) {
            self.stop_playback();
        }
        self.change(|m| {
            if let [id] = ids.as_slice() {
                m.busy = Some(id.clone());
            }
            m.error = None;
        });
        let rows = ids.clone();
        self.run_confirmed(
            refused,
            move |engine| act(engine, &ids),
            move |this, result| {
                if result.is_ok() {
                    this.change(|m| m.selected.retain(|id| !rows.contains(id)));
                }
                // Also after a failure: those before it are gone.
                this.reload_now();
                this.measure();
                this.change(|m| {
                    if let Err(error) | Ok(Some(error)) = result {
                        m.error = Some(error);
                    }
                    for id in &rows {
                        m.free(id);
                    }
                });
            },
            done,
        );
    }

    /// Makes a dictation a note, or a note a dictation (after the question,
    /// when there was one), also when the page closes meanwhile. `done` as for
    /// [`Self::delete`].
    pub fn set_kind(&self, id: &str, note: bool, done: impl FnOnce() + Send + 'static) {
        let refused = if note {
            "This could not be made a note."
        } else {
            "This could not be made a dictation."
        };
        let id = id.to_string();
        self.change(|m| {
            m.busy = Some(id.clone());
            m.error = None;
        });
        let asked = id.clone();
        self.run_confirmed(
            refused,
            move |engine| (engine.set_kind(&asked, note), None),
            move |this, result| {
                if result.is_ok() && this.model().notes_only() {
                    // It leaves the list, and takes its playback along.
                    if this.model().playing.as_deref() == Some(id.as_str()) {
                        this.stop_playback();
                    }
                    this.change(|m| m.left_notes(&id));
                }
                this.reload_now();
                this.measure();
                this.change(|m| {
                    if let Err(error) = result {
                        m.error = Some(error);
                    }
                    m.free(&id);
                });
            },
            done,
        );
    }

    /// Clears the tab's history as it is now (after the question): what is
    /// dictated from here on stays. `done` as for [`Self::delete`].
    pub fn clear(&self, done: impl FnOnce() + Send + 'static) {
        let confirmed = Utc::now();
        let notes = lock(&self.inner.model).notes_only();
        if notes {
            self.change(|m| m.analyzing.clear());
        }
        self.clear_tab(
            confirmed,
            if notes {
                "The notes could not be cleared."
            } else {
                "The transcript history could not be cleared."
            },
            move |engine, confirmed| {
                if notes {
                    engine.clear_notes(confirmed)
                } else {
                    engine.clear_history(confirmed)
                }
            },
            |m| {
                m.offset = 0;
                m.selected.clear();
            },
            done,
        );
    }

    /// Deletes the tab's audio as it is now and keeps every text. As
    /// [`Self::clear`].
    pub fn clear_audio(&self, done: impl FnOnce() + Send + 'static) {
        let notes = lock(&self.inner.model).notes_only();
        self.clear_tab(
            Utc::now(),
            "The audio could not be deleted.",
            move |engine, confirmed| {
                if notes {
                    engine.clear_notes_audio(confirmed)
                } else {
                    engine.clear_history_audio(confirmed)
                }
            },
            |_| {},
            done,
        );
    }

    fn clear_tab(
        &self,
        confirmed: DateTime<Utc>,
        refused: &'static str,
        act: impl FnOnce(&dyn HistoryEngine, DateTime<Utc>) -> Result<(), CommandError> + Send + 'static,
        cleared: impl FnOnce(&mut HistoryModel) + Send + 'static,
        done: impl FnOnce() + Send + 'static,
    ) {
        self.stop_playback();
        self.change(|m| {
            m.clearing = true;
            m.error = None;
        });
        self.run_confirmed(
            refused,
            move |engine| (act(engine, confirmed), None),
            move |this, result| {
                match result {
                    Ok(_) => {
                        this.change(cleared);
                        this.reload_now();
                    }
                    Err(error) => this.change(|m| m.error = Some(error)),
                }
                this.measure();
                this.change(|m| m.clearing = false);
            },
            done,
        );
    }

    /// Analyze with local LLM (Notes): the row takes the new analysis. The
    /// answer is shown on the page's thread, so a load that read the note
    /// before the analysis was stored never covers it.
    pub fn analyze(&self, id: &str) {
        let id = id.to_string();
        if lock(&self.inner.model).analyzing.contains(&id) {
            return;
        }
        self.change(|m| {
            m.analyzing.push(id.clone());
            m.error = None;
        });
        let weak = Arc::downgrade(&self.inner);
        let running = self.inner.analyzing.begin("an analysis");
        let sent = lock(&self.inner.analyses).send(Box::new(move || {
            let _running = running;
            // The page closed before this one's turn: nobody waits for it.
            let Some(engine) = weak.upgrade().map(|inner| inner.engine.clone()) else {
                return;
            };
            let result = engine.analyze(&id);
            let Some(inner) = weak.upgrade() else { return };
            HistoryController { inner }.run(move |this| {
                this.change(|m| {
                    let waited_for = m.analyzing.contains(&id);
                    m.analyzing.retain(|a| *a != id);
                    match result {
                        Ok(updated) => {
                            for t in m.transcripts.iter_mut().filter(|t| t.id == updated.id) {
                                *t = updated.clone();
                            }
                        }
                        // The user deleted the note meanwhile.
                        Err(error) if !waited_for && error.code == "transcript_not_found" => {}
                        Err(error) => m.error = Some(error_text(&error)),
                    }
                });
            });
        }));
        if sent.is_err() {
            log::warn!("The History page's analysis thread is gone; an analysis was dropped");
        }
    }

    // ---- playback -------------------------------------------------------------

    /// Play recording, or Stop playback on the row that plays.
    pub fn play(&self, id: &str) {
        if lock(&self.inner.model).playing.as_deref() == Some(id) {
            self.stop_playback();
            return;
        }
        self.stop_playback();
        let id = id.to_string();
        self.change(|m| m.error = None);
        self.run(move |this| {
            let clip = this.inner.engine.clip(&id);
            let token = this.inner.play_token.fetch_add(1, Ordering::SeqCst) + 1;
            let weak = Arc::downgrade(&this.inner);
            let finished = Box::new(move || {
                if let Some(inner) = weak.upgrade()
                    && inner.play_token.load(Ordering::SeqCst) == token
                {
                    HistoryController { inner }.change(|m| m.playing = None);
                }
            });
            let played = clip
                .map_err(|error| error_text(&error))
                .and_then(|wav| this.inner.player.play(wav, finished));
            match played {
                Ok(()) => this.change(|m| m.playing = Some(id)),
                Err(error) => this.change(|m| {
                    m.playing = None;
                    m.error = Some(error);
                }),
            }
        });
    }

    /// Stops a clip (another clip, the tab, the page closing).
    pub fn stop_playback(&self) {
        self.inner.play_token.fetch_add(1, Ordering::SeqCst);
        self.inner.player.stop();
        let playing = lock(&self.inner.model).playing.is_some();
        if playing {
            self.change(|m| m.playing = None);
        }
    }

    // ---- combine --------------------------------------------------------------

    /// Combine (n): the selected rows' text, oldest first, in the preview.
    pub fn combine(&self) {
        let ids = lock(&self.inner.model).selected.clone();
        if ids.len() < 2 {
            return;
        }
        self.change(|m| {
            m.combining = true;
            m.error = None;
            m.combine_copied = false;
        });
        self.run(move |this| {
            let result = this.inner.engine.combine(&ids);
            this.change(|m| {
                match result {
                    Ok(text) => m.combined = Some(text),
                    Err(error) => m.error = Some(error_text(&error)),
                }
                m.combining = false;
            });
        });
    }

    /// The preview's Copy: the selection has served its purpose.
    pub fn copy_combined(&self) {
        let Some(text) = lock(&self.inner.model).combined.clone() else {
            return;
        };
        self.run(move |this| match this.inner.engine.copy_text(&text) {
            Ok(()) => this.change(|m| {
                m.combine_copied = true;
                m.selected.clear();
            }),
            Err(error) => this.change(|m| m.error = Some(error_text(&error))),
        });
    }

    /// Save as new entry: saved, the preview closes, the first page again.
    pub fn save_combined(&self) {
        let Some(text) = lock(&self.inner.model).combined.clone() else {
            return;
        };
        self.change(|m| {
            m.saving_combined = true;
            m.error = None;
        });
        self.run(move |this| {
            match this.inner.engine.save_combined(&text) {
                Ok(()) => {
                    this.change(|m| {
                        m.selected.clear();
                        m.combined = None;
                        m.combine_copied = false;
                    });
                    let generation = this.inner.generation.fetch_add(1, Ordering::SeqCst) + 1;
                    this.load_now(generation, 0);
                }
                Err(error) => this.change(|m| m.error = Some(error_text(&error))),
            }
            this.change(|m| m.saving_combined = false);
        });
    }

    /// Cancel, or a click outside the preview.
    pub fn close_combine(&self) {
        self.change(|m| {
            m.combined = None;
            m.combine_copied = false;
        });
    }
}
