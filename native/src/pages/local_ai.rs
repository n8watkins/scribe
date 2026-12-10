//! The Local AI page (Stage 4 of `docs/NATIVE-PHASE3.md`): today's
//! `LocalAiPage` (`app/src/views/pages.tsx`), its "Local AI server" card
//! (`LocalAiSettings` with `LlmConnectionCard`, `views/Settings.tsx`)
//! beside the "What it powers" card over the Transform selection card
//! (`TransformSelectionPanel.tsx`), on the real engine.
//!
//! - `engine`: what the page asks of the engine, the trait and the real one.
//! - `model`: what the page shows and how each action changes it, as today's.
//! - `fixtures`: a fixture engine for the proofs; no server is reached.
//! - `show`: the model handed to Slint (`ui/pages/local_ai.slint`) and the
//!   controls wired back.
//!
//! [`LocalAiController`] holds the model. Settings calls run in order on
//! one thread the window keeps for every opening of the page ([`Kept`]),
//! so the interface never waits on the database. "Test connection" and
//! Transform selection reach the network (and, for a transform, another
//! app), so each runs on a thread of its own, bounded by the engine's
//! timeouts: 5 seconds for the model list; for a transform, 30 for the
//! answer, after up to 5 more to ask the server which model is loaded when
//! the Model field is empty. A server that is down, slow or answers
//! nonsense never holds up the window or the page's saves. Leaving the
//! page drops what such a call answers; a transform already started still
//! finishes in the other app, as today's does when its page is left.
//!
//! The window builds a controller when Local AI opens and drops it when the
//! page or the window closes; what was typed in a field and not saved is
//! saved then ([`LocalAiController::close`]), as today's fields save on
//! unmount. Nothing typed, no prompt and no server answer is logged.

pub mod engine;
pub mod fixtures;
pub mod model;
pub mod show;
#[cfg(test)]
mod tests;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak, mpsc};
use std::time::{Duration, Instant};

use scribe_core::{error::CommandError, events::CoreEvent};

use engine::{LocalAiEngine, LocalAiSettings, Patch, Probe};
use model::{Field, LocalAiModel, More, Save, error_text};

type Hook = Arc<dyn Fn() + Send + Sync>;
type Job = Box<dyn FnOnce() + Send>;

/// A save refused after its page had closed, shown on the error line when
/// Local AI opens next, so a lost change is never silent.
type LeftBehind = Arc<Mutex<Option<String>>>;

/// What outlives one opening of Local AI, kept by the window: the settings
/// thread every opening sends its saves to, in order (a save queued as a
/// page closed runs before the next page reads the settings), and a save
/// refused after its page closed.
///
/// The thread starts when a page first needs it, as every other page's
/// does, and ends once no page holds it and what was sent has run: a
/// window that never opens Local AI has none, and a closed page leaves
/// none behind. A thread started while the last one still runs what a
/// closing page sent waits for it first, so the order holds.
#[derive(Clone, Default)]
pub struct Kept {
    thread: Arc<Mutex<Settings>>,
    left: LeftBehind,
}

/// The settings thread as [`Kept`] knows it: the pages' way to it, held
/// only by them, and the thread itself, to wait on.
#[derive(Default)]
struct Settings {
    jobs: Weak<Mutex<mpsc::Sender<Job>>>,
    last: Option<std::thread::JoinHandle<()>>,
}

impl Kept {
    pub fn new() -> Self {
        Self::default()
    }

    /// The way to the settings thread, started if no page holds it.
    fn jobs(&self) -> Arc<Mutex<mpsc::Sender<Job>>> {
        let mut thread = lock(&self.thread);
        if let Some(jobs) = thread.jobs.upgrade() {
            return jobs;
        }
        let (send, receive) = mpsc::channel::<Job>();
        let before = thread.last.take();
        let spawned = std::thread::Builder::new()
            .name("local-ai".into())
            .spawn(move || {
                // What the last opening sent runs first.
                if let Some(before) = before {
                    let _ = before.join();
                }
                // Until every page holding the way here is gone and what
                // they sent has run.
                for job in receive {
                    // A job that panics stops alone; the saves after it
                    // still run.
                    if catch_unwind(AssertUnwindSafe(job)).is_err() {
                        log::error!("A Local AI page job stopped unexpectedly");
                    }
                }
            });
        match spawned {
            Ok(handle) => thread.last = Some(handle),
            Err(error) => log::warn!("The Local AI page's thread could not start: {error}"),
        }
        let jobs = Arc::new(Mutex::new(send));
        thread.jobs = Arc::downgrade(&jobs);
        jobs
    }

