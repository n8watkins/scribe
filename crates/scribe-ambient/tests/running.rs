//! The engine with its own threads and the real listening thread, in real
//! time: only the microphone, the speech engine and Scribe are made up.

mod common;

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

use common::{moment, noise, Dice, World, ROOM, VOICE};
use scribe_ambient::{
    audio::SystemClock, on_a_thread, NoText, Phrase, Running, Said, Speech, Status, Stop, Turned,
};

/// Says how long the phrase is, and stops when it is told to.
#[derive(Default)]
struct Slow {
    /// Never finishes by itself.
    hangs: AtomicBool,
    working: AtomicBool,
}

impl Speech for Slow {
    fn transcribe(&self, _: &Phrase<'_>, stop: &Stop) -> Result<Said, NoText> {
        self.working.store(true, Ordering::SeqCst);
        while self.hangs.load(Ordering::SeqCst) && !stop.asked() {
            thread::sleep(Duration::from_millis(1));
        }
        self.working.store(false, Ordering::SeqCst);
        if stop.asked() {
            return Err(NoText::NotNow);
        }
        Ok(Said::Text("spoken".into()))
    }

    fn step_aside(&self) {}
}

fn until(what: &str, done: impl Fn() -> bool) {
    let patience = Instant::now() + Duration::from_secs(30);
    while !done() {
        assert!(Instant::now() < patience, "never: {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

/// Sound arrives as fast as it is made: 10 ms at a time.
fn play(world: &World, level: f32, seconds: f64) {
    let sound = noise(&mut Dice(3), level, seconds);
    for piece in sound.chunks(160) {
        if let Some(sink) = world.room().open.clone() {
            sink.sound(piece.to_vec(), Duration::ZERO);
        }
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn it_listens_writes_and_makes_way_with_real_threads() {
    let mut world = World::new();
    world.close();
    let speech = Arc::new(Slow::default());
    let mut parts = world.parts();
    parts.clock = Arc::new(SystemClock::default());
    parts.speech = Arc::clone(&speech) as _;
    let engine = Running::start(parts.clone(), on_a_thread()).unwrap();
    // The room's own clock stands still.
    let talk = || {
        let now = moment(parts.clock.now().time).to_utc();
        let day = world.other_store().read(Default::default(), now).unwrap();
        let texts = day.phrases.into_iter().filter_map(|phrase| phrase.text);
        texts.collect::<Vec<_>>()
    };
    assert_eq!(engine.toggle().unwrap(), Turned::On);
    play(&world, VOICE, 1.0);
    assert_eq!(engine.status(), Status::Listening);
    speech.hangs.store(true, Ordering::SeqCst);
    // The cut ends the phrase, and the text thread finds it.
    let now = parts.clock.now().time;
    engine.dictation_started("first", now);
    engine.dictation_gone("first");
    until("text is begun", || speech.working.load(Ordering::SeqCst));

    // A dictation: the text stops though it would never have finished.
    let now = parts.clock.now().time;
    engine.dictation_started("second", now);
    until("text stops", || !speech.working.load(Ordering::SeqCst));
    speech.hangs.store(false, Ordering::SeqCst);
    play(&world, ROOM, 1.5);
    assert!(talk().is_empty(), "text during a dictation");
    engine.dictation_gone("second");
    until("the text is there", || !talk().is_empty());
    assert_eq!(talk()[0], "spoken");

    // Off means off when it returns.
    assert_eq!(engine.toggle().unwrap(), Turned::Off);
    assert!(world.room().open.is_none());
    assert_eq!(engine.toggle().unwrap(), Turned::On);
    play(&world, VOICE, 0.6);

    // Closing stops a text that hangs, closes the microphone and keeps the
    // last sentence.
    speech.hangs.store(true, Ordering::SeqCst);
    let before = world.audio_files();
    let closing = Instant::now();
    drop(engine);
    assert!(closing.elapsed() < Duration::from_secs(8));
    assert!(world.room().open.is_none());
    assert!(world.audio_files() >= before);
    let store = world.other_store();
    assert!(store.next_pending().unwrap().is_some());
}
