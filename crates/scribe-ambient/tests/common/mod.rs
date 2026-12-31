//! What the tests share: Scribe, its speech engine and a room, all made up.
//! The clock, the microphone and the disk are the audio crate's fakes; the
//! listener, the files and the database are real.
#![allow(dead_code)]

use std::{
    collections::{HashMap, VecDeque},
    mem,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use scribe_ambient::{
    audio::{
        Clock, Disk, Input, InputError, Listener, Reason as Heard, Rules, Scorer, ServiceError,
        Time,
    },
    store::{
        AmbientStore, Item, Keep, KeepFor, Moment, NewDictation, Phrase as Stored, SavedAs,
        StretchKind, Timeline,
    },
    About, App, Away, Dictated, Ears, Engine, Hire, MayListen, MicrophoneUser, News, NoText,
    OnEvent, Parts, Phrase, Said, Speech, Stop,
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
    room: Arc<Mutex<Room>>,
    clock: Arc<TestClock>,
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
}

/// A speech engine that knows what was said when. The test tells it which
/// phrase comes next, since a phrase brings only its sound.
#[derive(Default)]
pub struct TestSpeech {
    pub said: Mutex<Vec<Word>>,
    pub next: Mutex<Option<(Time, Time)>>,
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
        Ok(match words_in(&self.said.lock().unwrap(), from, to) {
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
        let clock = TestClock::new(OFFSET);
        let room = Arc::new(Mutex::new(Room {
            rate: RATE as u32,
            ..Room::default()
        }));
        let app = Arc::new(TestApp {
            may: Mutex::new(MayListen::Yes),
            keep: Mutex::new(FOREVER),
            dictations: Mutex::default(),
            news: Mutex::default(),
            opened: Mutex::default(),
            used: Mutex::default(),
            looks: Mutex::default(),
            room: Arc::clone(&room),
            clock: Arc::clone(&clock),
        });
        let mut world = Self {
            folder: tempfile::tempdir().unwrap(),
            clock,
            room,
            disk: SmallDisk::new(),
            app,
            speech: Arc::default(),
            bench: Arc::default(),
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
        };
        world.open();
        world
    }

    /// Listening was turned on.
    pub fn listening() -> Self {
        let world = Self::new();
        world.engine().toggle().unwrap();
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
        Box::new(move |listener, on_event| {
            let bench = Arc::new(Mutex::new(Bench {
                listener: Some(listener),
                on_event,
                broken: None,
            }));
            *place.lock().unwrap() = Some(Arc::clone(&bench));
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
    }

    /// Scribe is gone from one moment to the next: nothing is closed,
    /// finished or written any more. A recording it was in the middle of is
    /// lost.
    pub fn crash(&mut self) {
        mem::forget(self.engine.take());
        if let Some(bench) = self.bench.lock().unwrap().take() {
            mem::forget(bench.lock().unwrap().listener.take());
        }
        self.room().open = None;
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

    pub fn now(&self) -> Time {
        self.clock.now().time
    }

    // ---- Time goes by ----

    pub fn play(&mut self, sound: &[f32]) {
        for tenth in sound.chunks(RATE / 10) {
            let sink = self.room().open.clone();
            if sink.is_none() {
                self.deaf.push(self.now());
            }
            for piece in tenth.chunks(RATE / 100) {
                self.clock
                    .forward(Duration::from_secs_f64(piece.len() as f64 / RATE as f64));
                if let Some(sink) = &sink {
                    sink.sound(piece.to_vec(), Duration::ZERO);
                }
            }
            self.step();
        }
    }

    fn step(&mut self) {
        if let Some(bench) = &*self.bench.lock().unwrap() {
            let _ = bench.lock().unwrap().with(Listener::step);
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

    pub fn audio_files(&self) -> usize {
        fn count(folder: &std::path::Path) -> usize {
            let Ok(entries) = std::fs::read_dir(folder) else {
                return 0;
            };
            entries
                .map(|entry| entry.unwrap().path())
                .map(|path| if path.is_dir() { count(&path) } else { 1 })
                .sum()
        }
        count(&self.folder.path().join("audio"))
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
