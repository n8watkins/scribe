//! The History page (Stage 4 of `docs/NATIVE-PHASE3.md`, the pathfinder):
//! today's `HistoryPage` (`app/src/views/pages.tsx`) with its two tabs and
//! `HistoryView` (`views/History.tsx`) on the real engine.
//!
//! - `engine`: what the page asks of the engine, the trait and the real one.
//! - `model`: what the page shows, decided as today's view decides it.
//! - `player`: clip playback.
//! - `fixtures`: invented transcripts and a fixture engine and player for
//!   the proofs; no real history is ever read.
//! - `show`: the model handed to Slint (`ui/pages/history.slint`) and the
//!   page's buttons wired back.
//!
//! [`HistoryController`] holds the model and runs every engine call on one
//! thread of its own, in order, so the interface never waits on the
//! database; each change of the model calls the change hook, which `show`
//! turns into a redraw on the interface thread. The window builds one when
//! History opens and drops it when the page or the window closes, so the
//! page's memory goes back.

pub mod engine;
pub mod fixtures;
pub mod model;
pub mod player;
pub mod show;
#[cfg(test)]
mod tests;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use chrono::NaiveDate;
use scribe_core::{events::CoreEvent, transcript::TranscriptSort};

use engine::{HistoryEngine, HistorySettings};
use model::{HistoryModel, PAGE_SIZE, Tab, Zone, error_text};
use player::ClipPlayer;

/// How long typing (and any other filter change) waits before the search
/// runs, as today's view debounces it.
pub const DEBOUNCE: Duration = Duration::from_millis(180);

type Hook = Arc<dyn Fn() + Send + Sync>;
type Job = Box<dyn FnOnce() + Send>;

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
    jobs: Mutex<crate::jobs::Sender<Job>>,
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
        let (send, receive) = crate::jobs::channel::<Job>();
        // The page's one engine thread; it ends when the controller goes.
        let spawned = crate::jobs::serve("history", receive, |job| job());
        if let Err(error) = spawned {
            log::warn!("The History page's thread could not start: {error}");
        }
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
                jobs: Mutex::new(send),
                debounce,
                debouncing: Mutex::new(Vec::new()),
            }),
        }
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

    /// Waits until every job asked for so far has run, a search still in
    /// its debounce included (tests and proofs).
    pub fn wait_idle(&self) {
        let waiting: Vec<JoinHandle<()>> = lock(&self.inner.debouncing).drain(..).collect();
        for handle in waiting {
            let _ = handle.join();
        }
        let (done, wait) = mpsc::channel::<()>();
        self.run(move |_| {
            let _ = done.send(());
        });
        let _ = wait.recv_timeout(Duration::from_secs(20));
    }

    /// The page opened: the settings, then the first page.
    pub fn start(&self) {
        self.run(|this| match this.inner.engine.settings() {
            Ok(settings) => this.change(|m| m.settings = settings),
            Err(error) => log::warn!("History could not read the settings: {}", error.message),
        });
        self.load(0);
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
        if !self.current(generation) {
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
                Ok(found) => m.loaded(found),
                Err(error) => m.error = Some(error_text(&error)),
            }
            m.loading = false;
        });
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
            CoreEvent::DictationTranscribed(_) => self.reload(),
            CoreEvent::SettingsChanged(settings) => {
                let settings = HistorySettings {
                    history_enabled: settings.history_enabled,
                    notes_analysis_enabled: settings.notes_analysis_enabled,
                };
                self.change(|m| m.settings = settings);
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
            this.change(|m| m.busy = None);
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

    /// Deletes a row (after the shell's confirm dialog); `done` runs on the
    /// engine thread once it is gone and the page is fresh, whatever
    /// happened, as today's dialog closes in `finally`.
    pub fn delete(&self, id: &str, done: impl FnOnce() + Send + 'static) {
        let id = id.to_string();
        if lock(&self.inner.model).playing.as_deref() == Some(id.as_str()) {
            self.stop_playback();
        }
        self.row_action(
            &id,
            |engine, id| engine.delete(id).map(|()| None),
            |m, id| m.deselect(id),
        );
        self.run(move |_| done());
    }

    /// Clears the tab's history (after the confirm dialog); `done` as for
    /// [`Self::delete`].
    pub fn clear(&self, done: impl FnOnce() + Send + 'static) {
        self.stop_playback();
        self.change(|m| {
            m.clearing = true;
            m.error = None;
        });
        self.run(move |this| {
            let notes = lock(&this.inner.model).notes_only();
            let engine = &this.inner.engine;
            let result = if notes {
                engine.clear_notes()
            } else {
                engine.clear_history()
            };
            match result {
                Ok(()) => {
                    this.change(|m| {
                        m.offset = 0;
                        m.selected.clear();
                    });
                    this.reload_now();
                }
                Err(error) => this.change(|m| m.error = Some(error_text(&error))),
            }
            this.change(|m| m.clearing = false);
            done();
        });
    }

    /// Analyze with local LLM (Notes): the row takes the new analysis.
    pub fn analyze(&self, id: &str) {
        let id = id.to_string();
        self.change(|m| {
            m.busy = Some(id.clone());
            m.error = None;
        });
        self.run(move |this| {
            match this.inner.engine.analyze(&id) {
                Ok(updated) => this.change(|m| {
                    for t in m.transcripts.iter_mut().filter(|t| t.id == updated.id) {
                        *t = updated.clone();
                    }
                }),
                Err(error) => this.change(|m| m.error = Some(error_text(&error))),
            }
            this.change(|m| m.busy = None);
        });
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