    /// Whether the settings thread runs (tests).
    #[doc(hidden)]
    pub fn running(&self) -> bool {
        lock(&self.thread)
            .last
            .as_ref()
            .is_some_and(|handle| !handle.is_finished())
    }
}

struct Inner {
    engine: Arc<dyn LocalAiEngine>,
    model: Mutex<LocalAiModel>,
    changed: Mutex<Option<Hook>>,
    jobs: Arc<Mutex<mpsc::Sender<Job>>>,
    /// Calls running on threads of their own ([`LocalAiController::aside`]).
    aside: Arc<AtomicUsize>,
    left: LeftBehind,
}

/// The page's state and the engine behind it. Clones share one state.
#[derive(Clone)]
pub struct LocalAiController {
    inner: Arc<Inner>,
}

/// See [`LocalAiController::downgrade`].
#[derive(Clone)]
pub struct WeakLocalAi(Weak<Inner>);

impl WeakLocalAi {
    pub fn upgrade(&self) -> Option<LocalAiController> {
        self.0.upgrade().map(|inner| LocalAiController { inner })
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs the engine call `call`, turning a panic into a refusal the page
/// shows like any other ("Something went wrong."), so a save, a read or a
/// transform never stays half done. The log names the call only: a panic's
/// own words can quote an address or a server's answer.
fn contained<R>(
    what: &str,
    call: impl FnOnce() -> Result<R, CommandError>,
) -> Result<R, CommandError> {
    catch_unwind(AssertUnwindSafe(call)).unwrap_or_else(|_| {
        log::error!("The Local AI page's {what} stopped unexpectedly");
        Err(unexpected())
    })
}

/// The refusal a panicking call becomes.
fn unexpected() -> CommandError {
    CommandError::new("unexpected_panic", crate::friendly_error::NOTHING_TO_SHOW)
}

/// Takes one off a count of running calls when dropped, so a call that
/// panics is still counted out ([`LocalAiController::wait_idle`]).
struct CountedOut(Arc<AtomicUsize>);

impl Drop for CountedOut {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The log line of a refused save: the setting and the error's code only.
/// Never the value, and never the engine's message, which can quote it (an
/// address typed, a server's answer).
fn log_refusal(patch: &Patch, error: &CommandError, closed: bool) {
    let when = if closed { " after Local AI closed" } else { "" };
    log::warn!("Could not save {}{when} ({})", patch.key(), error.code);
}

impl LocalAiController {
    /// A page with a settings thread of its own (tests).
    pub fn new(engine: Arc<dyn LocalAiEngine>) -> Self {
        Self::keeping(engine, &Kept::new())
    }

    /// The page on the window's settings thread, with a save refused after
    /// an earlier page closed ([`Kept`]).
    pub fn keeping(engine: Arc<dyn LocalAiEngine>, kept: &Kept) -> Self {
        Self {
            inner: Arc::new(Inner {
                engine,
                model: Mutex::new(LocalAiModel::default()),
                changed: Mutex::new(None),
                jobs: kept.jobs(),
                aside: Arc::default(),
                left: kept.left.clone(),
            }),
        }
    }

    /// A handle that does not keep the page alive.
    pub fn downgrade(&self) -> WeakLocalAi {
        WeakLocalAi(Arc::downgrade(&self.inner))
    }

    /// Called (on any thread) each time what the page shows changed.
    pub fn on_change(&self, hook: impl Fn() + Send + Sync + 'static) {
        *lock(&self.inner.changed) = Some(Arc::new(hook));
    }

    pub fn model(&self) -> LocalAiModel {
        lock(&self.inner.model).clone()
    }

    fn change<R>(&self, edit: impl FnOnce(&mut LocalAiModel) -> R) -> R {
        let result = edit(&mut lock(&self.inner.model));
        let hook = lock(&self.inner.changed).clone();
        if let Some(hook) = hook {
            hook();
        }
        result
    }

    /// Changes the model without drawing it again: a field's own text,
    /// which the field already shows.
    fn quietly<R>(&self, edit: impl FnOnce(&mut LocalAiModel) -> R) -> R {
        edit(&mut lock(&self.inner.model))
    }

    fn send(&self, job: Job) {
        if lock(&self.inner.jobs).send(job).is_err() {
            log::warn!("The Local AI page's thread is gone; an action was dropped");
        }
    }

    /// Runs `call` on the page's settings thread, after what was asked
    /// before, even when the page has closed by then: the call holds the
    /// engine, so a save the page showed as done is never dropped. `then`
    /// hands the answer to the page while it is open.
    fn act<T: 'static>(
        &self,
        call: impl FnOnce(&dyn LocalAiEngine) -> T + Send + 'static,
        then: impl FnOnce(&LocalAiController, T) + Send + 'static,
    ) {
        let engine = self.inner.engine.clone();
        let weak: Weak<Inner> = Arc::downgrade(&self.inner);
        self.send(Box::new(move || {
            let answer = call(engine.as_ref());
            if let Some(inner) = weak.upgrade() {
                then(&LocalAiController { inner }, answer);
            }
        }));
    }

    /// The same on a thread of its own, for a call that reaches the network
    /// or another app, so neither the interface nor the page's saves wait
    /// on it (today's commands run on a blocking worker each). The answer
    /// reaches the page only while it is open: leaving cancels it.
    ///
    /// With `after_saves`, the thread starts once the settings thread has
    /// run every save asked for before, so a call that reads the stored
    /// settings (a transform reads the address and the model) never runs
    /// on the ones a field's save was replacing.
    fn aside<T: 'static>(
        &self,
        name: &'static str,
        after_saves: bool,
        call: impl FnOnce(&dyn LocalAiEngine) -> T + Send + 'static,
        then: impl FnOnce(&LocalAiController, T) + Send + 'static,
    ) {
        let engine = self.inner.engine.clone();
        let weak: Weak<Inner> = Arc::downgrade(&self.inner);
        let running = self.inner.aside.clone();
        running.fetch_add(1, Ordering::SeqCst);
        let start = move || {
            let counted = CountedOut(running);
            let spawned = std::thread::Builder::new()
                .name(name.into())
                .spawn(move || {
                    let _counted = counted;
                    let answer = call(engine.as_ref());
                    if let Some(inner) = weak.upgrade() {
                        then(&LocalAiController { inner }, answer);
                    }
                });
            // A thread that could not start dropped its count with it.
            if let Err(error) = spawned {
                log::warn!("The Local AI page could not start {name}: {error}");
            }
        };
        if after_saves {
            self.send(Box::new(start));
        } else {
            start();
        }
    }

    /// Waits until the page's settings thread has run every job asked for
    /// so far (not what runs on threads of its own).
    pub fn wait_saves(&self) {
        let (done, wait) = mpsc::channel::<()>();
        self.send(Box::new(move || {
            let _ = done.send(());
        }));
        let _ = wait.recv_timeout(Duration::from_secs(20));
    }

    /// Waits until every job asked for so far has run, on the page's thread
    /// and on threads of their own (tests and proofs), for at most 20
    /// seconds.
    pub fn wait_idle(&self) {
        self.wait_saves();
        let until = Instant::now() + Duration::from_secs(20);
        while self.inner.aside.load(Ordering::SeqCst) > 0 && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The page opened, or Refresh: the stored settings.
    pub fn start(&self) {
        let page = self.downgrade();
        self.act(
            move |engine| {
                // The events heard when the read is made: one heard since
                // is newer than the read (`pages::settings_sync`).
                let heard = page.upgrade().map_or(0, |page| page.model().heard());
                (heard, contained("settings read", || engine.settings()))
            },
            move |this, (heard, answer)| {
                // A save refused after the last page closed shows on the
                // error line, as a refused save does on an open page. Taken
                // here, on the settings thread, after every save sent before
                // this read: one refused while this page was opening shows
                // too. Only a page that is open takes it (`act` hands the
                // answer to an open page only).
                let left = lock(&this.inner.left).take();
                if let Some(message) = left {
                    this.change(|m| m.error = Some(message));
                }
                match answer {
                    Ok(settings) => this.change(|m| m.loaded(settings, heard)),
                    Err(error) => {
                        log::warn!("Local AI could not read the settings ({})", error.code);
                        this.change(|m| m.error = Some(error_text(&error)));
                    }
                }
            },
        );
    }

    fn save(&self, save: Option<Save>) {
        let Some(save) = save else {
            // Nothing to save; the controls show the model again.
            self.change(|_| ());
            return;
        };
        let engine = self.inner.engine.clone();
        let page = self.downgrade();
        let left = self.inner.left.clone();
        self.send(Box::new(move || {
            let answer = contained("save", || engine.patch(&save.patch));
            // One look at the page, after the call: the answer goes to it
            // while it is open, else a refusal waits for its next opening.
            // Never neither.
            match page.upgrade() {
                Some(this) => {
                    if let Err(error) = &answer {
                        log_refusal(&save.patch, error, false);
                    }
                    let again = this.change(|m| {
                        m.saved(&save, answer);
                        m.read_again()
                    });
                    if again {
                        this.start();
                    }
                }
                None => {
                    if let Err(error) = &answer {
                        log_refusal(&save.patch, error, true);
                        *lock(&left) = Some(error_text(error));
                    }
                }
            }
        }));
    }

    /// "Use local AI" was flipped.
    pub fn flip(&self, on: bool) {
        self.save(self.change(|m| m.flip(on)));
    }

    /// A text field was typed in.
    pub fn edit(&self, field: Field, text: &str) {
        self.quietly(|m| m.edit(field, text));
    }

    /// A text field lost the focus.
    pub fn leave(&self, field: Field) {
        self.save(self.change(|m| m.leave(field)));
    }

    /// A row's "More" opened.
    pub fn open_more(&self, more: More) {
        self.change(|m| {
            if !m.more.contains(&more) {
                m.more.push(more);
            }
        });
    }

    /// Refresh on the error line: the settings again.
    pub fn retry(&self) {
        self.start();
    }

    /// "Test connection": probes the stored address on a thread of its own.
    pub fn test(&self) {
        let Some(endpoint) = self.change(LocalAiModel::start_test) else {
            return;
        };
        self.aside(
            "local-ai-test",
            false,
            move |engine| {
                catch_unwind(AssertUnwindSafe(|| engine.status(&endpoint))).unwrap_or_else(|_| {
                    log::error!("The Local AI page's Test connection stopped unexpectedly");
                    Probe {
                        reachable: false,
                        endpoint,
                        models: Vec::new(),
                        error: Some(crate::friendly_error::NOTHING_TO_SHOW.to_string()),
                    }
                })
            },
            |this, probe| this.change(|m| m.tested(probe)),
        );
    }

    /// The instruction was typed in.
    pub fn edit_instruction(&self, text: &str) {
        let text = text.to_string();
        // Drawn again: the button follows whether anything is typed.
        self.change(|m| m.instruction = text);
    }

    /// The Transform selection button, or Ctrl+Enter in the instruction.
    /// It starts after the saves asked for before it (a field left by the
    /// click that pressed the button), since the engine reads the stored
    /// address and model.
    pub fn transform(&self) {
        let Some(instruction) = self.change(LocalAiModel::start_transform) else {
            return;
        };
        self.aside(
            "local-ai-transform",
            true,
            move |engine| {
                let answer = contained("transform", || engine.transform(&instruction));
                if let Err(error) = &answer {
                    // The code only: the message can quote the server.
                    log::warn!("Transform selection failed ({})", error.code);
                }
                answer
            },
            |this, answer| this.change(|m| m.transformed(answer)),
        );
    }

    /// The engine's events while the page is open: the stored settings
    /// changed (another window, the Hotkeys page).
    pub fn on_event(&self, event: &CoreEvent) {
        if let CoreEvent::SettingsChanged(settings) = event {
            let settings = LocalAiSettings::from_settings(settings);
            self.change(|m| m.follow(settings));
        }
    }

    /// The page is closing: what was typed in a field and not saved is
    /// saved, after what was asked before, even though the page is gone by
    /// then. The instruction is not a setting and goes with the page.
    pub fn close(&self) {
        let unsaved = self.model().unsaved();
        if unsaved.is_empty() {
            return;
        }
        let engine = self.inner.engine.clone();
        let left = self.inner.left.clone();
        self.send(Box::new(move || {
            for patch in unsaved {
                if let Err(error) = contained("save", || engine.patch(&patch)) {
                    log_refusal(&patch, &error, true);
                    *lock(&left) = Some(error_text(&error));
                }
            }
        }));
    }
}
