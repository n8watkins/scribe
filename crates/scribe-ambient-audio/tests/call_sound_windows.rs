//! The call app's sound for real: a second program plays a tone, and it is
//! captured from Windows.
//!
//! **Only on GitHub's machines.** It plays sound and captures what a program
//! plays, and nobody wants that from a test on a PC they are using. Where it
//! doesn't run it says so, past the test harness, which hides what a passing
//! test prints.
#![cfg(windows)]

use std::{
    env,
    f32::consts::TAU,
    io::Write,
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread::sleep,
    time::{Duration, Instant},
};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use scribe_ambient_audio::{
    call_sound::{CallSound, Captures},
    read_phrase, Clock, Disk, Event, For, Gap, Listener, Phrase, RealDisk, Reason, Rules, Scorer,
    State, SystemClock, WINDOW,
};

/// Set for the program that plays.
const PLAYS: &str = "SCRIBE_CALL_SOUND_TEST_PLAYS";
const TONE: f32 = 440.0;
const RATE: usize = 16_000;

/// One test at a time: they share the machine's sound.
fn alone() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn say(what: &str) {
    let _ = writeln!(std::io::stderr(), "\ncall sound: {what}");
}

/// Whether this is a machine of GitHub's, where it may make sound.
fn may_run() -> bool {
    let may = env::var("GITHUB_ACTIONS").is_ok_and(|on| on == "true");
    if !may {
        say("SKIPPED, it plays and captures sound, so it runs only on GitHub's machines");
    }
    may
}

/// Whether there is an output that opens. A machine can have a device
/// without the Windows service that runs it.
fn has_output() -> bool {
    let device = cpal::default_host().default_output_device();
    match device.map(|device| device.default_output_config()) {
        Some(Ok(_)) => true,
        Some(Err(error)) => {
            say(&format!("SKIPPED, the output device doesn't open: {error}"));
            false
        }
        None => {
            say("SKIPPED, this machine has no output device");
            false
        }
    }
}

/// Not a test of its own: what the second program does. A tone of two
/// seconds, silence of three, and the tone again.
#[test]
fn the_program_that_plays() {
    if env::var_os(PLAYS).is_none() {
        return;
    }
    let device = cpal::default_host().default_output_device().unwrap();
    let config = device.default_output_config().unwrap();
    let (rate, channels) = (config.sample_rate().0, usize::from(config.channels()));
    let mut played = 0_u32;
    // Windows mixes in 32-bit floats.
    assert_eq!(config.sample_format(), cpal::SampleFormat::F32);
    let stream = device
        .build_output_stream(
            &config.config(),
            move |data: &mut [f32], _| {
                for frame in data.chunks_mut(channels) {
                    let at = played as f32 / rate as f32;
                    let on = at < 2.0 || (5.0..7.0).contains(&at);
                    let phase = (played % rate) as f32 / rate as f32 * TONE * TAU;
                    frame.fill(if on { phase.sin() * 0.5 } else { 0.0 });
                    played += 1;
                }
            },
            |error| panic!("{error}"),
            None,
        )
        .unwrap();
    stream.play().unwrap();
    sleep(Duration::from_secs(8));
}

/// Ends the program with the test, also when that fails.
struct Player(Child);

