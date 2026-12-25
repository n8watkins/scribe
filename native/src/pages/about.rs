//! The About page (Stage 4 of `docs/NATIVE-PHASE3.md`): today's `AboutView`
//! (`app/src/views/About.tsx`) with its four tabs, the release history
//! (`ReleaseHistory` in `ReleaseNotes.tsx`) and Copy diagnostics
//! (`CopyDiagnostics.tsx`), on the real engine.
//!
//! - `engine`: what the page asks of the engine, the trait and the real one.
//! - `model`: what the page shows: the tab, the releases, the copy's state.
//! - `fixtures`: a fixture engine for the proofs; nothing real is read.
//! - `show`: the model handed to Slint (`ui/pages/about.slint`) and the
//!   page's buttons wired back.
//!
//! The release notes are drawn by the update screens' notes
//! (`ui/update/`), from `update_view`'s parsing.
//!
//! [`AboutController`] holds the model and runs every engine call on one
//! thread of its own, in order, so the interface never waits on the engine;
//! a clipboard write goes on a thread of its own besides, so another
//! program holding the clipboard never holds up the page's other calls.
//! The window builds one when About opens (a fresh page, on App details
//! unless it was asked for another tab) and drops it when the page or the
//! window closes.

pub mod engine;
pub mod fixtures;
pub mod model;
pub mod show;
#[cfg(test)]
mod tests;

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak, mpsc};
use std::time::Duration;

use engine::AboutEngine;
use model::{AboutModel, Tab, diagnostics_text};
use scribe_core::error::CommandError;

type Hook = Arc<dyn Fn() + Send + Sync>;
type Job = Box<dyn FnOnce() + Send>;

/// The longest [`AboutController::wait_idle`] waits.
const IDLE_WAIT: Duration = Duration::from_secs(20);

struct Inner {
    engine: Arc<dyn AboutEngine>,
    model: Mutex<AboutModel>,
    changed: Mutex<Option<Hook>>,
    jobs: Mutex<mpsc::Sender<Job>>,
    /// How long "Copied" shows (`model::COPIED_FOR`; a test gives its own).
    copied_for: Duration,
    /// The clipboard writes under way, each on a thread of its own.
    clipboard: Arc<Busy>,
}

/// A count of writes under way that a test or a proof can wait out.
#[derive(Default)]
struct Busy {
    count: Mutex<usize>,
    done: Condvar,
}

impl Busy {
    fn begin(&self) {
        *lock(&self.count) += 1;
    }

    fn end(&self) {
        let mut count = lock(&self.count);
        *count = count.saturating_sub(1);
        self.done.notify_all();
    }

    fn wait(&self, longest: Duration) {
        let count = lock(&self.count);
        let _ = self
            .done
            .wait_timeout_while(count, longest, |count| *count > 0);
    }
}

/// Runs `job`; a panic in it is logged and the page goes on (its thread
/// keeps taking jobs). `None` when it panicked.
fn contained<R>(what: &str, job: impl FnOnce() -> R) -> Option<R> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)) {
        Ok(result) => Some(result),
        Err(_) => {
            log::error!("An About page job ({what}) panicked; the page goes on");
            None
        }
    }
}

/// A copy's answer on the page, unless the page closed meanwhile (the copy
/// is made then, and there is nothing to show); whether it was copied.
fn copied(page: &WeakAbout, round: u64, answer: Result<(), CommandError>) -> bool {
    match &answer {
        Ok(()) => log::info!("Diagnostics copied"),
        Err(error) => log::warn!("Could not copy the diagnostics ({})", error.code),
    }
    let ok = answer.is_ok();
    if let Some(this) = page.upgrade() {
        this.change(|m| m.copied(round, answer));
    }
    ok
}

/// The page's state and the engine behind it. Clones share one state.
#[derive(Clone)]
pub struct AboutController {
    inner: Arc<Inner>,
}

/// See [`AboutController::downgrade`].
#[derive(Clone)]
pub struct WeakAbout(Weak<Inner>);

