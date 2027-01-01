//! On, off and paused; the dictations; and what has to be done all the time.
//!
//! **Locks**, always taken in this order: `switch` (what the user wants),
//! `ears` (only while the listener is given a command), `core` (the database).
//! The app is asked about dictations and told news with none of them held.
//! `shown`, `news` and `questions` are held for a moment only, by whoever
//! reads or changes them, and with no other lock taken while they are.
//! `call` has the two sides of a recorded call. It is taken where `ears` is,
//! never together with it (`recording.rs`).
//!
//! **Questions.** A guest or a call closes the microphone before `switch` is
//! taken, which may be held for seconds while something is written. And the
//! microphone is opened only after `questions` said, with `ears` held, that
//! it may: so whatever comes first, the last word is that it is closed.
//!
//! **The room and a call are never heard at the same time.** `questions`
//! starts no recording while the room may be heard, and lets nobody open the
//! room from that yes until both sides of the call are closed.
//!
//! Whether anybody is still there is asked, answered and given up in the same
//! place, by anyone and at once, also by a dictation. When the microphone has
//! to follow, `questions` remembers it, and whoever has the time next moves
//! it: [`Engine::follow`], a few times a second at the latest.

use std::{
    fmt, io,
    path::PathBuf,
    sync::{atomic::Ordering, Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use crossbeam_channel::{unbounded, Sender};
use scribe_ambient_audio::{
    self as audio, Clock, Disk, Event, Listener, Rules, Scorer, ServiceError, Space,
    State as Hearing, Time,
};
use scribe_ambient_store::{self as store, AmbientStore, NewDictation, Reason};

use crate::{
    app::{App, Dictated, MayListen, News, Speech, Stop},
    calls::recover_calls,
    core::{worse, Core, FromCall, Shared},
    ears::{Ears, Hire, OnEvent},
    memory::{Memory, Mode},
    questions::{Answer, MicrophoneUser, Question, QuestionId, Questions},
    recording::{Recorder, ShownCall},
    still_there::{Stay, StillThere},
};

/// How often the listening thread and the app are asked whether all is well.
const CHECK: Duration = Duration::from_secs(1);
/// After a listening thread died, the next one is started at once, and then
/// not more often than this.
const HIRE: Duration = Duration::from_secs(60);

/// What the engine works with.
#[derive(Clone)]
pub struct Parts {
    /// Listening's own folder, with its database and audio.
    pub folder: PathBuf,
    pub app: Arc<dyn App>,
    pub speech: Arc<dyn Speech>,
    pub disk: Arc<dyn Disk>,
    pub clock: Arc<dyn Clock>,
    pub rules: Rules,
    /// Why it must not listen from its first moment on, as
    /// [`Engine::set_away`]: Windows may start Scribe on a locked PC.
    pub away: Option<Away>,
    /// The other apps that have the microphone open already, as
    /// [`Engine::microphone_users`]: they are asked about before listening
    /// opens it.
    pub microphone_users: Vec<MicrophoneUser>,
    /// As [`Engine::set_asks_when_away`].
    pub asks_when_away: bool,
    /// Whether it listens again when it did at the last end. A pause of the
    /// user's own stays either way. Without this it begins turned off, also
    /// when a pause for a while would have ended by itself.
    pub resumes: bool,
}

#[derive(Debug)]
pub enum Error {
    Store(store::Error),
    /// The listening thread can't be started.
    Listening(io::Error),
    /// The listening thread did not answer: the microphone may still be open.
    StillOpen,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Store(error) => error.fmt(f),
            Self::Listening(error) => write!(f, "listening can't be started: {error}"),
            Self::StillOpen => write!(f, "the microphone may still be open"),
        }
    }
}

impl std::error::Error for Error {}

impl From<store::Error> for Error {
    fn from(error: store::Error) -> Self {
        Self::Store(error)
    }
}

/// What the key did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Turned {
    On,
    Off,
    /// Nothing: setup comes first, so open it.
    SetupFirst,
    /// Nothing but this: the guest question is asked again
    /// ([`Engine::question`]).
    GuestCheck,
    /// A call was recorded though listening is off. It is not any more, and
    /// listening stays off.
    CallStopped,
}

/// Why listening rests though it is turned on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Away {
    Locked,
    /// Nobody said that they are still there, or nobody has used the PC since
    /// long before it woke or Scribe started. The next key or mouse movement
    /// ends it. The engine says so itself.
    NobodyAnswered,
    /// Another app has the microphone and not everyone agreed. The engine
    /// says so itself, from [`Engine::microphone_users`]. Also while a call is
    /// recorded, since the room is not heard then: [`Engine::recording`] says
    /// that one is.
    Call,
    /// Somebody is here who has not said yes. The engine says so itself, from
    /// [`Engine::someone_is_here`].
    Guest,
}

/// What to show: one of these at any time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// All-day listening is not used.
    Off,
    /// The microphone is being opened.
    Starting,
    Listening,
    /// Turned off with the key, or until a time.
    Paused {
        until: Option<Time>,
    },
    Away(Away),
    Problem(Problem),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    /// It is turned on and hears nothing.
    NotHearing(audio::Reason),
    /// It hears, and nothing can be written to the database just now. The
    /// audio is saved.
    NotSaved,
    /// The listening thread died; it is started again within a minute.
    Died,
    /// It does not answer, so the microphone may be open whatever was asked.
    Stuck,
}

