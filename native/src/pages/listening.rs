//! The Listening page: the settings of all-day listening and its first-time
//! setup (`docs/ROADMAP.md`, "Always-on listening").
//!
//! - `engine`: what the page asks of the engine, the trait and the real one.
//! - `model`: what the page and the setup show, with no toolkit in it.
//! - `fixtures`: a fixture engine for the proofs; no real settings, devices
//!   or microphone.
//! - `show`: the model handed to Slint (`ui/pages/listening.slint`) and the
//!   controls wired back.
//!
//! [`ListeningController`] holds the model. What it asks of the engine runs
//! on two threads of its own, so that the interface never waits: one for the
//! settings, the switch, the setup and the delete, in order, and one for the
//! device list and the speech model, which no save waits for. What the user
//! asked for is done also when the page closes before its turn, and a quit
//! waits for what deletes something (`pages::history::outstanding`).
//!
//! The room test is held here and nowhere else: leaving its step, the setup
//! or the page lets go of it, which closes the microphone and forgets what
//! was heard. Its text is in the model while the step shows, and never in
//! the log.

pub mod engine;
pub mod fixtures;
pub mod model;
pub mod show;
#[cfg(test)]
mod tests;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak, mpsc};
use std::time::{Duration, Instant};

use scribe_core::error::CommandError;
use scribe_core::events::CoreEvent;

use crate::pages::history::model::Confirm;
use crate::pages::history::outstanding::{Outstanding, Running};
use engine::{Change, Ear, ListeningEngine, ListeningSettings, RoomState, Speech};
use model::{ListeningModel, SetupModel, Step, error_text};

type Hook = Arc<dyn Fn() + Send + Sync>;
type Job = Box<dyn FnOnce(&Task) + Send>;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs the engine call `call`, turning a panic into a refusal the page shows
/// like any other. The log names the call only: a panic's own words can name
/// a device.
fn contained<R>(
    what: &str,
    call: impl FnOnce() -> Result<R, CommandError>,
) -> Result<R, CommandError> {
    let answer = catch_unwind(AssertUnwindSafe(call)).unwrap_or_else(|_| {
        log::error!("The Listening page's {what} stopped unexpectedly");
        Err(CommandError::new(
            "unexpected_panic",
            crate::friendly_error::NOTHING_TO_SHOW,
        ))
    });
    if let Err(error) = &answer {
        // The code only: a message can name a device.
        log::warn!("The Listening page's {what} failed ({})", error.code);
    }
    answer
}

/// Which of the page's two threads a job runs on.
#[derive(Clone, Copy, Debug)]
enum On {
    /// The settings, the switch, the setup and the delete.
    Settings,
    /// The device list and the speech model.
    Lists,
}

/// A thread named `name` that runs what is sent to it, in order, and ends
/// when the page is gone and its jobs are done.
fn queue(name: &'static str) -> mpsc::Sender<(Job, Task)> {
    let (send, receive) = mpsc::channel::<(Job, Task)>();
    let spawned = std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            for (job, task) in receive {
                if catch_unwind(AssertUnwindSafe(|| job(&task))).is_err() {
                    log::error!("A Listening page job on {name} stopped unexpectedly");
                }
            }
        });
    if let Err(error) = spawned {
        log::warn!("The Listening page's {name} thread could not start: {error}");
    }
    send
}

/// What a job reaches: the engine, held, so that a job asked for before the
/// page closed still runs; and the page, if it is still open.
struct Task {
    engine: Arc<dyn ListeningEngine>,
    page: WeakListening,
}

impl Task {
    fn page(&self, then: impl FnOnce(&ListeningController)) {
        if let Some(page) = self.page.upgrade() {
            then(&page);
        }
    }
}

struct Inner {
    engine: Arc<dyn ListeningEngine>,
    model: Mutex<ListeningModel>,
    changed: Mutex<Option<Hook>>,
    settings_jobs: Mutex<mpsc::Sender<(Job, Task)>>,
    list_jobs: Mutex<mpsc::Sender<(Job, Task)>>,
    /// The room test that runs, and which one it is: an earlier one that is
    /// still starting must not take its place.
    ear: Mutex<(u64, Option<Box<dyn Ear>>)>,
    /// The deletes asked for and not done yet, which a quit waits for.
    deletes: Outstanding,
}

/// The page's state and the engine behind it. Clones share one state.
#[derive(Clone)]
pub struct ListeningController {
    inner: Arc<Inner>,
}

/// See [`ListeningController::downgrade`].
#[derive(Clone)]
pub struct WeakListening(Weak<Inner>);

