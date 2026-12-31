//! All-day listening inside Scribe: opens its engine (`scribe-ambient`), tells
//! it of every dictation, and closes it.
//!
//! **Nothing exists until the user has set it up** ([`is_set_up`]): no
//! engine, no folder, no thread, no microphone. Its pages don't exist yet, so
//! nobody can set it up, and a released build does not look at the setting.
//!
//! **What a shell does:** [`Listening::start`] once at its start, and nothing
//! else. `Core::shutdown` closes it, a settings change reaches it by itself
//! ([`Listening::follow`]), and dictation reports to it
//! ([`reports::Reports`]). Only the native shell calls `start`: in the old
//! app nothing here ever runs.
//!
//! **Threads**, besides the engine's own:
//! - "ambient-dictations" opens the engine, tells it of the dictations in the
//!   order they happened, and closes it. It may be held up for seconds, which
//!   nobody waits for.
//! - "ambient-orders" does what the user asks ([`Listening::order`]), so that
//!   the key never waits for a dictation, and the window for neither.
//! - "ambient-windows" is told of the lock, sleep and so on, and "ambient-pc"
//!   does what follows from it ([`pc`]).
//! - "ambient-calls" is told which other apps have the microphone ([`calls`]).
//! - "ambient-guest" lives for one press of "Someone's here".
//! - "ambient-shown" tells the shell what to show ([`watch`]).

mod app;
pub(crate) mod calls;
pub mod copies;
pub mod pages;
pub(crate) mod pc;
pub(crate) mod reports;
pub mod shown;
#[cfg(test)]
mod tests;
mod watch;

use std::{
    fs,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard, PoisonError,
    },
    thread,
    time::Duration,
};

use crossbeam_channel::{unbounded, Receiver, RecvTimeoutError, Sender};
use scribe_ambient::{
    audio::{RealDisk, Rules, SystemClock},
    on_a_thread, About, Answer, Away, Dictated, Engine, Parts, Question, QuestionId, Running,
    Status, Stay, Turned,
};

pub(crate) use self::app::Devices;
use self::{
    app::Scribe,
    pc::{Following, Pc},
    reports::Report,
    shown::{Main, Shown},
    watch::{Eyes, Look},
};
use crate::{backend::BackendState, core::Core, host::Host, paths::Paths, settings::AppSettings};

/// Set to true by the pull request that brings the Timeline and Listening
/// pages. Until then the setting alone does nothing, however it got there: a
/// setup nobody went through must never open a microphone. The tests of this
/// crate go through one.
///
/// The hotkeys of all-day listening ([`crate::hotkeys::actions`]) wait for it
/// too: with it they are given, registered and listed on Hotkeys. (The
/// native app's settings search then asks for entries of theirs: its test
/// `every_setting_is_found_by_its_name` fails until they are there.)
pub(crate) const PAGES_EXIST: bool = cfg!(test);

/// How long `Core::shutdown` waits for listening to close. The shell gives
/// the whole shutdown five seconds; what is not finished by then is put right
/// at the next start, as after a crash.
const CLOSING: Duration = Duration::from_secs(3);

/// Whether the user completed the setup of all-day listening.
pub fn is_set_up(settings: &AppSettings) -> bool {
    PAGES_EXIST && settings.listening_set_up
}

/// The folder all-day listening keeps to itself, with its database and audio.
/// It is made when the engine opens for the first time.
pub fn folder(paths: &Paths) -> PathBuf {
    paths.cache_dir().join("ambient")
}

/// What the key for it deletes.
const LAST_MINUTES: Duration = Duration::from_secs(10 * 60);

type Order = Box<dyn FnOnce(&Engine) + Send>;

/// All-day listening of one running Scribe, part of its [`Core`].
#[derive(Default)]
pub struct Listening(Mutex<State>);