/// What the page and the tray show, kept apart from the database so that it
/// is right while something long goes on there.
pub(crate) struct Shown {
    mode: Mode,
    away: Option<Away>,
    hearing: Hearing,
    pub space: Space,
    broken: Option<ServiceError>,
    /// A side of a recorded call was told to close and does not answer.
    pub call_is_stuck: bool,
    /// The last thing heard could not be written to the database.
    pub not_saved: bool,
    /// The microphone was closed on purpose, so when it hears again somebody
    /// has to be told.
    rested: bool,
    /// It hears again after that, and nobody was told yet.
    opened: bool,
}

impl Shown {
    pub fn away_reason(&self) -> Reason {
        match self.away {
            Some(Away::Locked) => Reason::Locked,
            Some(Away::NobodyAnswered) => Reason::NobodyAnswered,
            Some(Away::Call) => Reason::Call,
            Some(Away::Guest) => Reason::Guest,
            None => Reason::Paused,
        }
    }

    fn status(&self) -> Status {
        // Stuck comes before everything: "paused" would be a promise.
        if self.call_is_stuck {
            return Status::Problem(Problem::Stuck);
        }
        match (self.broken, self.mode, self.away, self.hearing) {
            (Some(ServiceError::Stuck), ..) => Status::Problem(Problem::Stuck),
            (_, Mode::Off, ..) => Status::Off,
            (_, Mode::Paused { until }, ..) => Status::Paused { until },
            (_, _, Some(away), _) => Status::Away(away),
            (Some(ServiceError::Gone), ..) => Status::Problem(Problem::Died),
            (.., Hearing::Listening) if self.not_saved => Status::Problem(Problem::NotSaved),
            (.., Hearing::Listening) => Status::Listening,
            (.., Hearing::Starting) => Status::Starting,
            (.., Hearing::NotHearing { reason, .. }) => match reason {
                audio::Reason::NotRunning
                | audio::Reason::Off
                | audio::Reason::Paused
                | audio::Reason::Away => Status::Starting,
                _ => Status::Problem(Problem::NotHearing(reason)),
            },
        }
    }
}

/// What the listener was last told to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Told {
    Start,
    Stop(audio::Reason),
}

struct Switch {
    mode: Mode,
    /// It could not be written down yet.
    unsaved: bool,
    away: Option<Away>,
    may: MayListen,
    told: Option<Told>,
    check_due: Duration,
    /// When a dead listening thread may be replaced again.
    hire_due: Duration,
}

impl Switch {
    /// `away` is why it rests though it is turned on.
    fn wants(&self, away: Option<Away>) -> Told {
        match self.mode {
            Mode::Off => Told::Stop(audio::Reason::Off),
            Mode::Paused { .. } => Told::Stop(audio::Reason::Paused),
            Mode::On if self.may == MayListen::SetupFirst => Told::Stop(audio::Reason::Off),
            Mode::On if away.is_some() => Told::Stop(audio::Reason::Away),
            Mode::On => Told::Start,
        }
    }

    /// Whether the user has it on, whatever keeps it from listening.
    fn is_on(&self) -> bool {
        self.mode == Mode::On && self.may == MayListen::Yes
    }
}

/// All-day listening, without threads of its own: [`crate::Running`] adds
/// them.
///
/// **Every method may block**, some for seconds: never call one on the thread
/// that draws the window, except [`Engine::status`], [`Engine::question`],
/// [`Engine::recording`] and [`Engine::space`]. The dictation calls belong on
/// one thread of their own, in the order things happened.
pub struct Engine {
    pub(crate) parts: Parts,
    pub(crate) hire: Hire,
    pub(crate) stop: Arc<Stop>,
    pub(crate) shown: Arc<Mutex<Shown>>,
    pub(crate) shown_call: Arc<Mutex<ShownCall>>,
    news: Arc<Mutex<Vec<News>>>,
    pub(crate) questions: Arc<Mutex<Questions>>,
    events: Sender<Event>,
    pub(crate) from_calls: Sender<FromCall>,
    switch: Mutex<Switch>,
    ears: Mutex<Option<Box<dyn Ears>>>,
    pub(crate) call: Mutex<Option<Recorder>>,
    core: Mutex<Core>,
    /// Reads for the page, so that they never wait for the core.
    pub(crate) reader: Mutex<AmbientStore>,
    pub(crate) scorer: Mutex<Box<dyn Scorer>>,
}

