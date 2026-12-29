//! The Words page (Stage 4 of `docs/NATIVE-PHASE3.md`): today's `WordsPage`
//! (`app/src/views/pages.tsx`), its "Custom words" and "Filler words" cards
//! (`CustomWords.tsx`, `FillerSettings` in `views/Settings.tsx`) beside the
//! "Replacements" card (`Replacements.tsx`), on the real engine.
//!
//! - `engine`: what the page asks of the engine, the trait and the real one.
//! - `model`: what the page shows and how each action changes it, as today's.
//! - `suggestions`: the same for the Suggestions card above the three, which
//!   is there only while an assistant's suggestion waits or was decided in
//!   the last 30 days (`docs/ASSISTANT-ACCESS.md`, section 7).
//! - `fixtures`: a fixture engine for the proofs; nothing real is read.
//! - `show`: the model handed to Slint (`ui/pages/words.slint`) and the
//!   controls wired back.
//!
//! [`WordsController`] holds the model and runs every engine call on the
//! window's one Words thread ([`WordsWorker`]), in order, so the interface
//! never waits on the database or the file and a later opening's saves come
//! after an earlier one's. The window builds a controller when Words opens
//! and drops it when the page or the window closes; what was typed and not
//! saved is saved then ([`WordsController::close`]), as today's fields save
//! on unmount.

pub mod engine;
pub mod fixtures;
pub mod model;
pub mod show;
pub mod suggestions;
#[cfg(test)]
mod tests;

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak, mpsc};
use std::time::Duration;

use scribe_core::{assistants::Action, events::CoreEvent, text_replace::TextReplacement};

use engine::{Patch, Review, WordsEngine, WordsSettings};
use model::{More, Save, WordsModel, error_text, format_replacement_lines};
use suggestions::{Choice, Decide};

type Hook = Arc<dyn Fn() + Send + Sync>;
type Job = Box<dyn FnOnce() + Send>;

/// How long Copy all says "Copied".
pub const COPIED_FOR: Duration = Duration::from_millis(1600);

/// What the replacements card says when Import file's picker could not
/// start (no thread for it).
const PICKER_FAILED: &str = "The file picker could not be opened.";

struct Inner {
    engine: Arc<dyn WordsEngine>,
    model: Mutex<WordsModel>,
    changed: Mutex<Option<Hook>>,
    worker: WordsWorker,
    /// Calls running on threads of their own ([`WordsController::aside`]).
    aside: Arc<AtomicUsize>,
    /// Import file's picker is open: another click does nothing.
    picking: Arc<std::sync::atomic::AtomicBool>,
    reviews: Arc<Reviews>,
}

/// Which reads of the suggestions were asked for, and up to which they were
/// answered. A read compares hundreds of dictations with every suggestion,
/// and one change can send several events, so one read answers all that were
/// asked for before it began.
#[derive(Default)]
struct Reviews {
    asked: AtomicU64,
    answered: AtomicU64,
}

impl Reviews {
    fn ask(&self) -> u64 {
        self.asked.fetch_add(1, Ordering::SeqCst) + 1
    }

    fn is_answered(&self, asked: u64) -> bool {
        self.answered.load(Ordering::SeqCst) >= asked
    }

    fn read(&self, engine: &dyn WordsEngine) -> Result<Review, scribe_core::error::CommandError> {
        let asked = self.asked.load(Ordering::SeqCst);
        let answer = engine.review();
        if let Err(error) = &answer {
            log::warn!("Words could not read the suggestions ({})", error.code);
        }
        self.answered.fetch_max(asked, Ordering::SeqCst);
        answer
    }
}

/// The one thread a window's Words pages run their engine calls on, in the
/// order they were asked for, across every opening of the page: a save
/// queued behind a slow call when the page closed lands before anything the
/// next opening saves, so older text never wins on disk. It also keeps a
/// save refused after its page closed, shown on the error line when Words
/// opens next, so a lost change is never silent. The window keeps one; the
/// thread starts with the first call and ends, after the calls already
/// asked for, when the window lets go of it.
#[derive(Clone, Default)]
pub struct WordsWorker(Arc<Worker>);

#[derive(Default)]
struct Worker {
    jobs: Mutex<Option<crate::jobs::Sender<Job>>>,
    left: Mutex<Option<String>>,
}