#[derive(Default)]
struct State {
    /// What it hears and transcribes with. Set by the shell's `start`; without
    /// it a settings change opens nothing.
    devices: Option<Devices>,
    open: Option<Open>,
}

struct Open {
    /// The engine, once it is open.
    engine: Arc<Mutex<Option<Arc<Running>>>>,
    orders: Sender<Order>,
    set_up: Arc<AtomicBool>,
    look: Look,
    /// The microphone chosen in Settings, to notice another choice.
    microphone: Option<String>,
    /// As the setting was last, for the same reason.
    asks_when_away: bool,
    /// Closed when all of it has ended.
    ended: Receiver<()>,
}

impl Listening {
    /// Opens the engine if the user has set it up, now or when they do.
    /// Returns at once. For the shell, when everything else runs.
    pub fn start(&self, core: &Core) {
        self.start_with(core, Devices::of_this_pc(core));
    }

    pub(crate) fn start_with(&self, core: &Core, devices: Devices) {
        lock(&self.0).devices = Some(devices);
        match core.backend().db().and_then(|db| db.get_settings()) {
            Ok(settings) => self.follow(core, &settings),
            Err(error) => log::error!(
                "All-day listening can't read the settings: {}",
                error.message
            ),
        }
    }

    /// The settings are these now. Opens the engine once setup is complete,
    /// and takes another microphone or away rule.
    pub(crate) fn follow(&self, core: &Core, settings: &AppSettings) {
        let set_up = is_set_up(settings);
        let mut state = lock(&self.0);
        let Some(devices) = state.devices.clone() else {
            return;
        };
        match &mut state.open {
            None if set_up => {
                state.open = open(core, devices, settings);
            }
            None => {}
            Some(open) => {
                if open.set_up.swap(set_up, Ordering::SeqCst) != set_up {
                    open.look.again();
                }
                if open.microphone != settings.selected_mic_id {
                    open.microphone = settings.selected_mic_id.clone();
                    let _ = open.orders.send(Box::new(|engine| {
                        if let Err(error) = engine.device_changed() {
                            log::error!("All-day listening can't change its microphone: {error}");
                        }
                    }));
                }
                let asks = settings.listening_asks_when_away;
                if open.asks_when_away != asks {
                    open.asks_when_away = asks;
                    open.look.asks_when_away(asks);
                    let _ = open.orders.send(Box::new(move |engine| {
                        if let Err(error) = engine.set_asks_when_away(asks) {
                            log::error!("All-day listening can't follow a setting: {error}");
                        }
                    }));
                }
            }
        }
    }

    /// The key: listening on or off. Returns at once.
    pub fn toggle(&self) {
        if self.is_waiting_for_setup() {
            return the_key_did(Turned::SetupFirst);
        }
        self.order(|engine| match engine.toggle() {
            Ok(turned) => the_key_did(turned),
            Err(error) => log::error!("The key of all-day listening failed: {error}"),
        });
    }

    /// The key: forgets what was heard in the last ten minutes. Returns at
    /// once. The page that lists it offers to take it back
    /// (`Engine::undo`).
    pub fn delete_last_minutes(&self) {
        self.order(|engine| match engine.delete_last(LAST_MINUTES) {
            Ok(deleted) => log::info!(
                "The last minutes of all-day listening: {}",
                match deleted {
                    Some(_) => "deleted",
                    None => "nothing was there",
                }
            ),
            Err(error) => log::error!("The last minutes can't be deleted: {error}"),
        });
    }

    /// "Someone's here": closes the microphone until everyone said yes.
    /// Returns at once, and waits for nothing that was asked before.
    pub fn someone_is_here(&self) {
        let look = lock(&self.0).open.as_ref().map(|open| open.look.clone());
        let ask = move |engine: &Engine| {
            if let Err(error) = engine.someone_is_here() {
                log::error!("The guest check: {error}");
            }
            if let Some(look) = &look {
                look.again();
            }
        };
        let Some(engine) = self.engine() else {
            // It is still being opened, or there is none.
            return self.order(ask);
        };
        let asked = thread::Builder::new().name("ambient-guest".into()).spawn({
            let ask = ask.clone();
            move || ask(&engine)
        });
        if let Err(error) = asked {
            log::error!("The guest check has no thread of its own: {error}");
            self.order(ask);
        }
    }