impl Engine {
    /// Opens the database, puts right what a crash left, and listens if it
    /// was on. The order matters:
    ///
    /// 1. The audio side mends the files the database does not know. It asks
    ///    [`AmbientStore::knows`], which is also true for deleted phrases.
    /// 2. Each is added the way a new phrase is, so one from deleted minutes
    ///    is erased and one from a dictation is held.
    /// 3. The same for a recorded call, which ends with that: it never goes on
    ///    without a new yes.
    /// 4. The database finishes deletions and gives up what has no file.
    /// 5. The app says what became of the dictations.
    /// 6. What was held for a call nobody had agreed to is erased.
    /// 7. Only then does a new listener write files.
    pub fn open(parts: Parts, hire: Hire) -> Result<Self, Error> {
        let now = parts.clock.now();
        let writer = AmbientStore::open(&parts.folder)?;
        let reader = AmbientStore::open(&parts.folder)?;
        let mut memory = Memory::load(&writer, now.steady)?;
        let mode = match memory.mode {
            Mode::On | Mode::Paused { until: Some(_) } if !parts.resumes => Mode::Off,
            mode => mode,
        };
        let unsaved = mode != memory.mode;
        let may = parts.app.may_listen();
        let away = parts.away;
        let locked = away == Some(Away::Locked);
        // Windows starts Scribe by itself, maybe with nobody there.
        let would_listen = mode == Mode::On && may == MayListen::Yes && !locked;
        let last_input = (would_listen && parts.asks_when_away)
            .then(|| parts.app.last_input())
            .flatten();
        let left = memory.unanswered;
        let still_there = StillThere::new(parts.asks_when_away, left, locked, last_input, now);
        let held = std::mem::take(&mut memory.held);
        let mut questions = Questions::new(memory.guest, held, still_there, now.time);
        if mode == Mode::Off {
            questions.put_guest_away();
        }
        questions.set_locked(away.is_some(), now.time);
        questions.set_records(parts.app.records_calls(), now.time);
        questions.microphone_users(&parts.microphone_users, now);
        let questions = Arc::new(Mutex::new(questions));
        let stop = Arc::new(Stop::default());
        let news = Arc::new(Mutex::new(Vec::new()));
        let shown = Arc::new(Mutex::new(Shown {
            mode,
            away: None,
            hearing: Hearing::Starting,
            space: Space::Enough,
            broken: None,
            call_is_stuck: false,
            not_saved: false,
            rested: true,
            opened: false,
        }));
        let (events, inbox) = unbounded();
        let (from_calls, calls_inbox) = unbounded();
        let shared = Shared {
            stop: Arc::clone(&stop),
            shown: Arc::clone(&shown),
            news: Arc::clone(&news),
            questions: Arc::clone(&questions),
        };
        let core = Core::new(writer, memory, &parts, shared, inbox, calls_inbox);
        let scorer = Mutex::new(parts.app.voice_detector());
        let engine = Self {
            parts,
            hire,
            stop,
            shown,
            shown_call: Arc::default(),
            news,
            questions,
            events,
            from_calls,
            call: Mutex::new(None),
            switch: Mutex::new(Switch {
                mode,
                unsaved,
                away,
                may,
                told: None,
                check_due: now.steady + CHECK,
                hire_due: Duration::ZERO,
            }),
            ears: Mutex::new(None),
            core: Mutex::new(core),
            reader: Mutex::new(reader),
            scorer,
        };
        let until = engine.take_in(mode)?;
        // What it could not do is done at the next start.
        log_error("A recorded call can't be finished", engine.take_in_calls());
        let recovered = engine.with_core(|core| core.store.recover())?;
        if recovered.lost + recovered.back > 0 {
            log::info!(
                "All-day listening: {} phrases lost their audio, {} got it back",
                recovered.lost,
                recovered.back
            );
        }
        engine.ask_about_dictations(true);
        engine.with_core(|core| {
            core.check_stop();
            core.settle_questions()?;
            core.sort_held()
        })?;
        {
            let mut switch = lock(&engine.switch);
            engine.listen(until)?;
            if engine.apply(&mut switch).is_err() {
                log::error!("The listening thread does not answer");
            }
        }
        engine.tell();
        Ok(engine)
    }

    fn take_in(&self, mode: Mode) -> Result<Time, Error> {
        let mut scorer = lock(&self.scorer);
        let until = self.with_core(|core| core.take_in(mode, &self.parts.rules, &mut **scorer))?;
        Ok(until)
    }

    /// Only at the start: later one may be recorded.
    fn take_in_calls(&self) -> Result<(), Error> {
        let (clock, rules) = (&*self.parts.clock, &self.parts.rules);
        let mut scorer = lock(&self.scorer);
        let found =
            self.with_core(|core| recover_calls(&mut core.store, clock, rules, &mut **scorer))?;
        if found > 0 {
            log::info!("A recorded call was cut off: {found} phrases were found again");
        }
        Ok(())
    }

    /// Puts a new listener to work. It accounts for the time since `until`.
    fn listen(&self, until: Time) -> Result<(), Error> {
        let parts = &self.parts;
        let listener = Listener::new(
            &parts.folder,
            parts.rules.clone(),
            parts.app.voice_detector(),
            parts.app.microphone(),
            Arc::clone(&parts.disk),
            Arc::clone(&parts.clock),
            Some(until),
        );
        let (events, shown) = (self.events.clone(), Arc::clone(&self.shown));
        let on_event: OnEvent = Box::new(move |event| {
            match &event {
                Event::State(state) => {
                    let mut shown = lock(&shown);
                    shown.hearing = *state;
                    if *state == Hearing::Listening && shown.rested {
                        (shown.rested, shown.opened) = (false, true);
                    }
                }
                Event::Space(space) => lock(&shown).space = *space,
                _ => {}
            }
            let _ = events.send(event);
        });
        let ears = (self.hire)(listener, on_event).map_err(Error::Listening)?;
        *lock(&self.ears) = Some(ears);
        Ok(())
    }

