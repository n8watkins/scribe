//! On, off and paused; the dictations; and what has to be done all the time.
//!
//! **Locks**, always taken in this order: `switch` (what the user wants),
//! `ears` (only while the listener is given a command), `core` (the database).
//! The app is asked about dictations and told news with none of them held.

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
    core::Core,
    ears::{Ears, Hire, OnEvent},
    memory::{Memory, Mode},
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
    /// Nothing: bring the guest question back.
    GuestCheck,
}

/// Why listening rests though it is turned on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Away {
    Locked,
    NobodyAnswered,
    Call,
    /// Somebody is here who has not said yes. The engine finds this out from
    /// [`App::may_listen`].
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
    /// The last thing heard could not be written to the database.
    pub not_saved: bool,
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
    /// Why it rests though it is turned on.
    fn away(&self) -> Option<Away> {
        match self.may {
            MayListen::GuestCheck => Some(Away::Guest),
            _ => self.away,
        }
    }

    fn wants(&self) -> Told {
        match self.mode {
            Mode::Off => Told::Stop(audio::Reason::Off),
            Mode::Paused { .. } => Told::Stop(audio::Reason::Paused),
            Mode::On if self.may == MayListen::SetupFirst => Told::Stop(audio::Reason::Off),
            Mode::On if self.away().is_some() => Told::Stop(audio::Reason::Away),
            Mode::On => Told::Start,
        }
    }
}

