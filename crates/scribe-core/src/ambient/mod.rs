//! All-day listening inside Scribe: opens its engine (`scribe-ambient`), tells
//! it of every dictation, and closes it.
//!
//! **Nothing exists until the user has set it up** ([`is_set_up`]): no
//! engine, no folder, no thread, no microphone, and none of its keys is
//! registered with the system (`crate::hotkeys`).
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
//! - "ambient-guest" lives for one press of "Someone's here", and
//!   "ambient-stop" for one Stop of a recorded call.
//! - "ambient-room-test" lives for one go at the room test of the setup, the
//!   one thing that works without an engine ([`room_test`]).
//! - "ambient-shown" tells the shell what to show ([`watch`]).

mod app;
pub(crate) mod calls;
pub mod copies;
pub mod pages;
pub(crate) mod pc;
mod recorded;
pub(crate) mod reports;
mod room_test;
pub mod shown;
#[cfg(test)]
mod tests;
mod watch;

use std::{
    fs, io,
    path::{Path, PathBuf},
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
    on_a_thread,
    store::{Keep, Uuid},
    About, Answer, Away, Dictated, Engine, Parts, Question, QuestionId, Running, Status, Stay,
    Turned,
};

pub(crate) use self::app::Devices;
pub use self::room_test::{RoomState, RoomTest};
use self::{
    app::Scribe,
    pc::{Following, Pc},
    reports::Report,
    shown::{CannotStart, Main, Pick, Shown},
    watch::{Eyes, Look},
};
use crate::{
    backend::BackendState, core::Core, error::CommandError, host::Host, paths::Paths,
    settings::AppSettings,
};

/// How long `Core::shutdown` waits for listening to close. The shell gives
/// the whole shutdown five seconds; what is not finished by then is put right
/// at the next start, as after a crash.
const CLOSING: Duration = Duration::from_secs(3);

/// How long it may take to close before everything is deleted. The phrase the
/// speech engine works on may have to be finished first.
const CLOSING_TO_DELETE: Duration = Duration::from_secs(30);

/// Whether the user completed the setup of all-day listening.
pub fn is_set_up(settings: &AppSettings) -> bool {
    settings.listening_set_up
}

/// The folder all-day listening keeps to itself, with its database and audio.
/// It is made when the engine opens for the first time.
pub fn folder(paths: &Paths) -> PathBuf {
    paths.cache_dir().join("ambient")
}

/// What that folder is called while it is deleted. So everything in it is gone
/// from Scribe at once, and a crash in the middle leaves nothing that could be
/// taken in again.
fn deleted_folder(folder: &Path) -> PathBuf {
    folder.with_file_name("ambient-deleted")
}

type Order = Box<dyn FnOnce(&Engine) + Send>;

/// All-day listening of one running Scribe, part of its [`Core`].
#[derive(Default)]
pub struct Listening(Mutex<State>);

#[derive(Default)]
struct State {
    /// What it hears and transcribes with. Set by the shell's `start`; without
    /// it a settings change opens nothing.
    devices: Option<Devices>,
    /// Where the setup is opened ([`the_key_did`]). Set with the devices.
    host: Option<Arc<dyn Host>>,
    open: Option<Open>,
    /// Everything is being deleted: nothing opens until that is over.
    deleting: bool,
}