impl WordsWorker {
    /// Queues `job` on the thread, starting it if it is not running.
    fn send(&self, job: Job) {
        let mut jobs = lock(&self.0.jobs);
        // Never started, or gone: start it (again) and hand it the job.
        let job = match jobs.as_ref() {
            Some(sender) => match sender.send(job) {
                Ok(()) => return,
                Err(mpsc::SendError(job)) => job,
            },
            None => job,
        };
        *jobs = start_worker();
        let sent = jobs.as_ref().map(|sender| sender.send(job).is_ok());
        if sent != Some(true) {
            log::warn!("The Words page's thread is gone; an action was dropped");
        }
    }

    fn leave_behind(&self, patch: &Patch, error: &scribe_core::error::CommandError) {
        log::warn!(
            "Could not save {} after Words closed ({})",
            patch.key(),
            error.code
        );
        *lock(&self.0.left) = Some(error_text(error));
    }

    fn take_left(&self) -> Option<String> {
        lock(&self.0.left).take()
    }
}

/// What an engine call answers, and what it answers instead when it panics.
trait Answer {
    fn panicked() -> Self;
}

/// The refusal a panicked engine call becomes.
fn panicked_error() -> scribe_core::error::CommandError {
    scribe_core::error::CommandError::new("engine_panicked", "Something went wrong.")
}

impl<X> Answer for Result<X, scribe_core::error::CommandError> {
    fn panicked() -> Self {
        Err(panicked_error())
    }
}

/// A save's answer and the settings read again after a refusal.
impl<X, Y> Answer for (Result<X, scribe_core::error::CommandError>, Option<Y>) {
    fn panicked() -> Self {
        (Err(panicked_error()), None)
    }
}

impl Answer for () {
    fn panicked() -> Self {}
}

/// One save to the engine. A save that panics is a refused one, so it takes
/// the refused save's path: left behind ([`WordsWorker::leave_behind`]) when
/// the page has closed, the settings read again while it is open.
fn save_patch(
    engine: &dyn WordsEngine,
    patch: &Patch,
) -> Result<WordsSettings, scribe_core::error::CommandError> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| engine.patch(patch))).unwrap_or_else(
        |_| {
            log::error!("Saving {} on the Words page panicked", patch.key());
            Err(panicked_error())
        },
    )
}

fn start_worker() -> Option<crate::jobs::Sender<Job>> {
    let (send, receive) = crate::jobs::channel::<Job>();
    // A job that panics ends only itself: the jobs queued behind it (an
    // earlier opening's close-save among them) still run here.
    let spawned = crate::jobs::serve("words", receive, |job| {
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)).is_err() {
            log::error!("A job on the Words page's thread panicked");
        }
    });
    match spawned {
        Ok(_) => Some(send),
        Err(error) => {
            log::warn!("The Words page's thread could not start: {error}");
            None
        }
    }
}

/// The page's state and the engine behind it. Clones share one state.
#[derive(Clone)]
pub struct WordsController {
    inner: Arc<Inner>,
}

/// See [`WordsController::downgrade`].
#[derive(Clone)]
pub struct WeakWords(Weak<Inner>);