    /// A click on the mark, or on the first item of the tray menu, which said
    /// `main` ([`shown::Shown`]). What changed since is respected: the key may
    /// have been faster. Returns at once.
    pub fn click(&self, main: Main) {
        self.order(move |engine| {
            let status = engine.status();
            let done = match main {
                Main::Pause if matches!(status, Status::Off | Status::Paused { .. }) => Ok(()),
                Main::Pause => engine.toggle().map(drop),
                Main::TurnOn => engine.turn_on().map(drop),
                // Paused for a call it is still turned on. Off and on again,
                // it asks about that call once more, and the microphone stays
                // closed until the answer.
                Main::Resume => engine.toggle().and_then(|turned| match turned {
                    Turned::Off => engine.toggle().map(drop),
                    _ => Ok(()),
                }),
                // Brings back a guest check that was put away. One that is
                // still there needs nothing.
                Main::Answer if engine.question().is_some() => Ok(()),
                Main::Answer if status == Status::Away(Away::Guest) => engine.toggle().map(drop),
                Main::Answer => Ok(()),
                Main::KeepListening => match engine.question() {
                    Some(Question {
                        id,
                        about: About::StillThere { .. },
                        ..
                    }) => engine.answer(id, Answer::StillHere).map(drop),
                    // The mouse on its way here was an answer already.
                    _ => Ok(()),
                },
            };
            if let Err(error) = done {
                log::error!("All-day listening can't {main:?}: {error}");
            }
        });
    }

    /// Off for a while; it comes back by itself. Returns at once.
    pub fn pause_for(&self, length: Duration) {
        self.order(move |engine| {
            if let Err(error) = engine.pause_for(length) {
                log::error!("All-day listening can't pause for a while: {error}");
            }
        });
    }

    /// What waits for an answer. Never waits itself, like [`Self::status`].
    pub fn question(&self) -> Option<Question> {
        self.engine()?.question()
    }

    /// The answer to that question. One that is not asked any more is left
    /// alone. Returns at once.
    pub fn answer(&self, question: QuestionId, answer: Answer) {
        self.order(move |engine| match engine.answer(question, answer) {
            Ok(true) => log::info!("All-day listening was answered: {answer:?}"),
            Ok(false) => log::info!("An answer to all-day listening came too late"),
            Err(error) => log::error!("An answer to all-day listening failed: {error}"),
        });
    }

    /// "I'm staying", without having been asked: nobody is asked for so long
    /// whether they are still there. `None` takes it back. Returns at once.
    pub fn stay(&self, stay: Option<Stay>) {
        self.order(move |engine| {
            if let Err(error) = engine.stay(stay) {
                log::error!("All-day listening can't be told who stays: {error}");
            }
        });
    }

    /// Before the setup there is no engine that could say so.
    fn is_waiting_for_setup(&self) -> bool {
        let state = lock(&self.0);
        state.devices.is_some() && state.open.is_none()
    }

    /// Has the engine do something that may take a while, after what was
    /// asked before. Returns at once; nothing happens when there is no engine.
    pub fn order(&self, what: impl FnOnce(&Engine) + Send + 'static) {
        if let Some(open) = &lock(&self.0).open {
            let _ = open.orders.send(Box::new(what));
        }
    }

    /// What to show, or `None` when there is no engine. Never waits, so the
    /// window's thread may ask.
    pub fn status(&self) -> Option<Status> {
        self.engine().map(|engine| engine.status())
    }