struct Open {
    /// The engine, once it is open.
    engine: Arc<Mutex<Option<Arc<Running>>>>,
    /// Why there will be none. By then nothing of it runs or is held any more.
    cannot_start: Arc<Mutex<Option<CannotStart>>>,
    orders: Sender<Order>,
    set_up: Arc<AtomicBool>,
    look: Look,
    /// The microphone chosen in Settings, to notice another choice.
    microphone: Option<String>,
    /// As the setting was last, for the same reason.
    asks_when_away: bool,
    /// What the engine is told is kept.
    keep: Arc<Mutex<Keep>>,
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
        room_test::remove_leftover(&room_test::file(core.paths()));
        {
            let mut state = lock(&self.0);
            state.devices = Some(devices);
            state.host = Some(Arc::clone(core.host()));
        }
        self.follow_now(core);
    }

    fn follow_now(&self, core: &Core) {
        match core.backend().db().and_then(|db| db.get_settings()) {
            Ok(settings) => self.follow(core, &settings),
            Err(error) => log::error!(
                "All-day listening can't read the settings: {}",
                error.message
            ),
        }
    }

    /// The settings are these now. Opens the engine once setup is complete,
    /// and takes another microphone, away rule or Keep setting. (Whether it
    /// starts with Scribe counts at the next start.)
    pub(crate) fn follow(&self, core: &Core, settings: &AppSettings) {
        let set_up = is_set_up(settings);
        let mut state = lock(&self.0);
        let Some(devices) = state.devices.clone().filter(|_| !state.deleting) else {
            return;
        };
        match &mut state.open {
            None if set_up => {
                state.open = Some(open(core, devices, settings));
            }
            None => {}
            Some(open) => {
                if open.set_up.swap(set_up, Ordering::SeqCst) != set_up {
                    open.look.again();
                }
                let microphone = app::chosen_microphone(settings);
                if open.microphone.as_deref() != microphone {
                    open.microphone = microphone.map(str::to_string);
                    let _ = open.orders.send(Box::new(|engine| {
                        if let Err(error) = engine.device_changed() {
                            log::error!("All-day listening can't change its microphone: {error}");
                        }
                    }));
                }
                let keep = app::keep(settings);
                if std::mem::replace(&mut *lock(&open.keep), keep) != keep {
                    let _ = open.orders.send(Box::new(Engine::keep_changed));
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

    /// The switch of the settings page. Off is not paused but not used any
    /// more. Returns at once.
    pub fn turn(&self, on: bool) {
        self.order(move |engine| {
            let turned = match on {
                true => engine
                    .turn_on()
                    .map(|turned| log::info!("Listening: {turned:?}")),
                false => engine.turn_off(),
            };
            if let Err(error) = turned {
                log::error!("All-day listening can't be turned on or off: {error}");
            }
        });
    }

    /// The key: listening on or off. A guest check that was put away is asked
    /// again. Returns at once. Until all-day listening is set up there is no
    /// such key ([`crate::hotkeys`]) and no engine, so nothing happens.
    pub fn toggle(&self) {
        let Some(host) = lock(&self.0).host.clone() else {
            return;
        };
        self.order(move |engine| match engine.toggle() {
            Ok(turned) => the_key_did(turned, host.as_ref()),
            Err(error) => log::error!("The key of all-day listening failed: {error}"),
        });
    }

    /// "Someone's here": closes the microphone until everyone said yes.
    /// Returns at once, and waits for nothing that was asked before.
    pub fn someone_is_here(&self) {
        let look = self.look();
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
        let look = self.look();
        self.order(move |engine| {
            if let Some(look) = look.filter(|_| main == Main::KeepListening) {
                look.answered();
            }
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
                // A shell names the call it means, and hears whether the
                // microphone is closed ([`Listening::stop_recording`]).
                Main::StopRecording => match engine.recording() {
                    Some(call) => engine.stop_recording(call.id).map(drop),
                    None => Ok(()),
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

    /// The user answers what is asked, or was a moment ago. For a page that
    /// tells the engine itself, before it does.
    pub fn is_answered(&self) {
        if let Some(look) = self.look() {
            look.answered();
        }
    }

    fn look(&self) -> Option<Look> {
        lock(&self.0).open.as_ref().map(|open| open.look.clone())
    }

    /// The answer to that question. One that is not asked any more is left
    /// alone. Returns at once.
    pub fn answer(&self, question: QuestionId, answer: Answer) {
        self.is_answered();
        self.order(move |engine| match engine.answer(question, answer) {
            Ok(true) => log::info!("All-day listening was answered: {answer:?}"),
            Ok(false) => log::info!("An answer to all-day listening came too late"),
            Err(error) => log::error!("An answer to all-day listening failed: {error}"),
        });
    }

    /// A click on one of the buttons of a question that was shown
    /// ([`shown::Asking`]). One that comes too late, or meets another question
    /// by now, answers nothing. Returns at once, and tells `done` what became
    /// of it on another thread, unless Scribe closes first.
    pub fn answer_asking(
        &self,
        number: u64,
        pick: Pick,
        done: impl FnOnce(Answered) + Send + 'static,
    ) {
        let Some(look) = self.look() else {
            return done(Answered::TooLate);
        };
        self.order(move |engine| {
            let Some(asked) = look.asked(number) else {
                log::info!("A click on a question of all-day listening came too late");
                return done(Answered::TooLate);
            };
            look.answered();
            let answered = match shown::answer(&asked.about, pick) {
                Some(answer) => engine.answer(asked.id, answer),
                // "Pause now". The mouse on its way there may have been an
                // answer already, and still it has to pause, however long
                // the card stays after that ([`Shown::just_over`]). Only what
                // listens is paused, so this never turns it on. Any other
                // question has closed the microphone by itself.
                None if engine.status() == Status::Listening
                    && engine.question().is_none_or(|now| now.id == asked.id) =>
                {
                    engine.toggle().map(|_| true)
                }
                None => Ok(false),
            };
            done(match answered {
                Ok(true) => {
                    log::info!("A question of all-day listening was answered");
                    Answered::Taken
                }
                Ok(false) => {
                    log::info!("An answer to all-day listening came too late");
                    Answered::TooLate
                }
                Err(error) => {
                    log::error!("An answer to all-day listening failed: {error}");
                    Answered::Failed
                }
            });
        });
    }

    /// "Stop" of the call that is being recorded
    /// ([`shown::Recording::id`]). The call itself goes on. Returns at once.
    /// On another thread, `done` is told whether both sides are closed now.
    /// If not, **the microphone may still be open**, and the user has to hear
    /// that.
    ///
    /// Not behind an order, which may be at work for ten seconds.
    pub fn stop_recording(&self, call: Uuid, done: impl FnOnce(bool) + Send + 'static) {
        let (Some(engine), look) = (self.engine(), self.look()) else {
            // There is nothing that could be open.
            return done(true);
        };
        let stop = move || {
            let stopped = engine.stop_recording(call);
            drop(engine);
            match &stopped {
                Ok(true) => log::info!("The recording of a call was stopped"),
                Ok(false) => log::info!("A call to stop was not recorded any more"),
                Err(error) => log::error!("The recording of a call can't be stopped: {error}"),
            }
            if let Some(look) = look {
                look.again();
            }
            done(stopped.is_ok());
        };
        let started = thread::Builder::new()
            .name("ambient-stop".into())
            .spawn(stop);
        if let Err(error) = started {
            log::error!("Stopping a recording has no thread of its own: {error}");
            self.click(Main::StopRecording);
        }
    }

    /// "Still on the call", though its app let go of the microphone. Returns
    /// at once; one that comes too late changes nothing.
    pub fn still_on_the_call(&self, call: Uuid) {
        self.order(move |engine| {
            let goes_on = engine.still_on_the_call(call);
            log::info!("Still on the call, in time: {goes_on}");
        });
    }

    /// "I'm staying", without having been asked: nobody is asked for so long
    /// whether they are still there. `None` takes it back. Returns at once.
    pub fn stay(&self, stay: Option<Stay>) {
        self.is_answered();
        self.order(move |engine| {
            if let Err(error) = engine.stay(stay) {
                log::error!("All-day listening can't be told who stays: {error}");
            }
        });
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

    /// How far it got with its start. Never waits either.
    pub fn start_state(&self) -> StartState {
        let state = lock(&self.0);
        let open = state.open.as_ref();
        let Some(open) = open.filter(|open| open.set_up.load(Ordering::SeqCst)) else {
            return StartState::NotSetUp;
        };
        let cannot_start = *lock(&open.cannot_start);
        match cannot_start {
            Some(why) => StartState::CannotStart(why),
            None if lock(&open.engine).is_some() => StartState::Open,
            None => StartState::Opening,
        }
    }

    /// Opens it once more, if it could not start. Returns at once.
    pub fn try_again(&self, core: &Core) {
        {
            let mut state = lock(&self.0);
            let failed = |open: &mut Open| lock(&open.cannot_start).is_some();
            if state.open.take_if(failed).is_none() {
                return;
            }
        }
        self.follow_now(core);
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
            state.host = None;
            state.open.take()
        };
        core.backend().reports().disconnect();
        let Some(open) = open else {
            return;
        };
        core.warm_transcriber().end_background();
        if !open.close(CLOSING) {
            log::error!("All-day listening did not close in time");
        }
    }

    // ---- The setup ----

    /// One go at the room test, with the microphone and the speech model the
    /// settings name now.
    pub fn room_test(&self) -> Result<RoomTest, CommandError> {
        let devices = lock(&self.0).devices.clone();
        RoomTest::start(devices.ok_or_else(not_ready)?)
    }

    /// The end of the setup: saves what was chosen in it, and turns listening
    /// on. The one way it can be set up, and only for somebody who said that
    /// everyone they record knows and agrees. Blocks.
    pub fn finish_setup(&self, core: &Core, setup: Setup) -> Result<(), CommandError> {
        if !setup.everyone_agrees {
            return Err(CommandError::new(
                "listening_not_agreed",
                "Everyone you record has to know and agree first.",
            ));
        }
        let patch = serde_json::json!({
            "listeningSetUp": true,
            "listeningSavesAudio": setup.saves_audio,
            "listeningKeepDays": setup.keep_days,
        });
        let patch = patch.as_object().expect("it is one");
        crate::settings_store::patch_settings_now(core, patch)?;
        self.turn(true);
        Ok(())
    }

    // ---- Deleting everything ----

    /// Deletes everything listening ever wrote down: its text, audio, titles
    /// and what it remembers. History has copies of its own, which stay, and
    /// so do the settings. Listening is off after this, until it is turned on
    /// again. Blocks, maybe for many seconds.
    pub fn delete_everything(&self, core: &Core) -> Result<(), CommandError> {
        let open = {
            let mut state = lock(&self.0);
            if std::mem::replace(&mut state.deleting, true) {
                return Err(CommandError::new(
                    "listening_deleting",
                    "It is being deleted already.",
                ));
            }
            state.open.take()
        };
        let closed = open.is_none_or(|open| {
            core.backend().reports().disconnect();
            core.warm_transcriber().drop_background_phrase();
            open.close(CLOSING_TO_DELETE)
        });
        let deleted = match closed {
            true => delete_folder(&folder(core.paths())).map_err(|error| {
                log::error!("The data of all-day listening can't be deleted: {error}");
                CommandError::new(
                    "listening_not_deleted",
                    "Some of it couldn't be deleted. Close other apps that use Scribe's files, then try again.",
                )
            }),
            false => {
                log::error!("All-day listening did not close, so nothing was deleted");
                Err(CommandError::new(
                    "listening_still_open",
                    "Listening didn't stop in time, so nothing was deleted. Restart Scribe, then try again.",
                ))
            }
        };
        if closed {
            lock(&self.0).deleting = false;
            self.follow_now(core);
        }
        deleted
    }
}

/// What became of an answer ([`Listening::answer_asking`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answered {
    Taken,
    /// It was not asked any more, or was no answer to it. Nothing changed.
    TooLate,
    /// It could not be taken. It is still asked, and nothing is heard or
    /// recorded that was not before.
    Failed,
}

/// How far all-day listening got with its start.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum StartState {
    #[default]
    NotSetUp,
    /// Its files are being opened. After a crash that may take seconds.
    Opening,
    /// There is an engine, whatever it does.
    Open,
    /// There is none, and what was heard before is still on the disk. Until
    /// [`Listening::try_again`], or the next start.
    CannotStart(CannotStart),
}

/// What the user chose and said in the setup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Setup {
    /// "Everyone I record will know and agree first" is ticked.
    pub everyone_agrees: bool,
    /// As `AppSettings::listening_saves_audio`.
    pub saves_audio: bool,
    /// As `AppSettings::listening_keep_days`.
    pub keep_days: Option<u16>,
}

fn not_ready() -> CommandError {
    CommandError::new(
        "listening_not_ready",
        "All-day listening hasn't started yet. Try again in a moment.",
    )
}

impl Open {
    /// Whether the microphone, the threads and the files are let go of within
    /// that time. Nothing is reported to it any more by now.
    fn close(self, within: Duration) -> bool {
        drop(self.orders);
        self.ended.recv_timeout(within) != Err(RecvTimeoutError::Timeout)
    }
}

/// Everything goes or, on an error, what is left goes at the next start or try.
fn delete_folder(folder: &Path) -> io::Result<()> {
    let gone = deleted_folder(folder);
    remove(&gone)?;
    match fs::rename(folder, &gone) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        renamed => renamed?,
    }
    remove(&gone)
}

fn remove(folder: &Path) -> io::Result<()> {
    match fs::remove_dir_all(folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        removed => removed,
    }
}

/// After `GuestCheck` the engine asks its question again, and [`watch`] tells
/// the shell of it as of any other. `SetupFirst` is what a press comes to that
/// was on its way while the setup was taken back: the key is let go of then.
fn the_key_did(turned: Turned, host: &dyn Host) {
    log::info!("The key of all-day listening: {turned:?}");
    if turned == Turned::SetupFirst {
        if let Err(error) = host.open_dashboard(Some(pages::SET_UP_ROUTE)) {
            log::error!("The setup can't be opened: {}", error.message);
        }
    }
}

fn open(core: &Core, devices: Devices, settings: &AppSettings) -> Open {
    let asks_when_away = settings.listening_asks_when_away;
    let keep = Arc::new(Mutex::new(app::keep(settings)));
    let (orders, todo) = unbounded();
    let (end, ended) = unbounded::<()>();
    let place = Arc::new(Mutex::new(None));
    let cannot_start = Arc::default();
    let set_up = Arc::new(AtomicBool::new(true));
    let (look, eyes) = watch::look(asks_when_away, devices.records_calls);
    let work = Work {
        host: core.host().clone(),
        backend: core.backend().clone(),
        devices,
        folder: folder(core.paths()),
        set_up: Arc::clone(&set_up),
        asks_when_away,
        resumes: settings.listening_starts_with_scribe,
        keep: Arc::clone(&keep),
        // From here on every dictation is written down for it.
        reports: core.backend().reports().connect(),
        orders: todo,
        engine: Arc::clone(&place),
        cannot_start: Arc::clone(&cannot_start),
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
        *lock(&cannot_start) = Some(CannotStart::Other);
    }
    Open {
        engine: place,
        cannot_start,
        orders,
        set_up,
        look,
        microphone: app::chosen_microphone(settings).map(str::to_string),
        asks_when_away,
        keep,
        ended,
    }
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
    resumes: bool,
    keep: Arc<Mutex<Keep>>,
    reports: Receiver<Report>,
    orders: Receiver<Order>,
    engine: Arc<Mutex<Option<Arc<Running>>>>,
    cannot_start: Arc<Mutex<Option<CannotStart>>>,
    look: Look,
    eyes: Eyes,
}

impl Work {
    fn run(self) {
        let (engine, app, following) = match self.open() {
            Ok(open) => open,
            Err((why, error)) => {
                log::error!("All-day listening can't open: {error}");
                self.backend.reports().disconnect();
                // From here on it may be tried again.
                *lock(&self.cannot_start) = Some(why);
                app::notify(
                    self.host.as_ref(),
                    "All-day listening couldn't start",
                    "Dictation works as usual. The Timeline says why, and can try again.",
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

    fn open(&self) -> Result<Opened, (CannotStart, String)> {
        let other = |error| (CannotStart::Other, error);
        let pc = self.devices.pc.as_ref();
        let away = pc.is_locked().then_some(Away::Locked);
        let microphones = &self.devices.microphones;
        let microphone_users = microphones
            .users()
            .map_err(|error| (CannotStart::MicrophoneList, error))?;
        let voice_detector = (self.devices.load_voice_detector)()
            .map_err(|error| (CannotStart::VoiceDetector, error))?;
        // Of a "Delete all" that a crash or an open file kept from the end.
        if let Err(error) = remove(&deleted_folder(&self.folder)) {
            log::error!("Deleted data of all-day listening is still there: {error}");
        }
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
            keep: Arc::clone(&self.keep),
            records_calls: self.devices.records_calls,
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
            resumes: self.resumes,
        };
        let engine =
            Running::start(parts, on_a_thread()).map_err(|error| other(error.to_string()))?;
        let engine = Arc::new(engine);
        let backend = self.backend.clone();
        let follows_default = move || {
            let settings = backend.db().and_then(|db| db.get_settings());
            settings.is_ok_and(|settings| app::chosen_microphone(&settings).is_none())
        };
        // Without them a locked PC or a call would be listened to, so it is
        // not open.
        let pc = pc::follow(pc, &engine, away, follows_default).map_err(other)?;
        let calls = calls::follow(microphones, &engine, self.look.clone())
            .map_err(|error| (CannotStart::MicrophoneList, error))?;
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