impl WeakWords {
    pub fn upgrade(&self) -> Option<WordsController> {
        self.0.upgrade().map(|inner| WordsController { inner })
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl WordsController {
    /// The page on a thread of its own (tests).
    pub fn new(engine: Arc<dyn WordsEngine>) -> Self {
        Self::keeping(engine, WordsWorker::default())
    }

    /// The page on the window's `worker`, which every opening of Words in
    /// that window shares.
    pub fn keeping(engine: Arc<dyn WordsEngine>, worker: WordsWorker) -> Self {
        Self {
            inner: Arc::new(Inner {
                engine,
                model: Mutex::new(WordsModel::default()),
                changed: Mutex::new(None),
                worker,
                aside: Arc::default(),
                picking: Arc::default(),
                reviews: Arc::default(),
            }),
        }
    }

    /// A handle that does not keep the page alive.
    pub fn downgrade(&self) -> WeakWords {
        WeakWords(Arc::downgrade(&self.inner))
    }

    /// Called (on any thread) each time what the page shows changed.
    pub fn on_change(&self, hook: impl Fn() + Send + Sync + 'static) {
        *lock(&self.inner.changed) = Some(Arc::new(hook));
    }

    pub fn model(&self) -> WordsModel {
        lock(&self.inner.model).clone()
    }

    fn change<R>(&self, edit: impl FnOnce(&mut WordsModel) -> R) -> R {
        let result = edit(&mut lock(&self.inner.model));
        let hook = lock(&self.inner.changed).clone();
        if let Some(hook) = hook {
            hook();
        }
        result
    }

    /// Changes the model without drawing it again: a field's own text,
    /// which the field already shows.
    fn quietly<R>(&self, edit: impl FnOnce(&mut WordsModel) -> R) -> R {
        edit(&mut lock(&self.inner.model))
    }

    fn send(&self, job: Job) {
        self.inner.worker.send(job);
    }

    /// Runs `job` on the page's engine thread, after what was asked before,
    /// while the page is open.
    fn run(&self, job: impl FnOnce(&WordsController) + Send + 'static) {
        let weak: Weak<Inner> = Arc::downgrade(&self.inner);
        self.send(Box::new(move || {
            if let Some(inner) = weak.upgrade() {
                job(&WordsController { inner });
            }
        }));
    }

    /// Runs `call` on the page's engine thread, after what was asked before,
    /// even when the page has closed by then: a save or an edit the page
    /// showed as done is never dropped. `then` hands the answer to the page
    /// while it is open.
    /// A `call` that panics answers [`Answer::panicked`], a refusal, so the
    /// page ends what it started (a save is no longer "saving").
    fn act<T: Answer + 'static>(
        &self,
        call: impl FnOnce(&dyn WordsEngine) -> T + Send + 'static,
        then: impl FnOnce(&WordsController, T) + Send + 'static,
    ) {
        let engine = self.inner.engine.clone();
        let weak: Weak<Inner> = Arc::downgrade(&self.inner);
        self.send(Box::new(move || {
            let answer =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| call(engine.as_ref())))
                    .unwrap_or_else(|_| {
                        log::error!("An engine call on the Words page panicked");
                        T::panicked()
                    });
            if let Some(inner) = weak.upgrade() {
                then(&WordsController { inner }, answer);
            }
        }));
    }

    /// The same on a thread of its own, for a call that can wait on the
    /// user or the system (the file picker, the clipboard), so neither the
    /// interface nor the page's other commands wait on it (today's
    /// `on_dialog_thread`). False when the thread could not start: neither
    /// `call` nor `then` runs.
    #[must_use]
    fn aside<T: 'static>(
        &self,
        name: &str,
        call: impl FnOnce(&dyn WordsEngine) -> T + Send + 'static,
        then: impl FnOnce(&WordsController, T) + Send + 'static,
    ) -> bool {
        let engine = self.inner.engine.clone();
        let weak: Weak<Inner> = Arc::downgrade(&self.inner);
        let running = self.inner.aside.clone();
        running.fetch_add(1, Ordering::SeqCst);
        let counted = running.clone();
        let spawned = crate::jobs::spawn(name, move || {
            let answer = call(engine.as_ref());
            if let Some(inner) = weak.upgrade() {
                then(&WordsController { inner }, answer);
            }
            counted.fetch_sub(1, Ordering::SeqCst);
        });
        match spawned {
            Ok(_) => true,
            Err(error) => {
                running.fetch_sub(1, Ordering::SeqCst);
                log::warn!("The Words page could not start {name}: {error}");
                false
            }
        }
    }

    /// Waits until every job asked for so far has run, on the page's thread
    /// and on threads of their own (tests and proofs).
    pub fn wait_idle(&self) {
        self.wait_idle_queue();
        let until = std::time::Instant::now() + Duration::from_secs(20);
        while self.inner.aside.load(Ordering::SeqCst) > 0 && std::time::Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Waits until the page's own thread has run every job asked for so far
    /// (not what runs on threads of its own, such as an open picker).
    fn wait_idle_queue(&self) {
        let (done, wait) = mpsc::channel::<()>();
        self.send(Box::new(move || {
            let _ = done.send(());
        }));
        let _ = wait.recv_timeout(Duration::from_secs(20));
    }

    /// The page opened, or Refresh: the stored settings, replacements.txt
    /// and the suggestions.
    pub fn start(&self) {
        self.run(|this| {
            // A save refused after the last page closed shows on the error
            // line, as a refused save does on an open page.
            if let Some(message) = this.inner.worker.take_left() {
                this.change(|m| m.error = Some(message));
            }
            match this.inner.engine.settings() {
                Ok(settings) => this.change(|m| m.follow(settings)),
                Err(error) => {
                    log::warn!("Words could not read the settings ({})", error.code);
                    this.change(|m| m.error = Some(error_text(&error)));
                }
            }
            this.read_replacements();
            this.read_review();
        });
    }

    /// replacements.txt again (the window came to the front, as today's
    /// page reads it again on `focus`). A failure keeps the rows shown and
    /// is said under them until a read works again.
    pub fn refresh_replacements(&self) {
        self.run(|this| this.read_replacements());
    }

    fn read_replacements(&self) {
        let answer = self.inner.engine.replacements();
        if let Err(error) = &answer {
            log::warn!("Words could not read replacements.txt ({})", error.code);
        }
        self.change(|m| m.replacements_answer(answer));
    }

    fn read_review(&self) {
        let answer = self.inner.reviews.read(self.inner.engine.as_ref());
        self.change(|m| m.suggestions.answer(answer));
    }

    /// The suggestions again, unless a read that begins after this answers
    /// it first.
    fn refresh_review(&self) {
        let asked = self.inner.reviews.ask();
        self.run(move |this| {
            if !this.inner.reviews.is_answered(asked) {
                this.read_review();
            }
        });
    }

    /// The same after the rules changed: a decided one may no longer be a
    /// rule, and a waiting one may now change one. Nothing to do without the
    /// card, which no change of a rule brings back.
    fn rules_changed(&self) {
        if self.model().suggestions.any() {
            self.refresh_review();
        }
    }

    /// The engine's events while the page is open: the stored settings
    /// changed (another window, Models), replacements.txt changed (the
    /// engine watches it; an edit in any editor arrives within about 2 s),
    /// and an assistant suggested a replacement or one was decided. The last
    /// also changes the rules, and `ReplacementsChanged` is only sent for
    /// edits made outside Scribe.
    pub fn on_event(&self, event: &CoreEvent) {
        match event {
            CoreEvent::SettingsChanged(settings) => {
                let settings = WordsSettings::from_settings(settings);
                self.change(|m| m.follow(settings));
            }
            CoreEvent::ReplacementsChanged(info) => {
                let info = info.clone();
                self.change(|m| m.replacements_answer(Ok(info)));
                self.rules_changed();
            }
            CoreEvent::SuggestionsChanged { .. } => {
                self.refresh_replacements();
                self.refresh_review();
            }
            CoreEvent::AssistantActivity(activity) if activity.action == Action::Suggested => {
                self.refresh_review();
            }
            _ => {}
        }
    }

    // ---- suggestions ----

    /// Scrolls to the Suggestions card, for the Assistants page's Review
    /// button (`window::Inner::review_suggestions`). With nothing waiting it
    /// shows what was decided.
    pub fn show_suggestions(&self) {
        self.change(|m| m.suggestions.show());
    }

    /// A suggestion was ticked or unticked.
    pub fn tick_suggestion(&self, id: &str, on: bool) {
        self.change(|m| m.suggestions.tick(id, on));
    }

    /// Show examples or Hide examples.
    pub fn show_examples(&self, id: &str, on: bool) {
        self.change(|m| m.suggestions.show_examples(id, on));
    }

    /// "Show n more".
    pub fn show_all_suggestions(&self) {
        self.change(|m| m.suggestions.show_all());
    }

    /// The decided ones opened or closed.
    pub fn open_decided(&self, open: bool) {
        self.quietly(|m| m.suggestions.open_decided(open));
    }

    /// Approve: the ticked ones become replacements.
    pub fn approve_ticked(&self) {
        self.decide(self.change(|m| m.suggestions.decide(Choice::Approve)));
    }

    /// Turn down: the ones ticked.
    pub fn turn_down_ticked(&self) {
        self.decide(self.change(|m| m.suggestions.decide(Choice::TurnDown)));
    }

    /// "Turn it back on".
    pub fn turn_back_on(&self, id: &str) {
        self.decide(self.change(|m| m.suggestions.turn_back_on(id)));
    }

    fn decide(&self, decide: Option<Decide>) {
        let Some(decide) = decide else { return };
        let page = self.downgrade();
        let reviews = self.inner.reviews.clone();
        let (choice, ids) = (decide.choice, decide.ids.clone());
        self.act(
            move |engine| {
                let done = match choice {
                    Choice::Approve => engine.approve(&ids).map(Some),
                    Choice::TurnDown => engine.turn_down(&ids).map(|()| None),
                };
                if let Err(error) = &done {
                    log::warn!("Could not decide on suggestions ({})", error.code);
                }
                // With the answer, so the rows and the buttons change at
                // once. Also after an error: some may be rules by then.
                let review = page.upgrade().is_some().then(|| reviews.read(engine));
                (done, review)
            },
            move |this, (done, review)| {
                this.change(|m| {
                    m.suggestions
                        .done(&decide, done.as_ref().map(Option::as_ref));
                    if let Ok(Some(approved)) = done {
                        m.replacements_answer(Ok(approved.info));
                    }
                    if let Some(review) = review {
                        m.suggestions.answer(review);
                    }
                });
            },
        );
    }

    // ---- settings ----

    fn save(&self, save: Option<Save>) {
        let Some(save) = save else {
            // Nothing to save; the controls show the model again.
            self.change(|_| ());
            return;
        };
        let patch = save.patch.clone();
        let page = self.downgrade();
        let worker = self.inner.worker.clone();
        self.act(
            move |engine| {
                let answer = save_patch(engine, &patch);
                // A refused save puts the old value back; a change another
                // window made while it ran was not followed then (the
                // save's answer was to come), so the settings are read
                // again.
                let mut stored = None;
                if let Err(error) = &answer {
                    if page.upgrade().is_none() {
                        worker.leave_behind(&patch, error);
                    } else {
                        log::warn!("Could not save {} ({})", patch.key(), error.code);
                        stored = engine.settings().ok();
                    }
                }
                (answer, stored)
            },
            move |this, (answer, stored)| {
                let pending = this.change(|m| {
                    let pending = m.saved(&save, answer);
                    if let Some(stored) = stored {
                        m.follow(stored);
                    }
                    pending
                });
                if pending {
                    this.save(this.change(|m| m.leave_vocabulary()));
                    this.save(this.change(|m| m.leave_filler_words()));
                    this.save(this.change(|m| m.waiting_pause()));
                }
            },
        );
    }

    /// Custom words were typed in.
    pub fn edit_vocabulary(&self, text: &str) {
        let text = text.to_string();
        self.change(|m| m.vocabulary = text);
    }

    /// Custom words lost the focus.
    pub fn leave_vocabulary(&self) {
        self.save(self.change(|m| m.leave_vocabulary()));
    }

    /// "Write it as a sentence".
    pub fn as_sentence(&self) {
        self.save(self.change(|m| m.as_sentence()));
    }

    /// "Keep what fits".
    pub fn keep_what_fits(&self) {
        self.save(self.change(|m| m.keep_what_fits()));
    }

    /// Remove filler words was flipped.
    pub fn flip_filler(&self, on: bool) {
        self.save(self.change(|m| m.save(Patch::FillerOn(on))));
    }

    /// The filler words field was typed in.
    pub fn edit_filler_words(&self, text: &str) {
        let text = text.to_string();
        self.quietly(|m| m.filler_words = text);
    }

    /// The filler words field lost the focus.
    pub fn leave_filler_words(&self) {
        self.save(self.change(|m| m.leave_filler_words()));
    }

    /// The pause field was typed in (only its digits stay).
    pub fn edit_pause(&self, text: &str) {
        self.change(|m| m.type_pause(text));
    }

    /// Enter in the pause field, or it lost the focus.
    pub fn commit_pause(&self) {
        self.save(self.change(|m| m.commit_pause()));
    }

    /// A row's "More" opened.
    pub fn open_more(&self, more: More) {
        self.change(|m| {
            if !m.more.contains(&more) {
                m.more.push(more);
            }
        });
    }

    /// The Advanced disclosure opened or closed.
    pub fn set_advanced(&self, open: bool) {
        self.quietly(|m| m.advanced = open);
        // Closing takes the pause field away without its losing the focus:
        // what was typed in it commits, as today's field does on blur, and
        // never waits half-typed for the next opening.
        if !open {
            self.commit_pause();
        }
    }

    /// Refresh on the error line: the settings and the file again.
    pub fn retry(&self) {
        self.start();
    }

    // ---- replacements ----

    pub fn edit_heard(&self, text: &str) {
        let text = text.to_string();
        self.change(|m| m.heard = text);
    }

    pub fn edit_written(&self, text: &str) {
        let text = text.to_string();
        self.change(|m| m.written = text);
    }

    /// Find was typed in.
    pub fn edit_query(&self, text: &str) {
        let text = text.to_string();
        self.change(|m| m.query = text);
    }

    /// Add (or Enter in the form).
    pub fn add_one(&self) {
        if let Some(rows) = self.change(|m| m.add_one()) {
            self.add(rows, false);
        }
    }

    /// "Add n" under the paste box.
    pub fn add_pasted(&self) {
        if let Some(rows) = self.change(|m| m.add_pasted()) {
            self.add(rows, true);
        }
    }

    fn add(&self, rows: Vec<TextReplacement>, pasted: bool) {
        self.act(
            move |engine| {
                let answer = engine.add(&rows);
                if let Err(error) = &answer {
                    log::warn!("Could not add replacements ({})", error.code);
                }
                answer
            },
            move |this, answer| {
                this.change(|m| m.added(pasted, answer));
                this.rules_changed();
            },
        );
    }

    /// A row's remove button: the row as the list shows it.
    pub fn remove(&self, row: TextReplacement) {
        self.change(|m| m.start_remove());
        self.act(
            move |engine| engine.remove(&row),
            |this, answer| {
                this.change(|m| m.replacements_answer(answer));
                this.rules_changed();
            },
        );
    }

    /// Open file.
    pub fn open_file(&self) {
        self.act(
            |engine| engine.open_file(),
            |this, answer| {
                if let Err(error) = answer {
                    log::warn!("Open file failed ({})", error.code);
                    this.change(|m| m.replacements_error = Some(error_text(&error)));
                }
            },
        );
    }

    /// Copy all: every replacement as "heard -> written" lines, then
    /// "Copied" for a moment. A refused clipboard does nothing more.
    pub fn copy_all(&self) {
        let text = format_replacement_lines(&self.model().info.map(|i| i.rows).unwrap_or_default());
        // A thread that cannot start is logged in `aside`; Copy all then
        // shows no "Copied", as today's when the clipboard refuses.
        let _ = self.aside(
            "words-copy",
            move |engine| engine.copy_text(&text),
            |this, answer| this.copied(answer),
        );
    }

    fn copied(&self, answer: Result<(), scribe_core::error::CommandError>) {
        let this = self;
        match answer {
            Ok(()) => {
                let moment = this.change(|m| {
                    let moment = m.copied.map_or(1, |n| n + 1);
                    m.copied = Some(moment);
                    moment
                });
                let weak = this.downgrade();
                let _ = crate::jobs::after("words-copied", COPIED_FOR, move || {
                    if let Some(this) = weak.upgrade() {
                        this.change(|m| {
                            if m.copied == Some(moment) {
                                m.copied = None;
                            }
                        });
                    }
                });
            }
            Err(error) => log::warn!("Copy all failed ({})", error.code),
        }
    }

    /// Format: the guide's dialog.
    pub fn set_format_open(&self, open: bool) {
        self.change(|m| m.format_open = open);
    }

    /// The guide's "Full guide" link. A failure is only logged, as today's.
    pub fn full_guide(&self) {
        self.act(
            |engine| {
                if let Err(error) = engine.open_guide() {
                    log::warn!("The replacements guide did not open ({})", error.code);
                }
            },
            |_, ()| {},
        );
    }

    /// Paste a list: the paste box, empty.
    pub fn paste_list(&self) {
        self.change(|m| m.importing = Some(String::new()));
    }

    /// The paste box was typed in.
    pub fn edit_paste(&self, text: &str) {
        let text = text.to_string();
        self.change(|m| m.importing = Some(text));
    }

    /// Cancel under the paste box.
    pub fn cancel_paste(&self) {
        self.change(|m| m.importing = None);
    }

    /// Import file: the picked file's text in the paste box.
    /// `parent` is the main window's handle, which owns the picker. A click
    /// while the picker is open does nothing.
    pub fn import_file(&self, parent: Option<isize>) {
        if self.inner.picking.swap(true, Ordering::SeqCst) {
            return;
        }
        let picking = self.inner.picking.clone();
        let started = self.aside(
            "words-picker",
            move |engine| {
                let answer = engine.pick_list_file(parent);
                picking.store(false, Ordering::SeqCst);
                answer
            },
            |this, answer| match answer {
                Ok(Some(text)) => this.change(|m| m.importing = Some(text)),
                Ok(None) => {}
                Err(error) => {
                    // The message names the file: it stays on screen only.
                    log::warn!("Import file failed ({})", error.code);
                    this.change(|m| m.replacements_error = Some(error_text(&error)));
                }
            },
        );
        if !started {
            // No picker opened, so the next click may try again.
            self.inner.picking.store(false, Ordering::SeqCst);
            self.change(|m| m.replacements_error = Some(PICKER_FAILED.to_string()));
        }
    }

    /// A scene's own state, for pictures: the paste box, Advanced, the
    /// format guide, and the Suggestions card's ticks, examples and decided
    /// ones (once the page has read them).
    pub fn stage(&self, scene: &fixtures::Scene) {
        self.change(|m| {
            m.advanced = scene.advanced;
            m.importing = scene.paste.map(str::to_string);
            m.format_open = scene.format;
        });
        let (ticked, examples, decided) = (scene.ticked, scene.examples, scene.decided);
        self.run(move |this| {
            this.change(|m| {
                for id in ticked {
                    m.suggestions.tick(id, true);
                }
                for id in examples {
                    m.suggestions.show_examples(id, true);
                }
                m.suggestions.open_decided(decided);
            });
        });
    }

    /// The page is closing: what was typed and not saved is saved, after
    /// what was asked before, even though the page is gone by then.
    pub fn close(&self) {
        let unsaved = self.model().unsaved();
        if unsaved.is_empty() {
            return;
        }
        let engine = self.inner.engine.clone();
        let worker = self.inner.worker.clone();
        self.send(Box::new(move || {
            for patch in unsaved {
                if let Err(error) = save_patch(engine.as_ref(), &patch) {
                    worker.leave_behind(&patch, &error);
                }
            }
        }));
    }
}