    /// What the tray and the mark show, as it is right now, for the Timeline;
    /// `None` before the setup. Never waits either.
    pub fn shown(&self) -> Option<Shown> {
        let (look, set_up) = {
            let state = lock(&self.0);
            let open = state.open.as_ref()?;
            (open.look.clone(), Arc::clone(&open.set_up))
        };
        look.now(self.engine().as_deref(), &set_up)
    }

    /// The engine, for the pages. Let go of it soon: closing Scribe waits for
    /// that.
    pub fn engine(&self) -> Option<Arc<Running>> {
        let engine = Arc::clone(&lock(&self.0).open.as_ref()?.engine);
        let engine = lock(&engine).clone();
        engine
    }

    /// Scribe closes. What was reported before still arrives; the microphone
    /// and the threads are gone when this returns, or it took too long.
    pub(crate) fn close(&self, core: &Core) {
        let open = {
            let mut state = lock(&self.0);
            state.devices = None;
            state.open.take()
        };
        core.backend().reports().disconnect();
        let Some(open) = open else {
            return;
        };
        core.warm_transcriber().end_background();
        drop(open.orders);
        if open.ended.recv_timeout(CLOSING) == Err(RecvTimeoutError::Timeout) {
            log::error!("All-day listening did not close in time");
        }
    }
}

/// **Here the pages come in**: `SetupFirst` has to open the setup, and
/// `GuestCheck` has to show its question, which [`Listening::question`] has
/// again by now. Until they exist neither is seen.
fn the_key_did(turned: Turned) {
    log::info!("The key of all-day listening: {turned:?}");
}

fn open(core: &Core, devices: Devices, settings: &AppSettings) -> Option<Open> {
    let asks_when_away = settings.listening_asks_when_away;
    let (orders, todo) = unbounded();
    let (end, ended) = unbounded::<()>();
    let place = Arc::new(Mutex::new(None));
    let set_up = Arc::new(AtomicBool::new(true));
    let (look, eyes) = watch::look(asks_when_away);
    let work = Work {
        host: core.host().clone(),
        backend: core.backend().clone(),
        devices,
        folder: folder(core.paths()),
        set_up: Arc::clone(&set_up),
        asks_when_away,
        // From here on every dictation is written down for it.
        reports: core.backend().reports().connect(),
        orders: todo,
        engine: Arc::clone(&place),
        look: look.clone(),
        eyes,
    };
    let started = thread::Builder::new()
        .name("ambient-dictations".into())
        .spawn(move || {
            work.run();
            drop(end);
        });
    if let Err(error) = started {
        log::error!("All-day listening can't start its thread: {error}");
        core.backend().reports().disconnect();
        return None;
    }
    Some(Open {
        engine: place,
        orders,
        set_up,
        look,
        microphone: settings.selected_mic_id.clone(),
        asks_when_away,
        ended,
    })
}

/// The engine, what it asks of Scribe, and what tells it of the PC and of
/// calls until that is dropped.
type Opened = (Arc<Running>, Arc<Scribe>, (Following, Box<dyn Send>));

/// What the "ambient-dictations" thread works with. No [`Core`]: that would
/// keep itself alive.
struct Work {
    host: Arc<dyn Host>,
    backend: BackendState,
    devices: Devices,
    folder: PathBuf,
    set_up: Arc<AtomicBool>,
    asks_when_away: bool,
    reports: Receiver<Report>,
    orders: Receiver<Order>,
    engine: Arc<Mutex<Option<Arc<Running>>>>,
    look: Look,
    eyes: Eyes,
}