    /// Works with the database, with everything heard so far in it.
    pub(crate) fn with_core<T>(&self, work: impl FnOnce(&mut Core) -> T) -> T {
        let mut core = lock(&self.core);
        core.drain();
        work(&mut core)
    }

    pub(crate) fn tell(&self) {
        let opened = std::mem::take(&mut lock(&self.shown).opened);
        if opened {
            self.parts.app.microphone_opened();
        }
        let news = std::mem::take(&mut *lock(&self.news));
        for one in news {
            self.parts.app.tell(one);
        }
    }

    // ---- On, off, away ----

    /// The key. It works during a dictation, which has a microphone of its
    /// own. Turned off, the microphone is closed when this returns, and it
    /// stays off over a restart.
    ///
    /// While the guest check waits it only brings that question back. During
    /// a call it turns listening on, and the question about the call is still
    /// to be answered.
    ///
    /// While a call is recorded it always stops that, and never opens
    /// anything: with listening on, both are off after it. With listening
    /// off, only the recording ends ([`Turned::CallStopped`]).
    pub fn toggle(&self) -> Result<Turned, Error> {
        let is_on = lock(&self.switch).is_on();
        if !is_on && self.stop_any_recording()? {
            return Ok(Turned::CallStopped);
        }
        self.switch_over()
    }

    fn switch_over(&self) -> Result<Turned, Error> {
        self.user_is_here();
        let mut switch = lock(&self.switch);
        switch.may = self.parts.app.may_listen();
        let (turned, mode) = if switch.may == MayListen::SetupFirst {
            (Turned::SetupFirst, switch.mode)
        } else if lock(&self.questions).bring_guest_back() {
            (Turned::GuestCheck, switch.mode)
        } else if switch.mode == Mode::On {
            (Turned::Off, Mode::Paused { until: None })
        } else {
            lock(&self.questions).turned_on();
            (Turned::On, Mode::On)
        };
        self.set_mode(&mut switch, mode)?;
        drop(switch);
        self.tell();
        Ok(turned)
    }

    /// For the settings switch and the end of setup. Does what the key does,
    /// and nothing when it is on already and no guest check waits. A call that
    /// is recorded goes on: the room is heard after it.
    pub fn turn_on(&self) -> Result<Turned, Error> {
        let on = lock(&self.switch).mode == Mode::On;
        if on && !lock(&self.questions).guest_waits() {
            self.user_is_here();
            self.follow()?;
            return Ok(Turned::On);
        }
        self.switch_over()
    }

    /// Not paused but not used any more: the settings switch. A guest check
    /// still waits, but nobody is asked until it is turned on again.
    pub fn turn_off(&self) -> Result<(), Error> {
        let mut switch = lock(&self.switch);
        {
            let mut questions = lock(&self.questions);
            questions.put_guest_away();
            questions.still_there.turned_off(self.parts.clock.now());
        }
        self.set_mode(&mut switch, Mode::Off)
    }

    /// Off for a while: it comes back by itself, also after a restart. Does
    /// nothing when it is off.
    pub fn pause_for(&self, length: Duration) -> Result<(), Error> {
        let mut switch = lock(&self.switch);
        if switch.mode == Mode::Off {
            return Ok(());
        }
        self.user_is_here();
        let now = self.parts.clock.now().time;
        let until = Some(Time(now.0.saturating_add(length.as_micros() as i64)));
        self.set_mode(&mut switch, Mode::Paused { until })
    }

    /// The PC was locked; `None` when that is over. It answers neither a
    /// guest check nor a call. Whether anybody is still there it does answer:
    /// a lock with no, and unlocking with yes. A call that is recorded ends
    /// with a lock, and is asked about again after it.
    pub fn set_away(&self, away: Option<Away>) -> Result<(), Error> {
        let now = self.parts.clock.now().time;
        lock(&self.questions).set_locked(away.is_some(), now);
        // Before anything that may take long, and `apply` tells if it fails.
        log_error("A call can't be ended as it should", self.follow_call());
        let locks = away == Some(Away::Locked);
        if locks {
            self.last_look();
        }
        let mut switch = lock(&self.switch);
        switch.away = away;
        {
            let now = self.parts.clock.now();
            let mut questions = lock(&self.questions);
            if locks {
                questions.still_there.locks(now);
            } else {
                questions.still_there.unlocks(now);
            }
        }
        self.apply(&mut switch)
    }

    // ---- Whether anybody is still there ----

    /// Whether to ask when nobody uses the PC, or to rest only while it is
    /// locked. A question that is on the screen goes away with it.
    pub fn set_asks_when_away(&self, asks: bool) -> Result<(), Error> {
        let now = self.parts.clock.now();
        lock(&self.questions).still_there.set_rule(asks, now);
        self.follow()
    }

