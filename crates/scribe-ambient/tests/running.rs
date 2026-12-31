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
    audio::SystemClock,
    on_a_thread,
    store::{CallEnd, Side},
    Answer, Heard, MicrophoneUser, NoText, Phrase, Running, Said, Speech, Status, Stop, Turned,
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

/// Sound on both sides of a call, as fast as it is made.
fn play_a_call(world: &World, seconds: f64) {
    let sound = noise(&mut Dice(5), VOICE, seconds);
    for piece in sound.chunks(160) {
        for line in [&world.room, &world.them] {
            let sink = line.lock().unwrap().open.clone();
            if let Some(sink) = sink {
                sink.sound(piece.to_vec(), Duration::ZERO);
            }
        }
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_call_is_recorded_with_real_threads() {
    let mut world = World::new();
    world.close();
    let mut parts = world.parts();
    parts.clock = Arc::new(SystemClock::default());
    parts.speech = Arc::new(Slow::default());
    *world.app.records.lock().unwrap() = true;
    let engine = Running::start(parts.clone(), on_a_thread()).unwrap();
    assert_eq!(engine.toggle().unwrap(), Turned::On);
    let call = |name: &str| MicrophoneUser {
        app: name.into(),
        name: name.into(),
        since: parts.clock.now().time,
    };
    let both_closed = || world.room().open.is_none() && world.them().open.is_none();
    let yes = || {
        until("it is asked", || engine.question().is_some());
        assert!(both_closed());
        let question = engine.question().unwrap().id;
        assert!(engine.answer(question, Answer::RecordThisCall).unwrap());
        assert!(world.room().open.is_some() && world.them().open.is_some());
    };
    engine.microphone_users(&[call("Talk")]).unwrap();
    yes();
    play_a_call(&world, 1.0);
    let shown = engine.recording().unwrap();
    assert_eq!((shown.me, shown.them), (Heard::Yes, Heard::Yes));
    assert!(engine.stop_recording(shown.id).unwrap());
    assert!(both_closed());
    assert_eq!(engine.recording(), None);
    let sides = |call| {
        let whole = engine.whole_call(call).unwrap().unwrap();
        assert_eq!(whole.call.ended_by, Some(CallEnd::Stopped));
        let sides = whole.phrases.iter().map(|line| line.side);
        sides.collect::<Vec<_>>()
    };
    let mut heard = sides(shown.id);
    heard.sort();
    assert_eq!(heard, [Side::Me, Side::Them]);

    // The room is back once the app is gone, and the next call is closed
    // together with Scribe.
    engine.microphone_users(&[]).unwrap();
    until("the room is back", || world.room().open.is_some());
    play(&world, ROOM, 0.5);
    until("it listens", || engine.status() == Status::Listening);
    assert!(world.them().open.is_none());
    engine.microphone_users(&[call("Other")]).unwrap();
    yes();
    play_a_call(&world, 0.8);
    let second = engine.recording().unwrap().id;
    drop(engine);
    assert!(both_closed());
    let whole = world.other_store().whole_call(second).unwrap().unwrap();
    assert_eq!(whole.call.ended_by, Some(CallEnd::Quit));
    assert_eq!(whole.phrases.len(), 2);
}
