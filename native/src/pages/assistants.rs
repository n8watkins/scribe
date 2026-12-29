//! The Assistants page (`docs/ASSISTANT-ACCESS.md`, section 7): connect
//! Claude, Codex and others on this PC, decide what each may read, see what
//! it did, undo a note it saved, and disconnect it.
//!
//! - `setup`: the texts the user pastes, one per assistant.
//! - `engine`: what the page asks of the engine, the trait and the real one.
//! - `model`: what the page shows, in the design's words.
//! - `fixtures`: a fixture engine for the proofs; no assistant is added, no
//!   note deleted and nothing copied for real.
//! - `show`: the model handed to Slint (`ui/pages/assistants.slint`) and its
//!   controls wired back.
//!
//! [`AssistantsController`] holds the model and runs every engine call on
//! one thread, in order. The window builds one when the page opens and drops
//! it when the page or the window closes; what was already asked of the
//! engine still reaches it then. No timer runs: the page reads again when
//! the engine says something changed and when the window comes to the front.

pub mod engine;
pub mod fixtures;
pub mod model;
pub mod setup;
pub mod show;
#[cfg(test)]
mod tests;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use scribe_core::{assistants::Level, error::CommandError, events::CoreEvent};

use engine::{AssistantsEngine, What};
use model::{Ask, AssistantsModel, LINES, Purpose, error_text, shorten};
use setup::Kind;

use crate::jobs;
use crate::pages::history::model::Zone;
use crate::pages::history::outstanding::Outstanding;

type Hook = Arc<dyn Fn() + Send + Sync>;
type Job = Box<dyn FnOnce() + Send>;

/// The key the open dialog made, for "Copy again". It goes with the dialog;
/// the engine keeps only its hash. No `Debug`, so nothing can log it.
struct Made {
    kind: Kind,
    key: String,
}

struct Inner {
    engine: Arc<dyn AssistantsEngine>,
    model: Mutex<AssistantsModel>,
    made: Mutex<Option<Made>>,
    changed: Mutex<Option<Hook>>,
    jobs: Mutex<jobs::Sender<Job>>,
    /// A read is queued: events that come before it need no other.
    reading: AtomicBool,
    /// The undos asked for and not done yet, which a quit waits for.
    deletes: Outstanding,
}

/// The page's state and the engine behind it. Clones share one state.
#[derive(Clone)]
pub struct AssistantsController {
    inner: Arc<Inner>,
}

/// See [`AssistantsController::downgrade`].
#[derive(Clone)]
pub struct WeakAssistants(Weak<Inner>);

impl WeakAssistants {
    pub fn upgrade(&self) -> Option<AssistantsController> {
        self.0.upgrade().map(|inner| AssistantsController { inner })
    }
}

/// What a job reaches: the engine, held, so that a job asked for before the
/// page closed still runs; and the page, if it is still open.
struct Task {
    engine: Arc<dyn AssistantsEngine>,
    page: Weak<Inner>,
}

impl Task {
    /// Changes what the page shows, if it is still open.
    fn change<R>(&self, edit: impl FnOnce(&mut AssistantsModel) -> R) -> Option<R> {
        self.page
            .upgrade()
            .map(|inner| AssistantsController { inner }.change(edit))
    }

    /// Reads the assistants and the activity and shows them.
    fn read(&self) {
        let Some(lines) = self.page.upgrade().map(|inner| {
            // From here on another event needs another read.
            inner.reading.store(false, Ordering::SeqCst);
            lock(&inner.model).lines
        }) else {
            return;
        };
        match self.engine.read(lines) {
            Ok(listed) => {
                self.change(|m| m.listed = Some(listed));
            }
            Err(error) => {
                log::warn!("Could not read the assistants ({})", error.code);
                self.failed(&error);
            }
        }
    }

    fn failed(&self, error: &CommandError) {
        self.change(|m| m.error = Some(error_text(error)));
    }