    /// "I'm staying", at any time and also as an [`Answer`]: nobody is asked
    /// for so long. The lock, sleep, a restart and [`Self::turn_off`] end it,
    /// and so does `None`. Does nothing when listening is off.
    pub fn stay(&self, stay: Option<Stay>) -> Result<(), Error> {
        if lock(&self.switch).mode == Mode::Off {
            return Ok(());
        }
        let now = self.parts.clock.now();
        lock(&self.questions).still_there.stay(stay, now);
        self.follow()
    }

    /// The screen went off by itself or was turned off, or is on again. It
    /// waits for nothing.
    pub fn screen(&self, off: bool) {
        let now = self.parts.clock.now();
        lock(&self.questions).still_there.screen(off, now);
    }

    /// Scribe is about to ask that question out loud, and plays nothing
    /// before this said `true`. Everything the microphone hears from here to
    /// [`Self::prompt_ends`] is erased, before there is any text of it: the
    /// prompt has the words in it that are the answer.
    ///
    /// `false`: it is not asked any more, so say nothing.
    ///
    /// The voice has to stop when [`Self::question`] is another one or none:
    /// somebody answered, or dictates.
    pub fn prompt_begins(&self, question: QuestionId) -> bool {
        // What was said until now is a phrase of its own.
        self.cut();
        let now = self.parts.clock.now();
        let begins = lock(&self.questions).prompt_begins(question, now);
        if begins {
            // For a crash, written down before the first word.
            self.with_core(|_| ());
        }
        begins
    }

    /// The voice is silent, not only in the program but in the room: call it
    /// a moment after the last sound was handed to Windows. An answer counts
    /// from here on. Without this call it is over after 30 seconds.
    pub fn prompt_ends(&self) {
        if !lock(&self.questions).is_speaking() {
            return;
        }
        // From before the cut: the next phrase reaches back over it.
        let now = self.parts.clock.now().time;
        self.cut();
        lock(&self.questions).prompt_ends(now);
        let settled = self.with_core(|core| core.settle_questions());
        log_error("Scribe's own voice can't be erased yet", settled);
    }

    /// The user did something in Scribe.
    fn user_is_here(&self) {
        let now = self.parts.clock.now();
        lock(&self.questions).still_there.user(now);
    }

    /// Looks whether the PC was used, if that matters now, and asks if it
    /// has to be asked.
    fn watch(&self) {
        let steady = self.parts.clock.now().steady;
        let too_long = lock(&self.questions).speaks_too_long(steady);
        if too_long {
            self.prompt_ends();
        }
        let wants = lock(&self.questions).wants_to_look(self.parts.clock.now());
        let looked = wants.then(|| self.parts.app.last_input());
        let now = self.parts.clock.now();
        let asked = lock(&self.questions).watch(looked, now);
        if let Some(question) = asked {
            lock(&self.news).push(News::StillThere(question));
        }
    }

    /// Nobody can answer any more from now on. It took a key to lock the PC.
    fn last_look(&self) {
        if lock(&self.questions).still_there.wants_a_last_look() {
            let last_input = self.parts.app.last_input();
            let now = self.parts.clock.now();
            lock(&self.questions).still_there.last_look(last_input, now);
        }
    }

    /// Opens or closes the microphone if [`StillThere`] says something new.
    fn follow(&self) -> Result<(), Error> {
        let changed = lock(&self.questions).still_there.take_changed();
        if changed {
            self.close_for_question()?;
        }
        Ok(())
    }

    // ---- Questions ----

    /// "Someone's here": the microphone is closed when this returns, and only
    /// [`Answer::EveryoneSaidYes`] opens it again, whatever else happens. It
    /// may be pressed at any time, also again while the check waits. It ends
    /// the recording of a call: the guest is heard on it, and nobody asked
    /// them.
    pub fn someone_is_here(&self) -> Result<(), Error> {
        self.user_is_here();
        lock(&self.questions).someone_is_here(self.parts.clock.now().time);
        self.close_for_question()
    }

    /// What is asked now. It never waits for anything, so the window's thread
    /// may ask.
    pub fn question(&self) -> Option<Question> {
        lock(&self.questions).asked()
    }

    /// The answer to that question. `false` when it is not asked any more:
    /// the call is over, or another guest came. Then nothing happens.
    ///
    /// [`Answer::PauseForThisCall`] also takes a yes back while the call goes
    /// on. A pause of the user's own stays, whatever the answer. Every answer
    /// says as well that somebody is there.
    ///
    /// [`Answer::RecordThisCall`] records both sides of it from this moment
    /// on. When that is an error, nothing is recorded and it is still asked.
    pub fn answer(&self, question: QuestionId, answer: Answer) -> Result<bool, Error> {
        if answer == Answer::RecordThisCall {
            return self.record(question);
        }
        let now = self.parts.clock.now();
        if !lock(&self.questions).answer(question, answer, now) {
            return Ok(false);
        }
        self.close_for_question()?;
        Ok(true)
    }