impl WeakListening {
    pub fn upgrade(&self) -> Option<ListeningController> {
        self.0.upgrade().map(|inner| ListeningController { inner })
    }
}

impl ListeningController {
    pub fn new(engine: Arc<dyn ListeningEngine>) -> Self {
        Self::keeping(engine, Outstanding::default())
    }

    /// The page with the window's `deletes`, which every opening shares.
    pub fn keeping(engine: Arc<dyn ListeningEngine>, deletes: Outstanding) -> Self {
        Self {
            inner: Arc::new(Inner {
                engine,
                model: Mutex::new(ListeningModel::default()),
                changed: Mutex::new(None),
                settings_jobs: Mutex::new(queue("listening")),
                list_jobs: Mutex::new(queue("listening-lists")),
                ear: Mutex::new((0, None)),
                deletes,
            }),
        }
    }

    /// A handle that does not keep the page alive.
    pub fn downgrade(&self) -> WeakListening {
        WeakListening(Arc::downgrade(&self.inner))
    }

    /// The page closed: the room test ends, the setup is forgotten, and what
    /// still runs draws nothing on the page opened next.
    pub fn close(&self) {
        lock(&self.inner.changed).take();
        self.end_room_test();
        lock(&self.inner.model).setup = None;
    }

    /// Called (on any thread) each time what the page shows changed.
    pub fn on_change(&self, hook: impl Fn() + Send + Sync + 'static) {
        *lock(&self.inner.changed) = Some(Arc::new(hook));
    }

    pub fn model(&self) -> ListeningModel {
        lock(&self.inner.model).clone()
    }

    fn change<R>(&self, edit: impl FnOnce(&mut ListeningModel) -> R) -> R {
        let result = edit(&mut lock(&self.inner.model));
        self.redraw();
        result
    }

    /// Shows the model again: a control that set its own value goes back to
    /// what is stored.
    pub fn redraw(&self) {
        let hook = lock(&self.inner.changed).clone();
        if let Some(hook) = hook {
            hook();
        }
    }

    fn run(&self, on: On, job: impl FnOnce(&Task) + Send + 'static) {
        let task = Task {
            engine: self.inner.engine.clone(),
            page: self.downgrade(),
        };
        let queue = match on {
            On::Settings => &self.inner.settings_jobs,
            On::Lists => &self.inner.list_jobs,
        };
        if lock(queue).send((Box::new(job), task)).is_err() {
            log::warn!("The Listening page's thread is gone; an action was dropped");
        }
    }

    /// Waits until everything asked for so far was done (tests and proofs).
    /// Panics after 20 s: a page that never comes to rest is a failure to
    /// see.
    pub fn wait_idle(&self) {
        let end = Instant::now() + Duration::from_secs(20);
        // Twice: a settings job may ask for the lists, and the other way
        // round.
        for on in [On::Settings, On::Lists, On::Settings, On::Lists] {
            let (done, wait) = mpsc::channel::<()>();
            self.run(on, move |_| {
                let _ = done.send(());
            });
            let left = end.saturating_duration_since(Instant::now());
            assert!(
                wait.recv_timeout(left).is_ok(),
                "the Listening page's {on:?} thread did not come to rest within 20 s"
            );
        }
    }

    // ---- reading ----

    /// The page opened.
    pub fn start(&self) {
        let weak = self.downgrade();
        self.inner.deletes.opened(move |error| {
            weak.upgrade().is_some_and(|page| {
                page.refresh();
                if error.is_some() {
                    page.run(On::Settings, move |task| {
                        task.page(|page| page.change(|m| m.error = error));
                    });
                }
                true
            })
        });
        self.refresh();
        if let Some(left) = self.inner.deletes.take_left() {
            self.run(On::Settings, move |task| {
                task.page(|page| page.change(|m| m.error = Some(left)));
            });
        }
    }

    /// Reads everything the page shows again: it opened, the window came to
    /// the front, or Refresh.
    pub fn refresh(&self) {
        self.run(On::Settings, |task| {
            let answer = contained("settings read", || task.engine.settings());
            task.page(|page| {
                page.change(|m| match answer {
                    Ok(settings) => m.follow(settings),
                    Err(error) => m.error = Some(error_text(&error)),
                });
            });
        });
        self.run(On::Lists, |task| {
            let answer = contained("device list", || task.engine.microphones());
            task.page(|page| {
                page.change(|m| match answer {
                    Ok(mics) => {
                        m.mics = Some(mics);
                        m.mics_error = None;
                    }
                    Err(error) => m.mics_error = Some(error_text(&error)),
                });
            });
        });
        self.read_speech();
        self.look();
    }