/// A proof run's `words …` request (`--frame-proof`, `window::REQUEST_FILE`)
/// on the fixture engine, and the page while it is open:
///
/// - `scene <name>`: the scene's settings and file (`fixtures::scene`); the
///   window opens the page afresh and stages it ([`WordsController::stage`]);
/// - `fail <message>`: the next command fails;
/// - `picked none|file`: Import file's picker is canceled, or hands over
///   [`fixtures::PICKED_FILE`];
/// - `outside`: replacements.txt edited in another program (a row added,
///   line 3 unreadable), as the engine's watcher reports it;
/// - `parakeet on|off`: the speech model changed on another page;
/// - `suggest`: an assistant suggests one more, as the engine reports it.
///
/// Returns the scene asked for.
pub fn proof_request(
    fixture: &fixtures::FixtureWords,
    page: Option<&WordsController>,
    args: &[&str],
) -> Option<fixtures::Scene> {
    match args {
        ["scene", name] => match fixtures::scene(name) {
            Some(scene) => {
                fixture.set_scene(&scene);
                return Some(scene);
            }
            None => log::warn!("Proof run: no Words scene {name}"),
        },
        ["fail", words @ ..] => fixture.fail_next(&words.join(" ")),
        ["picked", which] => {
            fixture.set_picked((*which != "none").then_some(fixtures::PICKED_FILE))
        }
        ["outside"] => {
            let mut info = fixture.info();
            info.rows.push(TextReplacement {
                from: "view ex".into(),
                to: "Vue X".into(),
            });
            info.skipped_lines = vec![3];
            fixture.set_info(info.clone());
            if let Some(page) = page {
                page.on_event(&CoreEvent::ReplacementsChanged(info));
            }
        }
        ["parakeet", on] => {
            let settings = WordsSettings {
                parakeet: *on == "on",
                ..fixture.stored()
            };
            fixture.set_settings(settings.clone());
            if let Some(page) = page {
                page.on_event(&CoreEvent::SettingsChanged(fixtures::app_settings(
                    &settings,
                )));
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        ["suggest"] => {
            let waiting = fixture.suggest(fixtures::reviews::newcomer());
            if let Some(page) = page {
                page.on_event(&CoreEvent::SuggestionsChanged { waiting });
            }
        }
        _ => log::warn!("Proof run: no such Words request: {}", args.join(" ")),
    }
    None
}