    /// The other apps that have the microphone open, all of them, whenever
    /// that or a name changes. Scribe itself is never one of them. When there
    /// is a new one, the microphone is closed when this returns.
    pub fn microphone_users(&self, users: &[MicrophoneUser]) -> Result<(), Error> {
        let now = self.parts.clock.now();
        if lock(&self.questions).microphone_users(users, now) {
            self.close_for_question()?;
        }
        Ok(())
    }

    /// A question has changed: closes the microphone if one keeps it closed,
    /// writes down what is to be written, and opens it if none does.
    pub(crate) fn close_for_question(&self) -> Result<(), Error> {
        let followed = self.follow_call();
        let open = lock(&self.questions).is_open();
        let reason = self.waits_for().filter(|_| open);
        if let Some(reason) = reason {
            let mut shown = lock(&self.shown);
            if shown.mode == Mode::On {
                shown.away = Some(reason);
            }
            drop(shown);
            // If this fails, `apply` tries again and tells.
            let _ = self.command(|ears| self.stop_ears(ears, audio::Reason::Away));
        }
        let mut switch = lock(&self.switch);
        if reason.is_some() {
            switch.told = None;
        }
        // Erased or released before anything new is heard. What can't be
        // written is tried again all the time.
        let settled = self.with_core(|core| core.settle_questions());
        log_error("An answer can't be written down yet", settled);
        let applied = self.apply(&mut switch);
        drop(switch);
        self.tell();
        followed?;
        applied
    }

    /// The question that keeps it from listening. The guest goes first, and
    /// last the one that nobody answered.
    fn waits_for(&self) -> Option<Away> {
        let questions = lock(&self.questions);
        if questions.guest_waits() {
            Some(Away::Guest)
        } else if questions.call_waits() {
            Some(Away::Call)
        } else {
            let gone = questions.still_there.is_gone();
            gone.then_some(Away::NobodyAnswered)
        }
    }

    /// Why it rests though it is turned on.
    fn away(&self, switch: &Switch) -> Option<Away> {
        match self.waits_for() {
            Some(Away::Guest) => Some(Away::Guest),
            other => switch.away.or(other),
        }
    }

    // ---- What the PC does ----

    /// Windows says the PC is about to sleep. A question whether anybody is
    /// there is over with that: nobody was.
    pub fn sleep(&self) -> Result<(), Error> {
        self.last_look();
        let now = self.parts.clock.now();
        lock(&self.questions).still_there.sleep(now);
        let call_slept = self.call_sleeps(true);
        let slept = self.command(|ears| ears.sleep());
        lock(&self.shown).rested = true;
        let settled = self.with_core(|core| core.settle_questions());
        log_error("An answer can't be written down yet", settled);
        call_slept?;
        still_open(slept)
    }

    /// The PC woke. It does so by itself as well: when nobody used it for
    /// long, the microphone stays closed until somebody does. A call that is
    /// recorded goes on, with a gap, as long as its app is on it.
    pub fn wake(&self) -> Result<(), Error> {
        lock(&self.questions).still_there.wake();
        log_error("A call can't go on as it should", self.call_sleeps(false));
        self.watch();
        let followed = self.follow();
        still_open(self.command(|ears| ears.wake()))?;
        followed
    }

    /// Another microphone was chosen, or Windows has a new default one: an
    /// open stream does not follow by itself.
    pub fn device_changed(&self) -> Result<(), Error> {
        self.call_microphone_changed()?;
        let mut switch = lock(&self.switch);
        if switch.told == Some(Told::Start) {
            let closed = self.command(|ears| self.stop_ears(ears, audio::Reason::NoMicrophone));
            switch.told = None;
            still_open(closed)?;
        }
        self.apply(&mut switch)
    }

    /// [`App::keep`] says something else now. What it keeps no more goes
    /// within moments, and not only at the next daily look.
    pub fn keep_changed(&self) {
        self.with_core(|core| core.keep_is_due());
    }

    pub fn status(&self) -> Status {
        lock(&self.shown).status()
    }

    pub fn space(&self) -> Space {
        let of_call = self.space_of_call().unwrap_or(Space::Enough);
        worse(lock(&self.shown).space, of_call)
    }

    fn set_mode(&self, switch: &mut Switch, mode: Mode) -> Result<(), Error> {
        let changed = switch.mode != mode;
        switch.mode = mode;
        if mode == Mode::On && changed {
            // Before the first sound, so that a crash can't lose the start.
            self.save_mode(switch);
        }
        // The microphone is closed before anything that may take long.
        let applied = self.apply(switch);
        if mode != Mode::On && changed {
            self.save_mode(switch);
        }
        applied
    }

    fn save_mode(&self, switch: &mut Switch) {
        let saved = self.with_core(|core| core.set_mode(switch.mode));
        switch.unsaved = saved.is_err();
        if let Err(error) = saved {
            log::error!("Whether to listen can't be written down yet: {error}");
        }
    }