    /// Refresh on the error line.
    pub fn retry(&self) {
        self.change(|m| m.error = None);
        self.refresh();
    }

    fn read_speech(&self) {
        self.run(On::Lists, |task| {
            let speech = contained("look at the speech model", || Ok(task.engine.speech()));
            let speech = speech.unwrap_or(Speech::Ready);
            task.page(|page| {
                let before = lock(&page.inner.model).speech;
                if before != speech {
                    page.change(|m| m.speech = speech);
                }
            });
        });
    }

    /// How listening is doing now. Never waits: the interface asks for it
    /// while the page is open.
    pub fn look(&self) {
        let now = self.inner.engine.now();
        let changed = lock(&self.inner.model).look(now);
        if changed {
            self.redraw();
        }
    }

    pub fn on_event(&self, event: &CoreEvent) {
        if let CoreEvent::SettingsChanged(settings) = event {
            let settings = ListeningSettings::from_settings(settings);
            self.change(|m| m.follow(settings));
            // The chosen model, or whether it stays loaded.
            self.read_speech();
        }
    }

    // ---- the settings ----

    /// What `change` has to ask first, because it erases something.
    pub fn asks_first(&self, change: &Change) -> Option<Confirm> {
        lock(&self.inner.model).asks_first(change)
    }

    pub fn set(&self, change: Change) {
        self.save(change, None, || ());
    }

    /// A change the user confirmed because it erases something. `done` runs
    /// when it is made or refused.
    pub fn set_confirmed(&self, change: Change, done: impl FnOnce() + Send + 'static) {
        let running = self.inner.deletes.begin("a delete on Listening");
        self.save(change, Some(running), done);
    }

    fn save(&self, change: Change, running: Option<Running>, done: impl FnOnce() + Send + 'static) {
        // Without a save the controls show the model again.
        let Some(save) = self.change(|m| m.change(change)) else {
            done();
            return;
        };
        let deletes = running.is_some().then(|| self.inner.deletes.clone());
        self.run(On::Settings, move |task| {
            let _running = running;
            let what = save.change.key();
            let answer = contained(what, || task.engine.save(&save.change));
            match task.page.upgrade() {
                Some(page) => page.change(|m| m.saved(&save, answer)),
                None => {
                    if let Some(deletes) = deletes {
                        deletes.settled(answer.err().map(|error| error_text(&error)));
                    }
                }
            }
            done();
        });
    }

    /// The row of "Microphone" the user chose, by what it saves ("" for the
    /// one dictation uses): the list may have been read again since it was
    /// drawn.
    pub fn choose_mic(&self, id: &str) {
        self.set(Change::Mic((!id.is_empty()).then(|| id.to_string())));
    }

    // ---- the switch and the delete ----

    /// "Listen all day". Before the setup it opens that, and stays off.
    pub fn turn(&self, on: bool) {
        let model = self.model();
        if !model.ready() {
            self.redraw();
            return;
        }
        if !model.settings.set_up {
            self.open_setup();
            return;
        }
        self.change(|m| m.turning(on));
        self.run(On::Settings, move |task| {
            let answer = contained("switch", || task.engine.turn(on));
            let now = task.engine.now();
            task.page(|page| {
                page.change(|m| {
                    m.look(now);
                    m.turned(on, answer);
                });
            });
        });
    }

    /// "Try again" under "Ask to record calls".
    pub fn try_calls_again(&self) {
        self.run(On::Settings, |task| {
            let _ = contained("new start", || {
                task.engine.try_calls_again();
                Ok(())
            });
            let now = task.engine.now();
            task.page(|page| {
                page.change(|m| m.look(now));
            });
        });
    }

    /// "Delete all" in its dialog. `done` runs when it is over.
    pub fn delete_everything(&self, done: impl FnOnce() + Send + 'static) {
        let deletes = self.inner.deletes.clone();
        let running = deletes.begin("a delete on Listening");
        self.change(|m| {
            m.deleting = true;
            m.error = None;
        });
        self.run(On::Settings, move |task| {
            let _running = running;
            let answer = contained("delete", || task.engine.delete_everything());
            let now = task.engine.now();
            let error = answer.err().map(|error| error_text(&error));
            match task.page.upgrade() {
                Some(page) => page.change(|m| {
                    m.deleting = false;
                    m.look(now);
                    m.error = error;
                }),
                None => deletes.settled(error),
            }
            done();
        });
    }

    // ---- the setup ----

    /// "Set up listening", here or on the Timeline. The stored settings may
    /// not have been read yet, so it waits for them.
    pub fn open_setup(&self) {
        self.run(On::Settings, |task| {
            task.page(|page| page.change(ListeningModel::open_setup));
        });
    }