impl WeakAbout {
    pub fn upgrade(&self) -> Option<AboutController> {
        self.0.upgrade().map(|inner| AboutController { inner })
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl AboutController {
    pub fn new(engine: Arc<dyn AboutEngine>) -> Self {
        Self::with(engine, model::COPIED_FOR)
    }

    /// The same, with "Copied" shown for `copied_for`.
    pub fn with(engine: Arc<dyn AboutEngine>, copied_for: Duration) -> Self {
        let (send, receive) = mpsc::channel::<Job>();
        // The page's one engine thread; it ends when the controller goes.
        let spawned = std::thread::Builder::new()
            .name("about".into())
            .spawn(move || {
                for job in receive {
                    contained("a queued job", job);
                }
            });
        if let Err(error) = spawned {
            log::warn!("The About page's thread could not start: {error}");
        }
        Self {
            inner: Arc::new(Inner {
                engine,
                model: Mutex::new(AboutModel::default()),
                changed: Mutex::new(None),
                jobs: Mutex::new(send),
                copied_for,
                clipboard: Arc::default(),
            }),
        }
    }

    /// A handle that does not keep the page alive.
    pub fn downgrade(&self) -> WeakAbout {
        WeakAbout(Arc::downgrade(&self.inner))
    }

    /// Called (on any thread) each time what the page shows changed.
    pub fn on_change(&self, hook: impl Fn() + Send + Sync + 'static) {
        *lock(&self.inner.changed) = Some(Arc::new(hook));
    }

    pub fn model(&self) -> AboutModel {
        lock(&self.inner.model).clone()
    }

    fn change<R>(&self, edit: impl FnOnce(&mut AboutModel) -> R) -> R {
        let result = edit(&mut lock(&self.inner.model));
        let hook = lock(&self.inner.changed).clone();
        if let Some(hook) = hook {
            hook();
        }
        result
    }

    /// Runs `job` on the page's engine thread, after what was asked before.
    /// The job holds the engine itself, so what the user asked for (a copy,
    /// a link) still happens when the page closes before it runs, as a
    /// promise of today's page goes on after it unmounts; only what it
    /// shows needs the page, through the weak handle.
    fn run(&self, job: impl FnOnce(&Arc<dyn AboutEngine>, &WeakAbout) + Send + 'static) {
        let engine = self.inner.engine.clone();
        let page = self.downgrade();
        let sent = lock(&self.inner.jobs).send(Box::new(move || job(&engine, &page)));
        if sent.is_err() {
            log::warn!("The About page's thread is gone; an action was dropped");
        }
    }

    /// Waits until every job asked for so far has run, and every clipboard
    /// write they started (tests and proofs).
    pub fn wait_idle(&self) {
        let (done, wait) = mpsc::channel::<()>();
        self.run(move |_, _| {
            let _ = done.send(());
        });
        let _ = wait.recv_timeout(IDLE_WAIT);
        self.inner.clipboard.wait(IDLE_WAIT);
    }

    /// The page opened: the version, and the releases if it opened on
    /// Release notes (else when that tab is first shown).
    pub fn start(&self) {
        self.run(|engine, page| {
            let version = engine.version();
            if let Some(page) = page.upgrade() {
                page.change(|m| m.version_read(version));
            }
        });
        self.read_notes_if_asked();
    }

    /// A tab was chosen (a click, the arrow keys, the "What's new" line).
    pub fn set_tab(&self, tab: Tab) {
        self.change(|m| m.tab = tab);
        self.read_notes_if_asked();
    }

    /// Reads and parses the changelog the first time Release notes is the
    /// tab: the other tabs never show it, and parsing every release (and
    /// keeping it) on each opening of App details cost memory for nothing.
    fn read_notes_if_asked(&self) {
        if !self.change(AboutModel::ask_notes) {
            return;
        }
        self.run(|engine, page| {
            let changelog = engine.changelog();
            if let Some(page) = page.upgrade() {
                page.change(|m| m.notes_loaded(&changelog));
            }
        });
    }

    /// Copy diagnostics: the report on the clipboard, "Copied" for 2.5 s,
    /// or the reason under the button.
    pub fn copy_diagnostics(&self) {
        let Some(round) = self.change(AboutModel::begin_copy) else {
            return;
        };
        let copied_for = self.inner.copied_for;
        let clipboard = self.inner.clipboard.clone();
        self.run(move |engine, page| {
            // A panic reading the report fails this copy, as an error would,
            // and never leaves it "Copying".
            let report = contained("reading the diagnostics", || engine.diagnostics())
                .unwrap_or_else(|| {
                    Err(CommandError::new(
                        "diagnostics_failed",
                        "Could not collect the diagnostics.",
                    ))
                });
            // The clipboard on a thread of its own (another program can hold
            // it open), so the page's other jobs never wait behind it.
            let engine = engine.clone();
            let page = page.clone();
            clipboard.begin();
            let busy = clipboard.clone();
            let shown = page.clone();
            let spawned = std::thread::Builder::new()
                .name("about-clipboard".into())
                .spawn(move || {
                    // A panic in the clipboard write fails this copy, as
                    // an error would, and never leaves it "Copying".
                    let answer = contained("the clipboard write", || {
                        report.and_then(|report| engine.copy_text(&diagnostics_text(&report)))
                    })
                    .unwrap_or_else(|| {
                        Err(CommandError::new(
                            "clipboard_write_failed",
                            "Could not write the clipboard.",
                        ))
                    });
                    let copied = copied(&page, round, answer);
                    busy.end();
                    if copied {
                        std::thread::sleep(copied_for);
                        if let Some(this) = page.upgrade() {
                            this.change(|m| m.copied_shown(round));
                        }
                    }
                });
            if let Err(error) = spawned {
                let error = CommandError::new(
                    "clipboard_write_failed",
                    format!("Could not write the clipboard. {error}"),
                );
                copied(&shown, round, Err(error));
                clipboard.end();
            }
        });
    }

    /// "Releases on GitHub": the releases page in the browser. A failure is
    /// only logged, as today's (`.catch(() => {})`).
    pub fn open_releases(&self) {
        self.open(model::RELEASES_URL);
    }

    /// The Slint attribution: Slint's site in the browser.
    pub fn open_slint(&self) {
        self.open(model::SLINT_URL);
    }

    fn open(&self, url: &'static str) {
        self.run(move |engine, _| {
            if let Err(error) = engine.open_url(url) {
                log::warn!("Could not open {url} ({})", error.code);
            }
        });
    }
}