    /// Makes the listener do what the switch says.
    fn apply(&self, switch: &mut Switch) -> Result<(), Error> {
        let is_on = switch.is_on();
        {
            let now = self.parts.clock.now().time;
            lock(&self.questions).set_on(is_on, now);
        }
        let followed = self.follow_call();
        self.watch();
        let (wants, done) = loop {
            let away = self.away(switch);
            let wants = switch.wants(away);
            {
                let mut shown = lock(&self.shown);
                shown.mode = switch.mode;
                // Until the listener rests, what it tells belongs to before.
                if wants != Told::Start {
                    shown.away = away;
                }
            }
            if switch.told == Some(wants) {
                break (wants, Ok(()));
            }
            let mut may = true;
            let done = self.command(|ears| match wants {
                Told::Start => {
                    let now = self.parts.clock.now().time;
                    may = lock(&self.questions).may_open(now);
                    if may {
                        ears.start()
                    } else {
                        Ok(())
                    }
                }
                Told::Stop(reason) => self.stop_ears(ears, reason),
            });
            // A question came up this very moment: it wants something else.
            if may {
                if wants == Told::Start && matches!(switch.told, Some(Told::Stop(_))) {
                    let now = self.parts.clock.now().time;
                    lock(&self.questions).still_there.came_back(now);
                }
                switch.told = done.is_ok().then_some(wants);
                break (wants, done);
            }
        };
        let saved = self.with_core(|core| core.set_wanted(wants == Told::Start));
        if wants == Told::Start {
            let away = self.away(switch);
            lock(&self.shown).away = away;
        }
        still_open(done)?;
        followed?;
        Ok(saved?)
    }

    /// Without the listener's thread there is nothing to do it: the health
    /// check starts another one.
    fn command(
        &self,
        what: impl FnOnce(&dyn Ears) -> Result<(), ServiceError>,
    ) -> Result<(), ServiceError> {
        let ears = lock(&self.ears);
        let done = match ears.as_deref() {
            Some(ears) => what(ears),
            None => Err(ServiceError::Gone),
        };
        if done == Err(ServiceError::Gone) {
            // The microphone went with its thread.
            self.closed();
        }
        drop(ears);
        if let Err(error) = done {
            self.is_broken(Some(error));
        }
        done
    }

    /// For [`Self::command`]. That the microphone is closed has to be known
    /// before the next command opens it again.
    fn stop_ears(&self, ears: &dyn Ears, reason: audio::Reason) -> Result<(), ServiceError> {
        ears.stop(reason)?;
        self.closed();
        // Only to be opened again at once, as another one.
        if reason != audio::Reason::NoMicrophone {
            lock(&self.shown).rested = true;
        }
        Ok(())
    }

    fn closed(&self) {
        let now = self.parts.clock.now().time;
        lock(&self.questions).closed(now);
    }

    fn is_broken(&self, broken: Option<ServiceError>) {
        let before = std::mem::replace(&mut lock(&self.shown).broken, broken);
        if let Some(error) = broken.filter(|_| before != broken) {
            log::error!("All-day listening is broken: {error:?}");
            lock(&self.news).push(News::Broken(error));
        }
    }

    // ---- Dictation ----

    /// A dictation, note or transform began. Background text stops first;
    /// then what was said until now is cut off and stored, and what follows
    /// is held until [`Self::dictation_saved`] or [`Self::dictation_gone`].
    ///
    /// `session` is the app's id of the recording. Another one may still be
    /// under way or being saved. It may also come late: `at` counts.
    pub fn dictation_started(&self, session: &str, at: Time) {
        self.stop.announced.fetch_add(1, Ordering::SeqCst);
        self.parts.speech.step_aside();
        let now = self.parts.clock.now();
        let at = at.min(now.time);
        {
            // The microphone follows with the next `work`: this can't wait.
            let mut questions = lock(&self.questions);
            questions.still_there.dictation_began(session, now);
            questions.prompt_ends(at);
        }
        self.cut();
        let begun = self.with_core(|core| core.begin_dictation(session, at));
        self.stop.announced.fetch_sub(1, Ordering::SeqCst);
        log_error("A dictation's phrases can't be held", begun);
        self.tell();
    }

    /// The recording is over; it is being transcribed and saved.
    pub fn dictation_stopped(&self, session: &str, at: Time) {
        self.dictation_is_over(session);
        self.cut();
        let ended = self.with_core(|core| core.end_dictation(session, at));
        log_error("The end of a dictation can't be stored", ended);
        self.tell();
    }

    /// It is in History, as text, a note or pasted audio. The Timeline shows
    /// it once, instead of the phrases said during it. Also when History gets
    /// other text for it, and for one that was never announced.
    pub fn dictation_saved(&self, session: &str, dictation: NewDictation) {
        self.settle(session, Dictated::Saved(dictation));
    }

    /// Cancelled, too short, nothing heard: what was said is ordinary talk.
    pub fn dictation_gone(&self, session: &str) {
        self.settle(session, Dictated::Gone);
    }

    fn dictation_is_over(&self, session: &str) {
        let mut questions = lock(&self.questions);
        questions.still_there.dictation_is_over(session);
    }

    fn settle(&self, session: &str, became: Dictated) {
        if !matches!(became, Dictated::Underway) {
            self.dictation_is_over(session);
        }
        if self.with_core(|core| core.is_recording(session)) {
            self.cut();
        }
        // If it can't be stored, the app is asked again in a minute.
        let settled = self.with_core(|core| core.settle(session, became));
        log_error("A dictation can't be settled yet", settled);
        self.tell();
    }