impl Player {
    fn start() -> Self {
        let child = Command::new(env::current_exe().unwrap())
            .args(["--exact", "the_program_that_plays", "--test-threads=1"])
            .env(PLAYS, "1")
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        Self(child)
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Loud;

impl Scorer for Loud {
    fn score(&mut self, window: &[f32; WINDOW]) -> f32 {
        let loud = window.iter().any(|sample| sample.abs() > 0.05);
        if loud {
            0.9
        } else {
            0.01
        }
    }

    fn reset(&mut self) {}
}

/// A listener on what a process plays, and what it was told.
struct Heard {
    folder: tempfile::TempDir,
    listener: Listener,
    captures: Arc<Mutex<Vec<Captures>>>,
    events: Vec<Event>,
}

impl Heard {
    fn of(process: u32) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let captures = Arc::new(Mutex::new(Vec::new()));
        let told = Arc::clone(&captures);
        let sound = CallSound::new(
            move || Ok(process),
            move |captures| told.lock().unwrap().push(captures),
        );
        let listener = Listener::new(
            folder.path(),
            Rules::default(),
            Box::new(Loud),
            Box::new(sound),
            Arc::new(RealDisk::new(|| None)) as Arc<dyn Disk>,
            Arc::new(SystemClock::default()) as Arc<dyn Clock>,
            None,
        );
        Self {
            folder,
            listener,
            captures,
            events: Vec::new(),
        }
    }

    fn listen(&mut self, length: Duration) {
        let started = Instant::now();
        while started.elapsed() < length {
            sleep(Duration::from_millis(100));
            self.listener.step();
            self.events.extend(self.listener.events());
        }
    }

    fn phrases(&self) -> Vec<Phrase> {
        let phrases = self.events.iter().filter_map(|event| match event {
            Event::Phrase(phrase) => Some(phrase.clone()),
            _ => None,
        });
        phrases.collect()
    }

    /// The gaps after the one it begins with.
    fn gaps(&self) -> Vec<Gap> {
        let gaps = self.events.iter().filter_map(|event| match event {
            Event::Gap(gap) if gap.reason != Reason::Off => Some(*gap),
            _ => None,
        });
        gaps.collect()
    }
}

/// How much of a sound is the tone: 1 for nothing else.
fn share_of_tone(samples: &[f32]) -> f32 {
    let (mut sin, mut cos, mut all) = (0.0, 0.0, 0.0);
    for (at, sample) in samples.iter().enumerate() {
        // Whole turns of the tone fit in a second.
        let phase = (at % RATE) as f32 / RATE as f32 * TONE * TAU;
        sin += sample * phase.sin();
        cos += sample * phase.cos();
        all += sample * sample;
    }
    (sin * sin + cos * cos) * 2.0 / (samples.len() as f32 * all).max(1e-12)
}

/// This program plays nothing. That is silence, not trouble, whether Windows
/// delivers it or not. It needs no output device where Windows can capture
/// one app.
#[test]
fn an_app_that_plays_nothing_is_heard_as_silence() {
    if !may_run() {
        return;
    }
    let _alone = alone();
    let mut heard = Heard::of(std::process::id());
    heard.listener.start();
    heard.listen(Duration::from_secs(5));
    let captures = heard.captures.lock().unwrap().clone();
    if captures.is_empty() && !has_output() {
        say("Windows gave neither one app's sound nor everything");
        return;
    }
    say(&format!("silence was captured from {captures:?}"));
    assert_eq!(captures.len(), 1, "it was opened again");
    assert_eq!(heard.listener.state(), State::Listening);
    assert_eq!((heard.phrases(), heard.gaps()), (vec![], vec![]));
}

#[test]
fn a_tone_from_another_program_is_captured_with_its_pause() {
    if !may_run() {
        return;
    }
    let _alone = alone();
    if !has_output() {
        return;
    }
    let mut player = Player::start();
    let mut heard = Heard::of(player.0.id());
    heard.listener.start();
    heard.listen(Duration::from_secs(12));
    let captures = heard.captures.lock().unwrap().clone();
    say(&format!("the tone was captured from {captures:?}"));
    // GitHub's Windows is new enough for one app alone.
    assert_eq!(captures.first(), Some(&Captures::App));

    let phrases = heard.phrases();
    assert_eq!(phrases.len(), 2, "{:?}", heard.events);
    for phrase in &phrases {
        let sound = read_phrase(&heard.folder.path().join(&phrase.path), For::Text).unwrap();
        let first = sound.samples.iter().position(|s| s.abs() > 0.05).unwrap();
        // The second in the middle of it, away from its edges.
        let middle = &sound.samples[first + RATE / 2..first + RATE * 3 / 2];
        let share = share_of_tone(middle);
        assert!(share > 0.95, "{share} of it is the tone");
    }
    // The pause has its length, though nothing played.
    let apart = phrases[1].start.since(phrases[0].start).as_secs_f64();
    say(&format!(
        "the tones began {apart:.3} s apart, 5 s when played"
    ));
    assert!((apart - 5.0).abs() < 0.15, "{apart} s apart");

    // The program is over: that is noticed, and nothing else is captured.
    assert!(player.0.try_wait().unwrap().is_some());
    let state = heard.listener.state();
    let over = matches!(state, State::NotHearing { reason, .. } if reason == Reason::NoMicrophone);
    assert!(over, "{state:?}");
    assert_eq!(heard.captures.lock().unwrap().len(), 1);
}