impl Work {
    fn run(self) {
        let (engine, app, following) = match self.open() {
            Ok(open) => open,
            Err(error) => {
                log::error!("All-day listening can't open: {error}");
                self.backend.reports().disconnect();
                app::notify(
                    self.host.as_ref(),
                    "All-day listening couldn't start",
                    "Dictation works as usual. Restart Scribe to try again.",
                );
                return;
            }
        };
        self.look.opened(&engine);
        *lock(&self.engine) = Some(Arc::clone(&engine));
        let eyes = self
            .eyes
            .watch(&engine, Arc::clone(&self.set_up), Arc::clone(&self.host));
        let orders = {
            let (engine, orders, look) = (Arc::clone(&engine), self.orders, self.look.clone());
            thread::Builder::new()
                .name("ambient-orders".into())
                .spawn(move || {
                    for order in orders {
                        order(&engine);
                        look.again();
                    }
                })
        };
        for report in self.reports {
            tell(&engine, &app, report);
        }
        // Scribe closes: the orders end with their sender, and the engine
        // with its last handle.
        drop(following);
        match orders {
            Ok(orders) => {
                if orders.join().is_err() {
                    log::error!("An order to all-day listening panicked");
                }
            }
            Err(error) => log::error!("All-day listening can't take orders: {error}"),
        }
        *lock(&self.engine) = None;
        let mut engine = engine;
        loop {
            match Arc::try_unwrap(engine) {
                Ok(last) => break drop(last),
                Err(shared) => engine = shared,
            }
            thread::sleep(Duration::from_millis(5));
        }
        // The microphone is closed, and that is shown before the end.
        self.look.again();
        match eyes {
            Ok(eyes) => {
                if eyes.join().is_err() {
                    log::error!("What shows all-day listening panicked");
                }
            }
            Err(error) => log::error!("All-day listening can't be shown: {error}"),
        }
    }

    fn open(&self) -> Result<Opened, String> {
        let pc = self.devices.pc.as_ref();
        let away = pc.is_locked().then_some(Away::Locked);
        let microphones = &self.devices.microphones;
        let microphone_users = microphones.users()?;
        let voice_detector = (self.devices.load_voice_detector)()?;
        // Of a phrase that was being transcribed in a crash.
        let _ = fs::remove_file(self.folder.join(app::PHRASE_FILE));
        let app = Arc::new(Scribe {
            host: Arc::clone(&self.host),
            backend: self.backend.clone(),
            set_up: Arc::clone(&self.set_up),
            microphone: Arc::clone(&self.devices.microphone),
            voice_detector,
            look: self.look.clone(),
            pc: Arc::clone(&self.devices.pc),
        });
        let drive = self.folder.clone();
        let parts = Parts {
            folder: self.folder.clone(),
            app: Arc::clone(&app) as _,
            speech: Arc::clone(&self.devices.speech),
            disk: Arc::new(RealDisk::new(move || crate::storage::free_space(&drive))),
            clock: Arc::new(SystemClock::default()),
            rules: Rules::default(),
            away,
            microphone_users,
            asks_when_away: self.asks_when_away,
        };
        let engine = Running::start(parts, on_a_thread()).map_err(|error| error.to_string())?;
        let engine = Arc::new(engine);
        let backend = self.backend.clone();
        let follows_default = move || {
            let settings = backend.db().and_then(|db| db.get_settings());
            settings.is_ok_and(|settings| settings.selected_mic_id.is_none())
        };
        // Without them a locked PC or a call would be listened to, so it is
        // not open.
        let pc = pc::follow(pc, &engine, away, follows_default)?;
        let calls = calls::follow(microphones, &engine, self.look.clone())?;
        Ok((engine, app, (pc, calls)))
    }
}

fn tell(engine: &Engine, app: &Scribe, report: Report) {
    match report {
        Report::Began { session, at } => engine.dictation_started(&session, at),
        Report::Ended { session, at } => engine.dictation_stopped(&session, at),
        Report::Settled { session } => match scribe_ambient::App::dictation(app, &session) {
            Dictated::Saved(dictation) => engine.dictation_saved(&session, dictation),
            Dictated::Gone => engine.dictation_gone(&session),
            // History can't be read just now: the engine asks again.
            Dictated::Underway => {}
        },
    }
}

fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
