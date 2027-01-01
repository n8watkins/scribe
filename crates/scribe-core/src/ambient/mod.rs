//! All-day listening inside Scribe: opens its engine (`scribe-ambient`), tells
//! it of every dictation, and closes it.
//!
//! **Nothing exists until the user has set it up** ([`is_set_up`]): no
//! engine, no folder, no thread, no microphone, and none of its keys is
//! registered with the system (`crate::hotkeys`).
//!
//! **Calls are recorded by the same engine**, and the user may want only
//! those: the setting `calls_ask`, in an app that has the screens for it
//! (`Host::records_calls`). Then the engine is open with listening off. It
//! reads which apps have the microphone and hears nothing before a yes. With
//! that setting off again the engine opens only to keep the rules for what is
//! stored, and watches nothing. [`on_calls`] says what there is to show, and
//! docs/CALLS.md what the pages do with it.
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
//! - "ambient-at-once" lives for one press of "Someone's here", or of "Stop"
//!   for a recorded call.
//! - "ambient-room-test" lives for one go at the room test of the setup, the
//!   one thing that works without an engine ([`room_test`]).
//! - "ambient-shown" tells the shell what to show ([`watch`]).

mod app;
pub(crate) mod calls;
pub mod copies;
pub mod on_calls;
pub mod pages;
pub(crate) mod pc;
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
    store::{AmbientStore, Keep, Uuid},
    About, Answer, Away, Dictated, Engine, Parts, Question, QuestionId, Running, Status, Stay,
    Turned,
};