/// All-day listening, without threads of its own: [`crate::Running`] adds
/// them.
///
/// **Every method may block**, some for seconds: never call one on the thread
/// that draws the window, except [`Engine::status`] and [`Engine::space`].
/// The dictation calls belong on one thread of their own, in the order things
/// happened.
pub struct Engine {
    pub(crate) parts: Parts,
    hire: Hire,
    pub(crate) stop: Arc<Stop>,
    shown: Arc<Mutex<Shown>>,
    news: Arc<Mutex<Vec<News>>>,
    events: Sender<Event>,
    switch: Mutex<Switch>,
    ears: Mutex<Option<Box<dyn Ears>>>,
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
    /// 3. The database finishes deletions and gives up what has no file.
    /// 4. The app says what became of the dictations.
    /// 5. Only then does a new listener write files.
    pub fn open(parts: Parts, hire: Hire) -> Result<Self, Error> {
        let now = parts.clock.now();
        let writer = AmbientStore::open(&parts.folder)?;
        let reader = AmbientStore::open(&parts.folder)?;
        let memory = Memory::load(&writer, now.steady)?;
        let mode = memory.mode;
        let stop = Arc::new(Stop::default());
        let news = Arc::new(Mutex::new(Vec::new()));
        let shown = Arc::new(Mutex::new(Shown {
            mode,
            away: None,
            hearing: Hearing::Starting,
            space: Space::Enough,
            broken: None,
            not_saved: false,
        }));
        let (events, inbox) = unbounded();
        let core = Core::new(
            writer,
            memory,
            &parts,
            Arc::clone(&stop),
            Arc::clone(&shown),
            Arc::clone(&news),
            inbox,
        );
        let scorer = Mutex::new(parts.app.voice_detector());
        let may = parts.app.may_listen();
        let away = parts.away;
        let engine = Self {
            parts,
            hire,
            stop,
            shown,
            news,
            events,
            switch: Mutex::new(Switch {
                mode,
                unsaved: false,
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
                Event::State(state) => lock(&shown).hearing = *state,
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

    fn tell(&self) {
        let news = std::mem::take(&mut *lock(&self.news));
        for one in news {
            self.parts.app.tell(one);
        }
    }

    // ---- On, off, away ----

    /// The key. It works during a dictation, which has a microphone of its
    /// own. Turned off, the microphone is closed when this returns, and it
    /// stays off over a restart.
    pub fn toggle(&self) -> Result<Turned, Error> {
        let mut switch = lock(&self.switch);
        switch.may = self.parts.app.may_listen();
        let (turned, mode) = match (switch.may, switch.mode) {
            (MayListen::SetupFirst, _) => (Turned::SetupFirst, switch.mode),
            (MayListen::GuestCheck, _) => (Turned::GuestCheck, switch.mode),
            (MayListen::Yes, Mode::On) => (Turned::Off, Mode::Paused { until: None }),
            (MayListen::Yes, _) => (Turned::On, Mode::On),
        };
        self.set_mode(&mut switch, mode)?;
        drop(switch);
        self.tell();
        Ok(turned)
    }

    /// For the settings switch and the end of setup. Does what the key does,
    /// and nothing when it is on already.
    pub fn turn_on(&self) -> Result<Turned, Error> {
        if lock(&self.switch).mode == Mode::On {
            return Ok(Turned::On);
        }
        self.toggle()
    }

    /// Not paused but not used any more: the settings switch. Whatever the
    /// guest check says.
    pub fn turn_off(&self) -> Result<(), Error> {
        self.set_mode(&mut lock(&self.switch), Mode::Off)
    }

    /// Off for a while: it comes back by itself, also after a restart. Does
    /// nothing when it is off.
    pub fn pause_for(&self, length: Duration) -> Result<(), Error> {
        let mut switch = lock(&self.switch);
        if switch.mode == Mode::Off {
            return Ok(());
        }
        let now = self.parts.clock.now().time;
        let until = Some(Time(now.0.saturating_add(length.as_micros() as i64)));
        self.set_mode(&mut switch, Mode::Paused { until })
    }

    /// The PC was locked, a call began, nobody answered; `None` when that is
    /// over.
    pub fn set_away(&self, away: Option<Away>) -> Result<(), Error> {
        let mut switch = lock(&self.switch);
        switch.away = away;
        self.apply(&mut switch)
    }

    /// Windows says the PC is about to sleep.
    pub fn sleep(&self) -> Result<(), Error> {
        let slept = self.command(|ears| ears.sleep());
        self.with_core(|_| ());
        still_open(slept)
    }

    /// The PC woke.
    pub fn wake(&self) -> Result<(), Error> {
        still_open(self.command(|ears| ears.wake()))
    }

    /// Another microphone was chosen, or Windows has a new default one: an
    /// open stream does not follow by itself.
    pub fn device_changed(&self) -> Result<(), Error> {
        let mut switch = lock(&self.switch);
        if switch.told == Some(Told::Start) {
            let closed = self.command(|ears| ears.stop(audio::Reason::NoMicrophone));
            switch.told = None;
            still_open(closed)?;
        }
        self.apply(&mut switch)
    }

    pub fn status(&self) -> Status {
        lock(&self.shown).status()
    }

    pub fn space(&self) -> Space {
        lock(&self.shown).space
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
        let wants = switch.wants();
        {
            let mut shown = lock(&self.shown);
            shown.mode = switch.mode;
            // Until the listener rests, what it tells belongs to before.
            if wants != Told::Start {
                shown.away = switch.away();
            }
        }
        let mut done = Ok(());
        if switch.told != Some(wants) {
            done = self.command(|ears| match wants {
                Told::Start => ears.start(),
                Told::Stop(reason) => ears.stop(reason),
            });
            switch.told = done.is_ok().then_some(wants);
        }
        let saved = self.with_core(|core| core.set_wanted(wants == Told::Start));
        if wants == Told::Start {
            lock(&self.shown).away = None;
        }
        still_open(done)?;
        Ok(saved?)
    }

    /// Without the listener's thread there is nothing to do it: the health
    /// check starts another one.
    fn command(
        &self,
        what: impl FnOnce(&dyn Ears) -> Result<(), ServiceError>,
    ) -> Result<(), ServiceError> {
        let done = match lock(&self.ears).as_deref() {
            Some(ears) => what(ears),
            None => Err(ServiceError::Gone),
        };
        if let Err(error) = done {
            self.is_broken(Some(error));
        }
        done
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
        self.cut();
        let at = at.min(self.parts.clock.now().time);
        let begun = self.with_core(|core| core.begin_dictation(session, at));
        self.stop.announced.fetch_sub(1, Ordering::SeqCst);
        log_error("A dictation's phrases can't be held", begun);
        self.tell();
    }

    /// The recording is over; it is being transcribed and saved.
    pub fn dictation_stopped(&self, session: &str, at: Time) {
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

    fn settle(&self, session: &str, became: Dictated) {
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
    }

    // ---- All the time ----

    /// What is due: stores what was heard, looks after the listening thread
    /// and the guest check, ends pauses, erases and tidies up. Call it a few
    /// times a second.
    pub fn work(&self) {
        let now = self.parts.clock.now();
        {
            let mut switch = lock(&self.switch);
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
                *lock(&self.ears) = None;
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
        if matches!(switch.mode, Mode::Paused { until: Some(until) } if now.time >= until) {
            switch.mode = Mode::On;
            self.save_mode(switch);
        }
        if health != Err(ServiceError::Stuck) && switch.told != Some(switch.wants()) {
            log_error("Listening can't do what it should", self.apply(switch));
        }
    }

    /// Scribe closes. Dropping the engine does the same.
    pub(crate) fn close(&self) {
        self.stop.closing.store(true, Ordering::SeqCst);
        self.parts.speech.step_aside();
        // Nothing starts another listener from here on.
        let _switch = lock(&self.switch);
        if let Some(ears) = lock(&self.ears).take() {
            if lock(&self.shown).broken.is_none() {
                // So that the last sentence is stored now.
                let _ = ears.cut();
            }
        }
        self.with_core(|_| ());
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.close();
    }
}

/// With the thread gone the microphone is closed: it went with it.
fn still_open(done: Result<(), ServiceError>) -> Result<(), Error> {
    match done {
        Err(ServiceError::Stuck) => Err(Error::StillOpen),
        _ => Ok(()),
    }
}

fn log_error<E: fmt::Display>(what: &str, result: Result<(), E>) {
    if let Err(error) = result {
        log::error!("{what}: {error}");
    }
}

/// A thread that panicked leaves its data as it was; every write to the
/// database is a transaction.
pub(crate) fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
