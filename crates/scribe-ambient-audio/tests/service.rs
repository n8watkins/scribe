//! The listening thread with the real clock and a made-up microphone.

mod common;

use std::{
    sync::{Arc, Mutex},
    thread::sleep,
    time::{Duration, Instant},
};

use common::{noise, ByLoudness, Dice, Room, TestClock, TestInput, RATE, ROOM, VOICE};
use scribe_ambient_audio::{
    Clock, Disk, Event, Listener, Phrase, RealDisk, Reason, Rules, Service, State, SystemClock,
};

#[test]
fn it_listens_on_its_own_until_it_is_stopped_or_dropped() {
    let folder = tempfile::tempdir().unwrap();
    let room = Arc::new(Mutex::new(Room {
        rate: RATE as u32,
        ..Room::default()
    }));
    // The microphone's clock only notes when it was opened.
    let input = TestInput(Arc::clone(&room), TestClock::new(0));
    let listener = Listener::new(
        folder.path(),
        Rules::default(),
        Box::new(ByLoudness),
        Box::new(input),
        Arc::new(RealDisk::new(|| None)) as Arc<dyn Disk>,
        Arc::new(SystemClock::default()) as Arc<dyn Clock>,
        None,
    );
    let events = Arc::new(Mutex::new(Vec::new()));
    let told = Arc::clone(&events);
    let service = Service::spawn(listener, move |event| told.lock().unwrap().push(event)).unwrap();
    let phrases = || -> Vec<Phrase> {
        let events = events.lock().unwrap();
        let phrases = events.iter().filter_map(|event| match event {
            Event::Phrase(phrase) => Some(phrase.clone()),
            _ => None,
        });
        phrases.collect()
    };
    assert!(room.lock().unwrap().open.is_none(), "nobody asked yet");

    let mut dice = Dice(1);
    let mut speak = |level, seconds: f64| {
        let sink = room.lock().unwrap().open.clone().unwrap();
        for tenth in noise(&mut dice, level, seconds).chunks(RATE / 10) {
            sleep(Duration::from_millis(100));
            sink.sound(tenth.to_vec(), Duration::ZERO);
        }
    };
    service.start().unwrap();
    speak(ROOM, 0.5);
    speak(VOICE, 1.0);
    // Stopped when the call returns, with the phrase already told.
    service.stop(Reason::Paused).unwrap();
    assert!(room.lock().unwrap().open.is_none());
    assert_eq!(phrases().len(), 1);
    let paused = events.lock().unwrap().iter().any(|event| {
        let reason = Reason::Paused;
        matches!(event, Event::State(State::NotHearing { reason: own, .. }) if *own == reason)
    });
    assert!(paused);

    service.start().unwrap();
    speak(VOICE, 1.0);
    service.cut().unwrap();
    assert_eq!(phrases().len(), 2);
    speak(VOICE, 1.0);
    let dropped = Instant::now();
    drop(service);
    assert!(dropped.elapsed() < Duration::from_secs(5));
    assert!(room.lock().unwrap().open.is_none());
    let phrases = phrases();
    assert_eq!(phrases.len(), 3);
    for phrase in &phrases {
        assert!(folder.path().join(&phrase.path).exists());
        assert!(phrase.end > phrase.start);
    }
    assert!(phrases[2].start >= phrases[1].end);
}
