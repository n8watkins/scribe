//! What the tests share: Scribe, its speech engine and a room, all made up.
//! The clock, the microphone and the disk are the audio crate's fakes; the
//! listener, the files and the database are real.
#![allow(dead_code)]

use std::{
    collections::{HashMap, VecDeque},
    fs, mem,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use scribe_ambient::{
    audio::{
        call_sound::Captures, Clock, Disk, Input, InputError, Listener, OpenInput, Reason as Heard,
        Rules, Scorer, ServiceError, Sink, Time,
    },
    store::{
        AmbientStore, Item, Keep, KeepFor, Moment, NewDictation, Phrase as Stored, SavedAs, Side,
        StretchKind, Timeline,
    },
    About, App, Away, CallApp, Dictated, Ears, Engine, Hire, MayListen, MicrophoneUser, News,
    NoText, OnCaptures, OnEvent, Parts, Phrase, Said, Speech, Stop,
};

#[path = "../../../scribe-ambient-audio/tests/common/mod.rs"]
mod fakes;
pub use fakes::{noise, ByLoudness, Dice, Room, SmallDisk, TestClock, TestInput, ROOM, VOICE};

const RATE: usize = 16_000;
/// The fakes' offset from UTC.
pub const OFFSET: i32 = -6 * 3600;

pub const FOREVER: Keep = Keep {
    text: KeepFor::Forever,
    audio: KeepFor::Forever,
};

/// Something said in the room: a word of its own, and when.
#[derive(Debug, Clone)]
pub struct Word {
    pub word: String,
    pub from: Time,
    pub to: Time,
}

impl Word {
    /// A cut goes through a word at most once, so its middle is on one side.
    pub fn middle(&self) -> Time {
        Time((self.from.0 + self.to.0) / 2)
    }
}

/// Scribe.
pub struct TestApp {
    pub may: Mutex<MayListen>,
    pub keep: Mutex<Keep>,
    /// What it would answer about its dictations.
    pub dictations: Mutex<HashMap<String, Dictated>>,
    pub news: Mutex<Vec<News>>,
    /// How often it was told that the microphone is open again.
    pub opened: Mutex<usize>,
    /// When the PC was last used, by the steady clock. `None`: all the time.
    pub used: Mutex<Option<Duration>>,
    /// How often that was asked.
    pub looks: Mutex<usize>,
    /// Whether it can record calls, as no Scribe does yet.
    pub records: Mutex<bool>,
    /// Whether the app of a call runs.
    pub call_app: Mutex<CallApp>,
    /// What Windows gives as the sound of a call.
    pub captures: Mutex<Captures>,
    /// Copies listening's folder there when a call was written down and
    /// nothing of it is open yet.
    pub copy_at_the_yes: Mutex<Option<(PathBuf, PathBuf)>>,
    /// The next listeners are Me and Them of a call.
    sides_to_come: Mutex<usize>,
    room: Arc<Mutex<Room>>,
    them: Arc<Mutex<Room>>,
    clock: Arc<TestClock>,
}

/// What the call app plays.
struct CallInput {
    line: TestInput,
    captures: Captures,
    told: OnCaptures,
}

impl Input for CallInput {
    fn open(&mut self, sink: Sink) -> Result<OpenInput, InputError> {
        let open = self.line.open(sink)?;
        (self.told)(self.captures);
        Ok(open)
    }

    fn silence_is_real(&self) -> bool {
        true
    }
}

impl App for TestApp {
    fn may_listen(&self) -> MayListen {
        *self.may.lock().unwrap()
    }

    fn microphone(&self) -> Box<dyn Input> {
        Box::new(TestInput(Arc::clone(&self.room), Arc::clone(&self.clock)))
    }

    fn voice_detector(&self) -> Box<dyn Scorer> {
        Box::new(ByLoudness)
    }

    fn keep(&self) -> Keep {
        *self.keep.lock().unwrap()
    }

    fn dictation(&self, session: &str) -> Dictated {
        let dictations = self.dictations.lock().unwrap();
        dictations.get(session).cloned().unwrap_or(Dictated::Gone)
    }

    fn last_input(&self) -> Option<Duration> {
        *self.looks.lock().unwrap() += 1;
        let now = self.clock.now().steady;
        let used = self.used.lock().unwrap().unwrap_or(now);
        Some(now.saturating_sub(used))
    }

    fn tell(&self, news: News) {
        self.news.lock().unwrap().push(news);
    }

    fn microphone_opened(&self) {
        *self.opened.lock().unwrap() += 1;
    }

    fn records_calls(&self) -> bool {
        *self.records.lock().unwrap()
    }

    fn call_app(&self, _: &str) -> CallApp {
        *self.call_app.lock().unwrap()
    }

    fn call_sound(&self, _: &str, told: OnCaptures) -> Option<Box<dyn Input>> {
        *self.sides_to_come.lock().unwrap() = 2;
        if let Some((from, to)) = &*self.copy_at_the_yes.lock().unwrap() {
            copy_folder(from, to);
        }
        Some(Box::new(CallInput {
            line: TestInput(Arc::clone(&self.them), Arc::clone(&self.clock)),
            captures: *self.captures.lock().unwrap(),
            told,
        }))
    }
}

/// A speech engine that knows what was said when. The test tells it which
/// phrase comes next, since a phrase brings only its sound.
#[derive(Default)]
pub struct TestSpeech {
    pub said: Mutex<Vec<Word>>,
    /// What the others on a call said.
    pub them_said: Mutex<Vec<Word>>,
    pub next: Mutex<Option<(Time, Time)>>,
    /// The next one is a phrase of theirs.
    pub next_is_them: Mutex<bool>,
    /// Answers to give instead, first one first.
    pub instead: Mutex<VecDeque<Result<Said, NoText>>>,
    /// Works on a phrase until it is told to stop.
    pub slow: Mutex<bool>,
    pub busy: Mutex<bool>,
    pub asked: Mutex<usize>,
    pub stepped_aside: Mutex<usize>,
}

impl Speech for TestSpeech {
    fn transcribe(&self, phrase: &Phrase<'_>, stop: &Stop) -> Result<Said, NoText> {
        assert!(!stop.asked(), "text was started during a dictation");
        *self.asked.lock().unwrap() += 1;
        if *self.slow.lock().unwrap() {
            *self.busy.lock().unwrap() = true;
            while !stop.asked() {
                std::thread::yield_now();
            }
            *self.busy.lock().unwrap() = false;
            // Its process was killed.
            return Err(NoText::Failed("killed".into()));
        }
        if let Some(answer) = self.instead.lock().unwrap().pop_front() {
            return answer;
        }
        let (from, to) = self.next.lock().unwrap().expect("which phrase?");
        let seconds = phrase.samples.len() as f64 / RATE as f64;
        assert!((seconds - (to.0 - from.0) as f64 / 1e6).abs() < 0.01);
        let said = match *self.next_is_them.lock().unwrap() {
            true => &self.them_said,
            false => &self.said,
        };
        Ok(match words_in(&said.lock().unwrap(), from, to) {
            words if words.is_empty() => Said::Nothing,
            words => Said::Text(words),
        })
    }

    fn step_aside(&self) {
        *self.stepped_aside.lock().unwrap() += 1;
    }
}

pub fn words_in(said: &[Word], from: Time, to: Time) -> String {
    let inside = |word: &&Word| (from..to).contains(&word.middle());
    let words: Vec<_> = said.iter().filter(inside).map(|w| w.word.clone()).collect();
    words.join(" ")
}

/// The listener, on the test's own thread.
pub struct Bench {
    pub listener: Option<Listener>,
    on_event: OnEvent,
    /// It died or hangs.
    pub broken: Option<ServiceError>,
}

impl Bench {
    fn with(&mut self, what: impl FnOnce(&mut Listener)) -> Result<(), ServiceError> {
        if let Some(error) = self.broken {
            return Err(error);
        }
        let listener = self.listener.as_mut().ok_or(ServiceError::Gone)?;
        what(listener);
        for event in listener.events() {
            (self.on_event)(event);
        }
        Ok(())
    }
}

struct TestEars(Arc<Mutex<Bench>>);

impl TestEars {
    fn with(&self, what: impl FnOnce(&mut Listener)) -> Result<(), ServiceError> {
        self.0.lock().unwrap().with(what)
    }
}

impl Ears for TestEars {
    fn start(&self) -> Result<(), ServiceError> {
        self.with(Listener::start)
    }

    fn stop(&self, reason: Heard) -> Result<(), ServiceError> {
        self.with(|listener| listener.stop(reason))
    }

    fn cut(&self) -> Result<(), ServiceError> {
        self.with(Listener::cut)
    }

    fn sleep(&self) -> Result<(), ServiceError> {
        self.with(Listener::sleep)
    }

    fn wake(&self) -> Result<(), ServiceError> {
        self.with(Listener::wake)
    }

    fn check(&self) -> Result<(), ServiceError> {
        self.with(|_| ())
    }
}

impl Drop for TestEars {
    fn drop(&mut self) {
        self.0.lock().unwrap().listener = None;
    }
}

/// A room with a PC in it, over as many starts of Scribe as it takes.
pub struct World {
    pub folder: tempfile::TempDir,
    pub clock: Arc<TestClock>,
    pub room: Arc<Mutex<Room>>,
    pub disk: Arc<SmallDisk>,
    pub app: Arc<TestApp>,
    pub speech: Arc<TestSpeech>,
    pub bench: Arc<Mutex<Option<Arc<Mutex<Bench>>>>>,
    /// What the app of a call plays goes here.
    pub them: Arc<Mutex<Room>>,
    /// Me and Them of the last call that was recorded.
    pub sides: Arc<Mutex<Vec<Arc<Mutex<Bench>>>>>,
    /// No listener can be made for a call.
    pub no_sides: Arc<Mutex<bool>>,
    engine: Option<Engine>,
    pub dice: Dice,
    /// Every tenth of a second that no microphone heard.
    pub deaf: Vec<Time>,
    /// Do the background work as time goes by.
    pub busy: bool,
    /// Why the next start of Scribe must not listen.
    pub away: Option<Away>,
    /// The other apps that have the microphone.
    pub users: Vec<MicrophoneUser>,
    /// The setting of the away rule.
    pub asks: bool,
    /// The setting "Start listening when Scribe starts".
    pub resumes: bool,
    tenths: u64,
    count: usize,
}

impl World {
    /// Scribe is open and listening was never used.
    pub fn new() -> Self {
        let mut world = Self::closed();
        world.open();
        world
    }

    /// Scribe starts from this folder, as a crash at this moment leaves it.
    pub fn after_a_crash(&self, folder: &Path) -> Self {
        let mut world = Self::closed();
        copy_folder(folder, world.folder.path());
        let ago = Duration::from_micros((self.now().0 - world.now().0) as u64);
        world.clock.forward(ago + Duration::from_secs(1));
        *world.app.records.lock().unwrap() = true;
        *world.app.may.lock().unwrap() = *self.app.may.lock().unwrap();
        world.users.clone_from(&self.users);
        world.open();
        world
    }

    fn closed() -> Self {
        let clock = TestClock::new(OFFSET);
        let room = || {
            Arc::new(Mutex::new(Room {
                rate: RATE as u32,
                ..Room::default()
            }))
        };
        let (room, them) = (room(), room());
        let app = Arc::new(TestApp {
            may: Mutex::new(MayListen::Yes),
            keep: Mutex::new(FOREVER),
            dictations: Mutex::default(),
            news: Mutex::default(),
            opened: Mutex::default(),
            used: Mutex::default(),
            looks: Mutex::default(),
            records: Mutex::default(),
            call_app: Mutex::new(CallApp::Running(7)),
            captures: Mutex::new(Captures::App),
            copy_at_the_yes: Mutex::default(),
            sides_to_come: Mutex::default(),
            room: Arc::clone(&room),
            them: Arc::clone(&them),
            clock: Arc::clone(&clock),
        });
        Self {
            folder: tempfile::tempdir().unwrap(),
            clock,
            room,
            disk: SmallDisk::new(),
            app,
            speech: Arc::default(),
            bench: Arc::default(),
            them,
            sides: Arc::default(),
            no_sides: Arc::default(),
            engine: None,
            dice: Dice(7),
            deaf: Vec::new(),
            busy: true,
            away: None,
            users: Vec::new(),
            asks: true,
            resumes: true,
            tenths: 0,
            count: 0,
        }
    }

    /// Listening was turned on.
    pub fn listening() -> Self {
        let world = Self::new();
        world.engine().toggle().unwrap();
        world
    }

    /// Listening was never set up, and Scribe asks to record calls.
    pub fn only_calls() -> Self {
        let mut world = Self::closed();
        *world.app.may.lock().unwrap() = MayListen::SetupFirst;
        *world.app.records.lock().unwrap() = true;
        world.open();
        world
    }

    pub fn parts(&self) -> Parts {
        Parts {
            folder: self.folder.path().to_path_buf(),
            app: Arc::clone(&self.app) as _,
            speech: Arc::clone(&self.speech) as _,
            disk: Arc::clone(&self.disk) as Arc<dyn Disk>,
            clock: Arc::clone(&self.clock) as _,
            rules: Rules::default(),
            away: self.away,
            microphone_users: self.users.clone(),
            asks_when_away: self.asks,
            resumes: self.resumes,
        }
    }

    fn hire(&self) -> Hire {
        let place = Arc::clone(&self.bench);
        let (app, sides) = (Arc::clone(&self.app), Arc::clone(&self.sides));
        let no_sides = Arc::clone(&self.no_sides);
        Box::new(move |listener, on_event| {
            let bench = Arc::new(Mutex::new(Bench {
                listener: Some(listener),
                on_event,
                broken: None,
            }));
            let to_come = std::mem::take(&mut *app.sides_to_come.lock().unwrap());
            if to_come > 0 {
                if *no_sides.lock().unwrap() {
                    return Err(std::io::Error::other("no thread"));
                }
                let mut sides = sides.lock().unwrap();
                if to_come == 2 {
                    sides.clear();
                }
                sides.push(Arc::clone(&bench));
                *app.sides_to_come.lock().unwrap() = to_come - 1;
            } else {
                *place.lock().unwrap() = Some(Arc::clone(&bench));
            }
            Ok(Box::new(TestEars(bench)) as Box<dyn Ears>)
        })
    }

    pub fn open(&mut self) {
        assert!(self.engine.is_none());
        self.engine = Some(Engine::open(self.parts(), self.hire()).unwrap());
    }

    pub fn engine(&self) -> &Engine {
        self.engine.as_ref().unwrap()
    }

    pub fn is_open(&self) -> bool {
        self.engine.is_some()
    }

    /// Scribe is closed the ordinary way.
    pub fn close(&mut self) {
        self.engine = None;
        assert!(self.room().open.is_none(), "the microphone is still open");
        assert!(self.them().open.is_none(), "the call is still captured");
    }

    /// Scribe is gone from one moment to the next: nothing is closed,
    /// finished or written any more. A recording it was in the middle of is
    /// lost.
    pub fn crash(&mut self) {
        mem::forget(self.engine.take());
        if let Some(bench) = self.bench.lock().unwrap().take() {
            mem::forget(bench.lock().unwrap().listener.take());
        }
        for side in self.sides.lock().unwrap().drain(..) {
            mem::forget(side.lock().unwrap().listener.take());
        }
        self.room().open = None;
        self.them().open = None;
        for dictation in self.app.dictations.lock().unwrap().values_mut() {
            if matches!(dictation, Dictated::Underway) {
                *dictation = Dictated::Gone;
            }
        }
    }

    pub fn break_ears(&self, how: Option<ServiceError>) {
        let bench = self.bench.lock().unwrap().clone().unwrap();
        let mut bench = bench.lock().unwrap();
        bench.broken = how;
        if how == Some(ServiceError::Gone) {
            // A panic unwinds: the file is ended and the microphone closed.
            bench.listener = None;
        }
    }

    pub fn room(&self) -> MutexGuard<'_, Room> {
        self.room.lock().unwrap()
    }

    /// What the app of a call plays, and whether it is captured.
    pub fn them(&self) -> MutexGuard<'_, Room> {
        self.them.lock().unwrap()
    }

    /// One side of a call dies or hangs.
    pub fn break_side(&self, side: Side, how: Option<ServiceError>) {
        let bench = Arc::clone(&self.sides.lock().unwrap()[side as usize]);
        let mut bench = bench.lock().unwrap();
        bench.broken = how;
        if how == Some(ServiceError::Gone) {
            bench.listener = None;
        }
    }

    pub fn now(&self) -> Time {
        self.clock.now().time
    }

    // ---- Time goes by ----

    /// Sound in the room, while the app of a call plays nothing.
    pub fn play(&mut self, sound: &[f32]) {
        self.play_both(sound, &[]);
    }

    /// `them` is what the app of a call plays meanwhile. Where it ends comes
    /// the silence that `CallSound` puts in when Windows hands out nothing.
    pub fn play_both(&mut self, sound: &[f32], them: &[f32]) {
        let mut them = them.chunks(RATE / 100);
        for tenth in sound.chunks(RATE / 10) {
            let sink = self.room().open.clone();
            let line = self.them().open.clone();
            if sink.is_none() {
                self.deaf.push(self.now());
            }
            for piece in tenth.chunks(RATE / 100) {
                self.clock
                    .forward(Duration::from_secs_f64(piece.len() as f64 / RATE as f64));
                if let Some(sink) = &sink {
                    sink.sound(piece.to_vec(), Duration::ZERO);
                }
                let played = them.next().map(<[f32]>::to_vec);
                if let Some(line) = &line {
                    let played = played.unwrap_or_else(|| vec![0.0; piece.len()]);
                    line.sound(played, Duration::ZERO);
                }
            }
            self.step();
        }
    }

    fn step(&mut self) {
        if let Some(bench) = &*self.bench.lock().unwrap() {
            let _ = bench.lock().unwrap().with(Listener::step);
        }
        for side in &*self.sides.lock().unwrap() {
            let _ = side.lock().unwrap().with(Listener::step);
        }
        self.tenths += 1;
        if self.engine.is_some() && self.tenths.is_multiple_of(3) {
            self.engine().work();
            if self.busy {
                self.make_text();
            }
        }
    }

    /// Nobody speaks.
    pub fn quiet(&mut self, seconds: f64) {
        let sound = noise(&mut self.dice, ROOM, seconds);
        self.play(&sound);
    }

    /// Someone says a word that nobody said before, for so long.
    pub fn say(&mut self, seconds: f64) -> String {
        self.count += 1;
        let word = format!("word{}", self.count);
        self.speak(&word, seconds);
        word
    }

    /// These words are said, or played by the speakers.
    pub fn speak(&mut self, words: &str, seconds: f64) {
        let from = self.now();
        let to = Time(from.0 + (seconds * 1e6) as i64);
        self.speech.said.lock().unwrap().push(Word {
            word: words.into(),
            from,
            to,
        });
        let sound = noise(&mut self.dice, VOICE, seconds);
        self.play(&sound);
    }

    /// Someone else on the call says a word, and nobody at the PC does.
    pub fn they_say(&mut self, seconds: f64) -> String {
        self.count += 1;
        let word = format!("word{}", self.count);
        let from = self.now();
        let to = Time(from.0 + (seconds * 1e6) as i64);
        self.speech.them_said.lock().unwrap().push(Word {
            word: word.clone(),
            from,
            to,
        });
        let room = noise(&mut self.dice, ROOM, seconds);
        let them = noise(&mut self.dice, VOICE, seconds);
        self.play_both(&room, &them);
        word
    }

    /// Nobody speaks, and the call app plays the others' quiet rooms.
    pub fn quiet_call(&mut self, seconds: f64) {
        let room = noise(&mut self.dice, ROOM, seconds);
        let them = noise(&mut self.dice, ROOM, seconds);
        self.play_both(&room, &them);
    }

    /// A key or the mouse. From the first one on, the PC is not in use all
    /// the time any more.
    pub fn touch(&self) {
        *self.app.used.lock().unwrap() = Some(self.clock.now().steady);
    }

    /// Hours without a sound worth simulating: the PC sleeps.
    pub fn sleep(&mut self, length: Duration) {
        self.engine().sleep().unwrap();
        self.clock.forward(length);
        self.engine().wake().unwrap();
    }

    pub fn unplug(&self) {
        let mut room = self.room();
        room.unplugged = true;
        let open = room.open.clone();
        drop(room);
        if let Some(sink) = open {
            sink.failed(InputError("the device is gone".into()));
        }
    }

    // ---- Other apps ----

    /// An app has opened the microphone; the engine does not know yet.
    pub fn app_opens(&mut self, app: &str) {
        self.users.push(MicrophoneUser {
            app: app.into(),
            name: app.into(),
            since: self.now(),
        });
    }

    pub fn app_closes(&mut self, app: &str) {
        self.users.retain(|user| user.app != app);
    }

    pub fn tell_users(&self) {
        self.engine().microphone_users(&self.users).unwrap();
    }

    // ---- Text ----

    /// The text thread's turn. Returns whether it did a phrase.
    pub fn make_text(&self) -> bool {
        let store = self.other_store();
        // As the engine does: first what may be an answer.
        let asked = self.engine().question().and_then(|question| {
            let by_voice = About::StillThere { by_voice: true };
            (question.about == by_voice).then_some(question.since)
        });
        let answer = asked.and_then(|since| {
            let since = moment(since).to_utc();
            store.next_pending_since(since).unwrap()
        });
        let next = answer.or_else(|| store.next_pending().unwrap());
        let side = |phrase: &Stored| store.side_of(phrase.id).unwrap();
        let is_them = next.as_ref().and_then(side).map(|(_, side)| side) == Some(Side::Them);
        *self.speech.next_is_them.lock().unwrap() = is_them;
        *self.speech.next.lock().unwrap() = next.map(|phrase| span(&phrase));
        self.engine().make_text()
    }

    /// All the text there can be.
    pub fn catch_up(&self) {
        while self.make_text() {}
    }

    /// A look into the database past the engine.
    pub fn other_store(&self) -> AmbientStore {
        AmbientStore::open(self.folder.path()).unwrap()
    }

    // ---- Dictation, the way Scribe reports it ----

    pub fn start_dictation(&self, session: &str) -> Time {
        let at = self.now();
        let mut dictations = self.app.dictations.lock().unwrap();
        dictations.insert(session.into(), Dictated::Underway);
        drop(dictations);
        self.engine().dictation_started(session, at);
        at
    }

    /// What History gets: what was said in the time.
    pub fn dictated(&self, session: &str, from: Time, to: Time) -> NewDictation {
        NewDictation {
            history_id: format!("history-{session}"),
            saved_as: SavedAs::Text,
            started_at: moment(from),
            ended_at: moment(to).to_utc(),
            text: words_in(&self.speech.said.lock().unwrap(), from, to),
        }
    }

    /// History has it; the engine does not know yet.
    pub fn save_in_history(&self, session: &str, from: Time, to: Time) -> NewDictation {
        let saved = self.dictated(session, from, to);
        let mut dictations = self.app.dictations.lock().unwrap();
        dictations.insert(session.into(), Dictated::Saved(saved.clone()));
        saved
    }

    pub fn save_dictation(&self, session: &str, from: Time, to: Time) {
        let saved = self.save_in_history(session, from, to);
        self.engine().dictation_saved(session, saved);
    }

    pub fn cancel_dictation(&self, session: &str) {
        let mut dictations = self.app.dictations.lock().unwrap();
        dictations.insert(session.into(), Dictated::Gone);
        drop(dictations);
        self.engine().dictation_gone(session);
    }

    // ---- What the page shows ----

    pub fn timeline(&self) -> Timeline {
        let store = self.other_store();
        let all = store.read(Default::default(), moment(self.now()).to_utc());
        all.unwrap()
    }

    /// The text of the talk and of the dictations, in order.
    pub fn talk(&self) -> Vec<String> {
        let phrases = self.timeline().phrases;
        phrases.into_iter().filter_map(|p| p.text).collect()
    }

    pub fn dictations(&self) -> Vec<String> {
        let dictations = self.timeline().dictations;
        dictations.into_iter().map(|d| d.text).collect()
    }

    /// The stretches without talk: why, and how many seconds, rounded.
    pub fn stretches(&self) -> Vec<(String, i64)> {
        let stretches = self.timeline().stretches.into_iter();
        let stretches = stretches.filter_map(|stretch| {
            let length = stretch.ended_at.unwrap() - stretch.started_at;
            let seconds = (length.num_milliseconds() as f64 / 1e3).round() as i64;
            Some((stretch.reason?.as_str().to_string(), seconds))
        });
        stretches.collect()
    }

    /// The stretches of this kind, which lie over what was heard.
    pub fn over_talk(&self, kind: StretchKind) -> Vec<(Time, Time)> {
        let stretches = self.timeline().stretches.into_iter();
        let stretches = stretches.filter(|one| one.kind == kind).map(|one| {
            let end = one.ended_at.unwrap().timestamp_micros();
            (Time(one.started_at.timestamp_micros()), Time(end))
        });
        stretches.collect()
    }

    /// The talk that has this word.
    pub fn phrase_with(&self, word: &str) -> Item {
        let phrases = self.timeline().phrases;
        let has = |phrase: &&Stored| phrase.text.as_ref().is_some_and(|text| text.contains(word));
        Item::Phrase(phrases.iter().find(has).unwrap().id)
    }

    /// The files of all recorded calls.
    pub fn call_files(&self) -> usize {
        self.files_in("calls")
    }

    pub fn audio_files(&self) -> usize {
        self.files_in("audio")
    }

    fn files_in(&self, folder: &str) -> usize {
        fn count(folder: &std::path::Path) -> usize {
            let Ok(entries) = std::fs::read_dir(folder) else {
                return 0;
            };
            entries
                .map(|entry| entry.unwrap().path())
                .map(|path| if path.is_dir() { count(&path) } else { 1 })
                .sum()
        }
        count(&self.folder.path().join(folder))
    }
}

/// All but what every start of the database makes new.
pub fn copy_folder(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let to = to.join(path.file_name().unwrap());
        if path.is_dir() {
            copy_folder(&path, &to);
        } else if path.extension().is_none_or(|end| end != "sqlite3-shm") {
            fs::copy(&path, &to).unwrap();
        }
    }
}

pub fn span(phrase: &Stored) -> (Time, Time) {
    (
        Time(phrase.started_at.timestamp_micros()),
        Time(phrase.ended_at.timestamp_micros()),
    )
}

pub fn moment(time: Time) -> Moment {
    let utc = chrono::DateTime::from_timestamp_micros(time.0).unwrap();
    utc.with_timezone(&chrono::FixedOffset::east_opt(OFFSET).unwrap())
}

impl World {
    pub fn is_listening(&self) -> bool {
        !matches!(
            self.engine().status(),
            scribe_ambient::Status::Paused { .. } | scribe_ambient::Status::Off
        )
    }
}