    /// The setup text to the clipboard, with a key the page has just made or
    /// still has. The answer goes to the dialog.
    fn copy(&self, kind: Kind, key: &str) {
        let answer = self.engine.copy_setup(kind, key);
        if let Err(error) = &answer {
            log::warn!("Could not copy an assistant's setup ({})", error.code);
        }
        self.change(|m| {
            if let Some(dialog) = &mut m.dialog {
                dialog.busy = false;
                dialog.copied = answer.is_ok();
                dialog.error = answer.err().map(|error| error_text(&error));
            }
        });
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl AssistantsController {
    pub fn new(engine: Arc<dyn AssistantsEngine>, zone: Zone) -> Self {
        Self::keeping(engine, zone, Outstanding::default())
    }

    /// The page with the window's `deletes`, which every opening shares.
    pub fn keeping(engine: Arc<dyn AssistantsEngine>, zone: Zone, deletes: Outstanding) -> Self {
        let (send, receive) = jobs::channel::<Job>();
        if let Err(error) = jobs::serve("assistants", receive, |job| job()) {
            log::warn!("The Assistants page's thread could not start: {error}");
        }
        Self {
            inner: Arc::new(Inner {
                engine,
                model: Mutex::new(AssistantsModel::new(zone)),
                made: Mutex::new(None),
                changed: Mutex::new(None),
                jobs: Mutex::new(send),
                reading: AtomicBool::new(false),
                deletes,
            }),
        }
    }

    /// A handle that does not keep the page alive.
    pub fn downgrade(&self) -> WeakAssistants {
        WeakAssistants(Arc::downgrade(&self.inner))
    }

    /// Called (on any thread) each time what the page shows changed.
    pub fn on_change(&self, hook: impl Fn() + Send + Sync + 'static) {
        *lock(&self.inner.changed) = Some(Arc::new(hook));
    }

    pub fn model(&self) -> AssistantsModel {
        lock(&self.inner.model).clone()
    }

    fn change<R>(&self, edit: impl FnOnce(&mut AssistantsModel) -> R) -> R {
        let result = edit(&mut lock(&self.inner.model));
        let hook = lock(&self.inner.changed).clone();
        if let Some(hook) = hook {
            hook();
        }
        result
    }

    /// Runs `job` on the page's thread, after what was asked before.
    fn run(&self, job: impl FnOnce(&Task) + Send + 'static) {
        let task = Task {
            engine: self.inner.engine.clone(),
            page: Arc::downgrade(&self.inner),
        };
        if lock(&self.inner.jobs)
            .send(Box::new(move || job(&task)))
            .is_err()
        {
            log::warn!("The Assistants page's thread is gone; an action was dropped");
        }
    }

    /// Waits until every job queued so far has run (tests and proofs).
    pub fn wait_idle(&self) {
        let (done, wait) = std::sync::mpsc::channel::<()>();
        self.run(move |_| {
            let _ = done.send(());
        });
        let _ = wait.recv_timeout(Duration::from_secs(20));
    }

    /// The page opened.
    pub fn start(&self) {
        let (weak, deletes) = (self.downgrade(), self.inner.deletes.clone());
        self.run(move |_| {
            // An undo that ends from here on is heard, after this read; one
            // that ended before is in it, or left its failure.
            deletes.opened(move |error| weak.upgrade().is_some_and(|page| page.settled(error)));
        });
        self.refresh();
        let deletes = self.inner.deletes.clone();
        self.run(move |task| {
            if let Some(error) = deletes.take_left() {
                task.change(|m| m.error = Some(error));
            }
        });
    }

    /// Reads again, once for all that asked before the read begins.
    pub fn refresh(&self) {
        if !self.inner.reading.swap(true, Ordering::SeqCst) {
            self.run(Task::read);
        }
    }

    /// The error line's Refresh.
    pub fn retry(&self) {
        self.change(|m| m.error = None);
        self.refresh();
    }

    /// "Show more" under the activity.
    pub fn show_more(&self) {
        self.change(|m| m.lines += LINES);
        self.refresh();
    }

    /// The engine's events while the page is open. One can arrive on the
    /// page's own thread, so this only queues.
    pub fn on_event(&self, event: &CoreEvent) {
        if matches!(
            event,
            CoreEvent::AssistantsChanged | CoreEvent::AssistantActivity(_)
        ) {
            self.refresh();
        }
    }

    // ---- the dialog ----

    /// "Add assistant".
    pub fn open_add(&self) {
        self.change(|m| m.open_dialog(Purpose::Add));
    }

    /// "Copy setup" beside an assistant that is still waiting: only a new
    /// key can be copied, so the dialog asks for that.
    pub fn open_new_key(&self, id: &str) {
        self.change(|m| {
            if let Some(name) = m.assistant(id).map(|a| a.name.clone()) {
                m.open_dialog(Purpose::NewKey {
                    id: id.into(),
                    name,
                });
            }
        });
    }

    pub fn choose_kind(&self, kind: Kind) {
        self.change(|m| m.choose_kind(kind));
    }

    pub fn type_name(&self, name: &str) {
        self.change(|m| m.type_name(name));
    }

    /// Cancel, Done, Escape or a click beside the dialog: the key is
    /// forgotten with it.
    pub fn close_dialog(&self) {
        let closed = self.change(|m| {
            let busy = m.dialog.as_ref().is_some_and(|dialog| dialog.busy);
            if !busy {
                m.dialog = None;
            }
            !busy
        });
        if closed {
            *lock(&self.inner.made) = None;
        }
    }

    /// The dialog's main button until there is a key: "Copy setup" adds the
    /// assistant, "New key" replaces its key; both copy the setup text.
    pub fn make(&self) {
        let asked = self.change(|m| {
            let dialog = m.dialog.as_mut()?;
            if dialog.busy || dialog.made.is_some() || dialog.name.trim().is_empty() {
                return None;
            }
            dialog.busy = true;
            dialog.error = None;
            Some((dialog.purpose.clone(), dialog.kind, dialog.name.clone()))
        });
        let Some((purpose, kind, name)) = asked else {
            return;
        };
        self.run(move |task| {
            let made = task.engine.can_set_up(kind).and_then(|()| match purpose {
                Purpose::Add => task.engine.add(&name),
                Purpose::NewKey { id, .. } => task.engine.new_key(&id).map(|key| (id, key)),
            });
            let (id, key) = match made {
                Ok(made) => made,
                Err(error) => {
                    log::warn!("Could not set up an assistant ({})", error.code);
                    task.change(|m| {
                        if let Some(dialog) = &mut m.dialog {
                            dialog.busy = false;
                            dialog.error = Some(error_text(&error));
                        }
                    });
                    return;
                }
            };
            if let Some(page) = task.page.upgrade() {
                *lock(&page.made) = Some(Made {
                    kind,
                    key: key.clone(),
                });
            }
            task.change(|m| {
                if let Some(dialog) = &mut m.dialog {
                    dialog.made = Some(id);
                }
            });
            // Its row is in the list before the dialog says what to do.
            task.read();
            task.copy(kind, &key);
        });
    }

    /// "Copy again", while the dialog still has the key.
    pub fn copy_again(&self) {
        let ready = self.change(|m| match &mut m.dialog {
            Some(dialog) if !dialog.busy && dialog.made.is_some() => {
                dialog.busy = true;
                true
            }
            _ => false,
        });
        if !ready {
            return;
        }
        let weak = self.downgrade();
        self.run(move |task| {
            let made = weak.upgrade().and_then(|page| {
                lock(&page.inner.made)
                    .as_ref()
                    .map(|made| (made.kind, made.key.clone()))
            });
            if let Some((kind, key)) = made {
                task.copy(kind, &key);
            }
        });
    }

    // ---- the levels ----

    /// A level was chosen. Everything is asked about first
    /// ([`Self::take_ask`]); until it is allowed the page shows what is
    /// stored.
    pub fn choose_level(&self, id: &str, what: What, level: Level) {
        if level != Level::Everything {
            return self.set_level(id, what, level);
        }
        let Some(name) = self.model().assistant(id).map(|a| a.name.clone()) else {
            return;
        };
        let id = id.to_string();
        self.run(move |task| match task.engine.oldest(what) {
            Ok(oldest) => {
                task.change(|m| {
                    let oldest = oldest.map(|at| m.local_day(at));
                    m.ask = Some(Ask {
                        id,
                        name,
                        what,
                        oldest,
                    });
                });
            }
            Err(error) => {
                log::warn!("Could not read the oldest entry ({})", error.code);
                task.failed(&error);
            }
        });
    }

    /// The question waiting for its dialog, once.
    pub fn take_ask(&self) -> Option<Ask> {
        lock(&self.inner.model).ask.take()
    }

    /// Stores a level: at once for a lower one, after "Allow" for
    /// Everything.
    pub fn set_level(&self, id: &str, what: What, level: Level) {
        let changed = self.change(|m| {
            m.notice = None;
            m.set_level(id, what, level)
        });
        if !changed {
            return;
        }
        let id = id.to_string();
        self.run(move |task| {
            if let Err(error) = task.engine.set_level(&id, what, level) {
                log::warn!("Could not change an assistant's access ({})", error.code);
                task.failed(&error);
                // The page showed it already.
                task.read();
            }
        });
    }

    // ---- the rows' buttons ----

    /// "Disconnect" in the dialog; `done` closes it, also when the page
    /// closed meanwhile.
    pub fn disconnect(&self, id: &str, done: impl FnOnce() + Send + 'static) {
        let name = self.change(|m| {
            let name = m.assistant(id).map(|a| a.name.clone())?;
            m.leaving.push(id.into());
            m.error = None;
            m.notice = None;
            Some(name)
        });
        let Some(name) = name else {
            done();
            return;
        };
        let id = id.to_string();
        self.run(move |task| {
            let answer = task.engine.disconnect(&id);
            task.read();
            task.change(|m| {
                m.leaving.retain(|leaving| *leaving != id);
                match &answer {
                    Ok(()) => m.notice = Some(format!("{} is disconnected.", shorten(&name, 40))),
                    Err(error) => m.error = Some(error_text(error)),
                }
            });
            if let Err(error) = answer {
                log::warn!("Could not disconnect an assistant ({})", error.code);
            }
            done();
        });
    }

    /// "Open" beside a saved note.
    pub fn open_note(&self, note: &str) {
        let note = note.to_string();
        self.change(|m| m.error = None);
        self.run(move |task| {
            if let Err(error) = task.engine.open_note(&note) {
                log::warn!("Could not open an assistant's note ({})", error.code);
                task.failed(&error);
                // It may be gone.
                task.read();
            }
        });
    }

    /// "Undo" beside a saved note.
    pub fn undo(&self, line: i64) {
        let asked = self.change(|m| {
            let activity = m
                .listed
                .as_ref()?
                .activity
                .iter()
                .map(|line| &line.activity)
                .find(|activity| activity.id == line)?;
            let note = activity.note_id.clone()?;
            if m.undoing.contains(&line) {
                return None;
            }
            m.undoing.push(line);
            m.error = None;
            Some(note)
        });
        let Some(note) = asked else {
            return;
        };
        let deletes = self.inner.deletes.clone();
        let running = deletes.begin("an undo on Assistants");
        self.run(move |task| {
            let _running = running;
            let answer = task.engine.undo_note(&note);
            if let Err(error) = &answer {
                log::warn!("Could not remove an assistant's note ({})", error.code);
            }
            task.read();
            let error = answer
                .as_ref()
                .err()
                .map(|error| format!("The note could not be removed. {}", error_text(error)));
            let open = task.change(|m| {
                m.undoing.retain(|undoing| *undoing != line);
                match answer {
                    Ok(undone) => m.undone.push((line, undone)),
                    Err(_) => m.error = error.clone(),
                }
            });
            if open.is_none() {
                deletes.settled(error);
            }
        });
    }

    /// An undo that an earlier opening asked for ended. False when this page
    /// cannot say it.
    fn settled(&self, error: Option<String>) -> bool {
        let (weak, deletes) = (self.downgrade(), self.inner.deletes.clone());
        let engine = self.inner.engine.clone();
        let show: Job = Box::new(move || {
            let Some(page) = weak.upgrade() else {
                // Closed before its turn: the next opening is told.
                return deletes.settled(error);
            };
            Task {
                engine,
                page: weak.0,
            }
            .read();
            if error.is_some() {
                page.change(|m| m.error = error);
            }
        });
        lock(&self.inner.jobs).send(show).is_ok()
    }
}