pub(crate) use self::app::Devices;
pub use self::room_test::{RoomState, RoomTest};
use self::{
    app::Scribe,
    on_calls::{Calls, CallsState, Choice},
    pc::{Following, Pc},
    reports::Report,
    shown::{CannotStart, Main, Shown},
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

/// Whether Scribe asks about calls: the user wants it, and this app can.
fn asks_about_calls(host: &dyn Host, settings: &AppSettings) -> bool {
    settings.calls_ask && host.records_calls()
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
    /// It follows the PC and who has the microphone. Otherwise it was opened
    /// only for what is stored.
    watches: bool,
    /// It was opened for what is stored, and that is nothing: it has ended.
    nothing_stored: Arc<AtomicBool>,
    orders: Sender<Order>,
    set_up: Arc<AtomicBool>,
    /// As [`asks_about_calls`] says.
    asks_about_calls: Arc<AtomicBool>,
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

    /// The settings are these now. Opens the engine once setup is complete or
    /// calls are asked about, and takes another microphone, away rule or Keep
    /// setting. (Whether it starts with Scribe counts at the next start.)
    pub(crate) fn follow(&self, core: &Core, settings: &AppSettings) {
        let set_up = is_set_up(settings);
        let can_record = core.host().records_calls();
        let asks = asks_about_calls(core.host().as_ref(), settings);
        let watches = set_up || asks;
        let mut state = lock(&self.0);
        let Some(devices) = state.devices.clone().filter(|_| !state.deleting) else {
            return;
        };
        // What it follows is chosen when it opens. In an app without calls it
        // stays open when the setup is taken back.
        let other = |open: &mut Open| open.watches != watches && (watches || can_record);
        if let Some(old) = state.open.take_if(other) {
            state.open = Some(open(core, devices, settings, Some(old.ended)));
            return;
        }
        match &mut state.open {
            None if watches || (can_record && folder(core.paths()).exists()) => {
                state.open = Some(open(core, devices, settings, None));
            }
            None => {}
            Some(open) => {
                if open.set_up.swap(set_up, Ordering::SeqCst) != set_up {
                    open.look.again();
                }
                if open.asks_about_calls.swap(asks, Ordering::SeqCst) != asks {
                    let _ = open.orders.send(Box::new(|engine| {
                        if let Err(error) = engine.records_calls_changed() {
                            log::error!("\"Ask to record calls\" can't be followed: {error}");
                        }
                    }));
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

    /// "Someone's here": closes the microphone until everyone said yes. Where
    /// only calls are recorded there is no microphone to open again, so it
    /// ends the recording and asks nothing. Returns at once, and waits for
    /// nothing that was asked before.
    pub fn someone_is_here(&self) {
        let Some(set_up) = self.of_open(|open| Arc::clone(&open.set_up)) else {
            return;
        };
        self.at_once(move |engine| {
            let done = match (set_up.load(Ordering::SeqCst), engine.recording()) {
                (true, _) => engine.someone_is_here(),
                (false, Some(call)) => engine.stop_recording(call.id).map(drop),
                (false, None) => Ok(()),
            };
            if let Err(error) = done {
                log::error!("The guest check: {error}");
            }
        });
    }

    /// Like [`Self::order`], but for what closes a microphone: it waits for
    /// nothing that was asked before.
    fn at_once(&self, what: impl Fn(&Engine) + Clone + Send + 'static) {
        let Some(engine) = self.engine() else {
            // It is still being opened, or there is none.
            return self.order(what);
        };
        let look = self.look();
        let done = thread::Builder::new()
            .name("ambient-at-once".into())
            .spawn({
                let what = what.clone();
                move || {
                    what(&engine);
                    if let Some(look) = look {
                        look.again();
                    }
                }
            });
        if let Err(error) = done {
            log::error!("All-day listening has no thread to do it at once: {error}");
            self.order(what);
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
                // Paused by the user. A call that is recorded meanwhile goes
                // on, and the room is heard after it.
                Main::Resume if matches!(status, Status::Paused { .. }) => {
                    engine.turn_on().map(drop)
                }
                // That would end the recording.
                Main::Resume if engine.recording().is_some() => Ok(()),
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

    /// What listening waits for an answer to; a call that is asked about only
    /// to record it is in [`Self::calls`]. Never waits itself, like
    /// [`Self::status`].
    pub fn question(&self) -> Option<Question> {
        let engine = self.engine_set_up()?;
        let asked = engine.question()?;
        shown::is_for_listening(&asked.about, engine.status()).then_some(asked)
    }

    /// The user answers what is asked, or was a moment ago. For a page that
    /// tells the engine itself, before it does.
    pub fn is_answered(&self) {
        if let Some(look) = self.look() {
            look.answered();
        }
    }

    fn look(&self) -> Option<Look> {
        self.of_open(|open| open.look.clone())
    }

    fn of_open<T>(&self, get: impl FnOnce(&Open) -> T) -> Option<T> {
        lock(&self.0).open.as_ref().map(get)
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

    /// A click on one of the two buttons of a question that was shown
    /// ([`shown::Asking`]). One that comes too late, or meets another question
    /// by now, answers nothing. Returns at once, and tells `done` what became
    /// of it on another thread, unless Scribe closes first.
    pub fn answer_asking(
        &self,
        number: u64,
        yes: bool,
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
            let answered = match shown::answer(&asked.about, yes) {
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
            match &answered {
                Ok(true) => log::info!("A question of all-day listening was answered"),
                Ok(false) => log::info!("An answer to all-day listening came too late"),
                Err(error) => log::error!("An answer to all-day listening failed: {error}"),
            }
            done(Answered::of(answered));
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

    /// What to show, or `None` when there is no engine or listening is not set
    /// up. Never waits, so the window's thread may ask.
    pub fn status(&self) -> Option<Status> {
        self.engine_set_up().map(|engine| engine.status())
    }

    fn engine_set_up(&self) -> Option<Arc<Running>> {
        let set_up = self.of_open(|open| open.set_up.load(Ordering::SeqCst))?;
        self.engine().filter(|_| set_up)
    }

    /// What the tray and the mark show, as it is right now, for the Timeline;
    /// `None` before the setup. Never waits either.
    pub fn shown(&self) -> Option<Shown> {
        let (look, set_up) = self.look_and_set_up()?;
        look.now(self.engine().as_deref(), &set_up)
    }

    fn look_and_set_up(&self) -> Option<(Look, Arc<AtomicBool>)> {
        self.of_open(|open| (open.look.clone(), Arc::clone(&open.set_up)))
    }

    // ---- Calls ----

    /// What there is to show of calls, as it is right now. A shell is told of
    /// every change ([`crate::events::CoreEvent::Calls`]), so this is for a
    /// page that opens. Never waits.
    pub fn calls(&self) -> Calls {
        let Some((look, set_up)) = self.look_and_set_up() else {
            return Calls::default();
        };
        look.calls_now(self.engine().as_deref(), &set_up)
    }

    /// Whether Scribe asks about calls, beside the switch that says it should.
    /// Never waits either.
    pub fn calls_state(&self) -> CallsState {
        let state = self.of_open(|open| {
            let asks = open.asks_about_calls.load(Ordering::SeqCst);
            let cannot_start = *lock(&open.cannot_start);
            match cannot_start {
                Some(why) if asks || !open.watches => CallsState::CannotStart(why),
                _ if !asks => CallsState::Off,
                _ if lock(&open.engine).is_some() => CallsState::On,
                _ => CallsState::Opening,
            }
        });
        state.unwrap_or_default()
    }

    /// Whether there may be recorded calls, or what else the Timeline kept,
    /// without listening being set up.
    fn may_have_calls(&self, core: &Core) -> bool {
        let stored = self.of_open(|open| !open.nothing_stored.load(Ordering::SeqCst));
        core.host().records_calls() && stored == Some(true)
    }

    /// A click on one of the buttons of [`on_calls::CallQuestion`], which has
    /// that number. One that comes too late, or meets another question by now,
    /// answers nothing. Returns at once, and tells `done` what became of it on
    /// another thread, unless Scribe closes first: one that failed has to be
    /// said where it was given.
    pub fn answer_call(
        &self,
        number: u64,
        choice: Choice,
        done: impl FnOnce(Answered) + Send + 'static,
    ) {
        let Some(look) = self.look() else {
            return done(Answered::TooLate);
        };
        self.order(move |engine| {
            let asked = look.asked(number);
            let Some(asked) = asked.filter(|asked| matches!(asked.about, About::Call { .. }))
            else {
                log::info!("A click on a question about a call came too late");
                return done(Answered::TooLate);
            };
            look.answered();
            let answered = engine.answer(asked.id, choice.answer());
            match &answered {
                Ok(true) => log::info!("A question about a call was answered: {choice:?}"),
                Ok(false) => log::info!("An answer about a call came too late"),
                Err(error) => log::error!("An answer about a call failed: {error}"),
            }
            done(Answered::of(answered));
        });
    }

    /// "Stop" for the recorded call with that id. What was recorded stays.
    /// Returns at once, and waits for nothing that was asked before. On
    /// another thread, `done` is told whether both sides are closed now. If
    /// not, **the microphone may still be open**, and the user has to hear that
    /// ([`on_calls::not_stopped`]).
    pub fn stop_recording(&self, call: Uuid, done: impl Fn(bool) + Clone + Send + 'static) {
        self.at_once(move |engine| {
            let stopped = engine.stop_recording(call);
            match &stopped {
                Ok(stopped) => log::info!("Stop for a recorded call: {stopped}"),
                Err(error) => log::error!("A recorded call can't be stopped: {error}"),
            }
            done(stopped.is_ok());
        });
    }

    /// "Still on the call", for [`on_calls::NoticeKind::StillOnTheCall`].
    /// Returns at once.
    pub fn still_on_the_call(&self, call: Uuid) {
        self.at_once(move |engine| {
            if !engine.still_on_the_call(call) {
                log::info!("\"Still on the call\" came too late");
            }
        });
    }

    // ---- Its start ----

    /// How far listening got with its start. Never waits either.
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

    /// Opens it once more, if it could not start, for listening and for calls.
    /// Returns at once.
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

/// What became of an answer ([`Listening::answer_asking`],
/// [`Listening::answer_call`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answered {
    Taken,
    /// It was not asked any more, or was no answer to it. Nothing changed.
    TooLate,
    /// It could not be taken. It is still asked, and nothing is heard or
    /// recorded that was not before.
    Failed,
}

impl Answered {
    fn of<E>(answered: Result<bool, E>) -> Self {
        match answered {
            Ok(true) => Answered::Taken,
            Ok(false) => Answered::TooLate,
            Err(_) => Answered::Failed,
        }
    }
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

/// `after` is closed when the engine that this one replaces has let go of the
/// files.
fn open(
    core: &Core,
    devices: Devices,
    settings: &AppSettings,
    after: Option<Receiver<()>>,
) -> Open {
    let host = core.host();
    let asks_when_away = settings.listening_asks_when_away;
    let keep = Arc::new(Mutex::new(app::keep(settings)));
    let (orders, todo) = unbounded();
    let (end, ended) = unbounded::<()>();
    let place = Arc::new(Mutex::new(None));
    let cannot_start = Arc::default();
    let nothing_stored = Arc::default();
    let set_up = Arc::new(AtomicBool::new(is_set_up(settings)));
    let asks = asks_about_calls(host.as_ref(), settings);
    let watches = is_set_up(settings) || asks;
    let asks_about_calls = Arc::new(AtomicBool::new(asks));
    let (look, eyes) = watch::look(asks_when_away, host.records_calls());
    // From here on every dictation is written down for it.
    let (connection, reports) = core.backend().reports().connect();
    let work = Work {
        after,
        host: host.clone(),
        backend: core.backend().clone(),
        devices,
        folder: folder(core.paths()),
        watches,
        nothing_stored: Arc::clone(&nothing_stored),
        set_up: Arc::clone(&set_up),
        asks_about_calls: Arc::clone(&asks_about_calls),
        asks_when_away,
        resumes: settings.listening_starts_with_scribe,
        keep: Arc::clone(&keep),
        connection,
        reports,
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
        core.backend().reports().disconnect_from(connection);
        *lock(&cannot_start) = Some(CannotStart::Other);
    }
    Open {
        engine: place,
        cannot_start,
        watches,
        nothing_stored,
        orders,
        set_up,
        asks_about_calls,
        look,
        microphone: app::chosen_microphone(settings).map(str::to_string),
        asks_when_away,
        keep,
        ended,
    }
}

/// The engine, what it asks of Scribe, and what tells it of the PC and of
/// calls until that is dropped, if anything does.
type Opened = (
    Arc<Running>,
    Arc<Scribe>,
    Option<(Following, Box<dyn Send>)>,
);

/// What the "ambient-dictations" thread works with. No [`Core`]: that would
/// keep itself alive.
struct Work {
    after: Option<Receiver<()>>,
    host: Arc<dyn Host>,
    backend: BackendState,
    devices: Devices,
    folder: PathBuf,
    watches: bool,
    nothing_stored: Arc<AtomicBool>,
    set_up: Arc<AtomicBool>,
    asks_about_calls: Arc<AtomicBool>,
    asks_when_away: bool,
    resumes: bool,
    keep: Arc<Mutex<Keep>>,
    /// Names `reports`: another engine may take its place.
    connection: u64,
    reports: Receiver<Report>,
    orders: Receiver<Order>,
    engine: Arc<Mutex<Option<Arc<Running>>>>,
    cannot_start: Arc<Mutex<Option<CannotStart>>>,
    look: Look,
    eyes: Eyes,
}

impl Work {
    fn run(self) {
        if let Some(after) = &self.after {
            // Nothing is ever sent: it is closed.
            let _ = after.recv();
        }
        let (engine, app, following) = match self.open() {
            Ok(Some(open)) => open,
            Ok(None) => {
                self.backend.reports().disconnect_from(self.connection);
                self.nothing_stored.store(true, Ordering::SeqCst);
                return;
            }
            Err((why, error)) => {
                log::error!("All-day listening can't open: {error}");
                self.backend.reports().disconnect_from(self.connection);
                // From here on it may be tried again.
                *lock(&self.cannot_start) = Some(why);
                self.say_that_it_cannot_start();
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

    fn say_that_it_cannot_start(&self) {
        let (title, body) = if self.set_up.load(Ordering::SeqCst) {
            (
                "All-day listening couldn't start",
                "Dictation works as usual. The Timeline says why, and can try again.",
            )
        } else if self.asks_about_calls.load(Ordering::SeqCst) {
            (
                "Scribe can't ask about calls",
                "Dictation works as usual. Restart Scribe to try again.",
            )
        } else {
            // The user has turned all of it off.
            return;
        };
        app::notify(self.host.as_ref(), title, body);
    }

    /// Whether there is anything to open it for when it watches nothing.
    fn has_something_stored(&self) -> Result<bool, String> {
        let store = AmbientStore::open(&self.folder).map_err(|error| error.to_string())?;
        let is_empty = store.is_empty().map_err(|error| error.to_string())?;
        Ok(!is_empty)
    }

    /// `None` when it would only be for what is stored, and that is nothing.
    fn open(&self) -> Result<Option<Opened>, (CannotStart, String)> {
        let other = |error| (CannotStart::Other, error);
        if !self.watches && !self.has_something_stored().map_err(other)? {
            return Ok(None);
        }
        let pc = self.devices.pc.as_ref();
        let away = (self.watches && pc.is_locked()).then_some(Away::Locked);
        let microphones = &self.devices.microphones;
        let microphone_users = match self.watches {
            true => microphones
                .users()
                .map_err(|error| (CannotStart::MicrophoneList, error))?,
            false => Vec::new(),
        };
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
            asks_about_calls: Arc::clone(&self.asks_about_calls),
            microphone: Arc::clone(&self.devices.microphone),
            call_sound: self.devices.call_sound.clone(),
            voice_detector,
            look: self.look.clone(),
            pc: Arc::clone(&self.devices.pc),
            keep: Arc::clone(&self.keep),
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
        if !self.watches {
            return Ok(Some((engine, app, None)));
        }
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
        Ok(Some((engine, app, Some((pc, calls)))))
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
