//! The room test's microphone: one sentence, in memory, and closed after it.

mod common;

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use common::{clip, detector, noise, ByLoudness, Dice, Room, TestClock, TestInput, ROOM, VOICE};
use scribe_ambient_audio::{InputError, OneSentence, Scorer, Sentence};

struct Test {
    clock: Arc<TestClock>,
    room: Arc<Mutex<Room>>,
    hears: OneSentence,
}

impl Test {
    fn new(rate: u32, scorer: Box<dyn Scorer>) -> Self {
        let clock = TestClock::new(0);
        let room = Arc::new(Mutex::new(Room {
            rate,
            ..Room::default()
        }));
        let input = TestInput(Arc::clone(&room), Arc::clone(&clock));
        let hears = OneSentence::open(Box::new(input), scorer, clock.clone()).unwrap();
        Self { clock, room, hears }
    }

    fn is_open(&self) -> bool {
        self.room.lock().unwrap().open.is_some()
    }

    /// Plays it a tenth of a second at a time, until there is a sentence.
    fn play(&mut self, sound: &[f32]) -> Option<Sentence> {
        let tenth = self.room.lock().unwrap().rate as usize / 10;
        for piece in sound.chunks(tenth) {
            self.clock.forward(Duration::from_millis(100));
            let sink = self.room.lock().unwrap().open.clone();
            sink?.sound(piece.to_vec(), Duration::ZERO);
            if let Some(sentence) = self.hears.step().unwrap() {
                return Some(sentence);
            }
        }
        None
    }
}

#[test]
fn a_sentence_ends_with_a_pause_and_closes_the_microphone() {
    let mut test = Test::new(16_000, Box::new(ByLoudness));
    let mut dice = Dice(1);
    assert!(test.is_open() && test.hears.is_dead());
    assert_eq!(test.play(&noise(&mut dice, ROOM, 3.0)), None);
    assert!(!test.hears.is_dead() && !test.hears.in_sentence());
    let quiet = test.hears.level();
    assert_eq!(test.play(&noise(&mut dice, VOICE, 2.0)), None);
    assert!(test.hears.in_sentence());
    assert!(test.hears.level() > 20.0 * quiet, "{quiet}");
    let sentence = test.play(&noise(&mut dice, ROOM, 5.0)).unwrap();
    // With a second before it and half a one after it.
    let seconds = sentence.samples.len() as f64 / 16_000.0;
    assert!((3.4..3.6).contains(&seconds), "{seconds}");
    assert!((1.9..2.1).contains(&sentence.voice.as_secs_f64()));
    assert!(!test.is_open(), "the microphone is still open");
    assert_eq!(test.hears.step().unwrap(), None);
}

#[test]
fn a_cough_is_no_sentence() {
    let mut test = Test::new(16_000, Box::new(ByLoudness));
    let mut dice = Dice(2);
    assert_eq!(test.play(&noise(&mut dice, VOICE, 0.2)), None);
    assert_eq!(test.play(&noise(&mut dice, ROOM, 5.0)), None);
    assert!(test.is_open());
    assert_eq!(test.play(&noise(&mut dice, VOICE, 1.0)), None);
    let sentence = test.play(&noise(&mut dice, ROOM, 5.0)).unwrap();
    assert!((0.9..1.1).contains(&sentence.voice.as_secs_f64()));
}

#[test]
fn somebody_who_does_not_stop_is_cut_off() {
    let mut test = Test::new(48_000, Box::new(ByLoudness));
    let sound = noise(&mut Dice(3), VOICE, 100.0);
    let sentence = test.play(&sound).unwrap();
    let seconds = sentence.samples.len() as f64 / 16_000.0;
    assert!((12.0..=25.0).contains(&seconds), "{seconds}");
    assert!(!test.is_open());
}

#[test]
fn it_hears_real_speech_at_the_rate_of_a_real_microphone() {
    let mut test = Test::new(48_000, Box::new(detector()));
    let mut sound = Vec::new();
    for sample in clip("jfk.wav") {
        sound.extend([sample; 3]);
    }
    sound.extend(noise(&mut Dice(4), 0.0005, 9.0));
    let sentence = test.play(&sound).unwrap();
    assert!(sentence.voice > Duration::from_millis(800), "{sentence:?}");
}

#[test]
fn a_dead_or_missing_microphone_is_told() {
    let mut test = Test::new(48_000, Box::new(ByLoudness));
    assert_eq!(test.play(&vec![0.0; 480_000]), None);
    assert!(test.hears.is_dead());
    assert_eq!(test.hears.muted(), None);
    test.room.lock().unwrap().muted = Some(true);
    assert_eq!(test.hears.muted(), Some(true));

    let gone = InputError("gone".into());
    let sink = test.room.lock().unwrap().open.clone().unwrap();
    sink.failed(gone.clone());
    assert_eq!(test.hears.step(), Err(gone));
    assert!(!test.is_open());

    let clock = TestClock::new(0);
    let room = Arc::new(Mutex::new(Room {
        unplugged: true,
        ..Room::default()
    }));
    let input = TestInput(Arc::clone(&room), Arc::clone(&clock));
    let opened = OneSentence::open(Box::new(input), Box::new(ByLoudness), clock);
    assert_eq!(opened.err(), Some(InputError("unplugged".into())));
}

#[test]
fn letting_go_of_it_closes_the_microphone() {
    let mut test = Test::new(16_000, Box::new(ByLoudness));
    test.play(&noise(&mut Dice(5), VOICE, 1.0));
    let room = Arc::clone(&test.room);
    drop(test);
    assert!(room.lock().unwrap().open.is_none());
}