    fn ask_about_dictations(&self, all: bool) {
        for session in self.with_core(|core| core.due_to_ask(all)) {
            let became = self.parts.app.dictation(&session);
            // The app may have told it meanwhile.
            if self.with_core(|core| core.has_session(&session)) {
                self.settle(&session, became);
            }
        }
    }

    /// So that everything said until now is stored, and is not one phrase
    /// with what comes.
    pub(crate) fn cut(&self) {
        // One that does not answer would hold up the dictation, and while the
        // engine opens there is none yet: that is no failure.
        let works = lock(&self.shown).broken.is_none() && lock(&self.ears).is_some();
        if works {
            let _ = self.command(|ears| ears.cut());
        }
        self.cut_call();
    }

    // ---- All the time ----

    /// What is due: stores what was heard, looks after the listening thread,
    /// the calls and whether anybody is there, ends pauses, erases and tidies
    /// up. Call it a few times a second.
    pub fn work(&self) {
        let now = self.parts.clock.now();
        let mut call_over = lock(&self.questions).tick(now.steady);
        self.watch_call();
        let known = lock(&self.shown).call_is_stuck;
        match self.follow_call() {
            Ok(ended) => call_over |= ended,
            Err(_) if known => {}
            Err(error) => log::error!("A call can't be ended as it should: {error}"),
        }
        self.watch();
        if !self.stop.closing.load(Ordering::SeqCst) {
            log_error("Listening can't do what it should", self.follow());
        }
        {
            let mut switch = lock(&self.switch);
            if call_over {
                switch.check_due = now.steady;
            }
            if self.stop.closing.load(Ordering::SeqCst) {
                return;
            }
            if switch.unsaved {
                self.save_mode(&mut switch);
            }
            if now.steady >= switch.check_due {
                switch.check_due = now.steady + CHECK;
                self.look_after(&mut switch, now);
            }
        }
        self.with_core(|core| core.tick());
        self.ask_about_dictations(false);
        self.tell();
    }

    fn look_after(&self, switch: &mut Switch, now: audio::Now) {
        let health = lock(&self.ears)
            .as_deref()
            .map_or(Err(ServiceError::Gone), |ears| ears.check());
        self.is_broken(health.err());
        match health {
            Ok(()) => {}
            // It may still have the microphone: another one would not help.
            Err(ServiceError::Stuck) => switch.told = None,
            Err(ServiceError::Gone) => {
                switch.told = None;
                if now.steady < switch.hire_due {
                    return;
                }
                switch.hire_due = now.steady + HIRE;
                {
                    let mut ears = lock(&self.ears);
                    *ears = None;
                    self.closed();
                }
                let hired = self
                    .take_in(switch.mode)
                    .and_then(|until| self.listen(until));
                if let Err(error) = hired {
                    log::error!("{error}");
                    return;
                }
                self.is_broken(None);
            }
        }
        switch.may = self.parts.app.may_listen();
        let records = self.parts.app.records_calls();
        lock(&self.questions).set_records(records, now.time);
        if matches!(switch.mode, Mode::Paused { until: Some(until) } if now.time >= until) {
            switch.mode = Mode::On;
            self.save_mode(switch);
        }
        let away = self.away(switch);
        // A call ends that nobody answered for, and nobody is there either:
        // it rests as before, for another reason.
        let changed = switch.told != Some(switch.wants(away)) || lock(&self.shown).away != away;
        if health != Err(ServiceError::Stuck) && changed {
            log_error("Listening can't do what it should", self.apply(switch));
        }
    }

    /// Scribe closes. Dropping the engine does the same.
    pub(crate) fn close(&self) {
        self.stop.closing.store(true, Ordering::SeqCst);
        self.parts.speech.step_aside();
        self.close_call();
        self.last_look();
        // Nothing starts another listener from here on.
        let _switch = lock(&self.switch);
        if let Some(ears) = lock(&self.ears).take() {
            if lock(&self.shown).broken.is_none() {
                // So that the last sentence is stored now.
                let _ = ears.cut();
            }
            drop(ears);
            self.closed();
        }
        // Closing is no answer. What can't be erased or written now is done
        // first thing at the next start.
        {
            let now = self.parts.clock.now();
            let mut questions = lock(&self.questions);
            questions.give_up_held();
            questions.still_there.leave(now);
        }
        let settled = self.with_core(|core| core.settle_questions());
        log_error("A question can't be settled yet", settled);
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.close();
    }
}

/// With the thread gone the microphone is closed: it went with it.
pub(crate) fn still_open(done: Result<(), ServiceError>) -> Result<(), Error> {
    match done {
        Err(ServiceError::Stuck) => Err(Error::StillOpen),
        _ => Ok(()),
    }
}

pub(crate) fn log_error<T, E: fmt::Display>(what: &str, result: Result<T, E>) {
    if let Err(error) = result {
        log::error!("{what}: {error}");
    }
}

/// A thread that panicked leaves its data as it was; every write to the
/// database is a transaction.
pub(crate) fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