    /// Changes one of the setup's answers.
    fn in_setup(&self, edit: impl FnOnce(&mut SetupModel)) {
        self.change(|m| m.in_setup(edit));
    }

    pub fn agree(&self, everyone: bool) {
        self.in_setup(|setup| setup.everyone_agrees = everyone);
    }

    pub fn setup_saves_audio(&self, on: bool) {
        self.in_setup(|setup| setup.saves_audio = on);
    }

    pub fn setup_keeps(&self, days: Option<u16>) {
        self.in_setup(|setup| setup.keep_days = days);
    }

    pub fn next_step(&self) {
        let before = self.step();
        let now = self.change(|m| {
            m.next_step();
            m.step()
        });
        if now != before && now == Some(Step::RoomTest) {
            self.start_room_test();
        }
    }

    pub fn step_back(&self) {
        let now = self.change(|m| {
            m.step_back();
            m.step()
        });
        if now != Some(Step::RoomTest) {
            self.end_room_test();
        }
    }

    /// "Not now", Escape, or a click beside the setup.
    pub fn leave_setup(&self) {
        let left = self.change(|m| {
            m.leave_setup();
            m.setup.is_none()
        });
        if left {
            self.end_room_test();
        }
    }

    /// "Open Windows settings".
    pub fn open_drive_encryption(&self) {
        self.run(On::Settings, |task| {
            let answer = contained("way to Windows Settings", || {
                task.engine.open_drive_encryption()
            });
            let error = answer.err().map(|error| error_text(&error));
            task.page(|page| page.in_setup(|setup| setup.error = error));
        });
    }

    /// A new go at the room test, on opening the step and with "Try again".
    /// The one before ends, and its text is gone.
    pub fn start_room_test(&self) {
        let turn = self.end_room_test();
        self.in_setup(|setup| {
            setup.room = RoomState::Opening;
            setup.error = None;
        });
        self.run(On::Settings, move |task| {
            // Left before its turn: the microphone stays closed.
            if !task.page.upgrade().is_some_and(|page| page.wants_ear(turn)) {
                return;
            }
            let answer = contained("room test", || task.engine.room_test());
            task.page(|page| match answer {
                Ok(ear) => page.take_ear(turn, ear),
                Err(error) => page.in_setup(|setup| {
                    setup.room = RoomState::NoMicrophone(error_text(&error));
                }),
            });
        });
    }

    fn wants_ear(&self, turn: u64) -> bool {
        let latest = lock(&self.inner.ear).0;
        latest == turn && self.step() == Some(Step::RoomTest)
    }

    fn step(&self) -> Option<Step> {
        lock(&self.inner.model).step()
    }

    /// Dropped, and so closed, when the step was left meanwhile.
    fn take_ear(&self, turn: u64, new: Box<dyn Ear>) {
        let mut ear = lock(&self.inner.ear);
        if ear.0 == turn {
            ear.1 = Some(new);
        }
    }

    /// Closes the microphone of the room test that runs. The number of the
    /// next one.
    fn end_room_test(&self) -> u64 {
        let mut ear = lock(&self.inner.ear);
        ear.0 += 1;
        ear.1 = None;
        ear.0
    }

    /// How the room test is doing now, and how loud it is. Never waits: the
    /// interface asks for it many times a second while its step is open.
    pub fn look_at_room(&self) -> f32 {
        let now = {
            let ear = lock(&self.inner.ear);
            ear.1.as_ref().map(|ear| (ear.state(), ear.level()))
        };
        let Some((state, level)) = now else {
            return 0.0;
        };
        let news = {
            let model = lock(&self.inner.model);
            model
                .setup
                .as_ref()
                .is_some_and(|setup| setup.room != state)
        };
        if news {
            self.in_setup(|setup| setup.room = state);
        }
        level
    }

    /// "Start listening": the end of the setup.
    pub fn finish_setup(&self) {
        let Some(setup) = self.change(ListeningModel::finish) else {
            return;
        };
        self.run(On::Settings, move |task| {
            let answer = contained("setup", || task.engine.finish_setup(setup));
            if answer.is_ok() {
                task.page(|page| {
                    page.end_room_test();
                });
            }
            let stored = answer
                .is_ok()
                .then(|| contained("settings read", || task.engine.settings()).ok())
                .flatten();
            let now = task.engine.now();
            task.page(|page| {
                page.change(|m| {
                    if let Some(stored) = stored {
                        m.follow(stored);
                    }
                    m.finished(answer);
                    m.look(now);
                });
            });
        });
    }
}
