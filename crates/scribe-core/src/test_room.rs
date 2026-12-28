//! Tests: a room in which every sample is different, and microphones that
//! hear it.
//!
//! A [`crate::test_audio::Clip`] starts over for every recording and never
//! loses anything, so it can't show whether two recordings together hold all
//! that was said. Here the sound goes on whether or not anyone records it,
//! and each sample says which one it is: a recording's WAV tells exactly what
//! it holds ([`heard`]), and which samples are missing or in two recordings.
//! Its time is the test's ([`Clock`]), so a slow machine changes nothing.
//!
//! The microphones do what a WASAPI stream does under cpal:
//!   - the start returns before the stream delivers (`play` only asks cpal's
//!     thread to start it), so its audio begins a little later;
//!   - a buffer arrives after its last sample was captured;
//!   - closing the stream leaves what was not delivered yet.

use std::{
    collections::HashMap,
    ops::Range,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex, MutexGuard, PoisonError,
    },
    thread::{JoinHandle, ThreadId},
    time::{Duration, Instant},
};

use crossbeam_channel::Receiver;

pub(crate) const RATE: u32 = 16_000;
/// 10 ms, a WASAPI buffer.
pub(crate) const BUFFER: usize = 160;
const BUFFER_TIME: Duration = Duration::from_millis(10);

/// A position is written in three samples of 7 bits each: the first is
/// negative, the last louder than the other two, so no sample passes for one
/// in another place, and any five in a row say where they are. All at about
/// the same low level: never speech, never silence to trim.
const BITS: usize = 7;
const DIGITS: usize = 1 << BITS;
const QUIETEST: i16 = 300;
/// The positions start over after this many samples (6 minutes).
const PERIOD: usize = 3 * DIGITS * DIGITS * DIGITS;

fn sample(at: usize) -> i16 {
    let number = at / 3;
    let place = at % 3;
    let digit = (number >> (BITS * (2 - place))) % DIGITS;
    let level = QUIETEST + digit as i16;
    match place {
        0 => -level,
        1 => level,
        _ => level + DIGITS as i16,
    }
}

/// Where `samples` starts in the room, when its first five samples say so.
fn position(samples: &[i16]) -> Option<usize> {
    let first = samples.iter().take(3).position(|sample| *sample < 0)?;
    let digits = samples.get(first..first + 3)?;
    let number = digits
        .iter()
        .zip([0, 0, DIGITS])
        .try_fold(0, |number, (sample, louder)| {
            let level = sample.unsigned_abs() as usize;
            let digit = level.checked_sub(QUIETEST as usize + louder)?;
            (digit < DIGITS).then_some((number << BITS) + digit)
        })?;
    Some((number * 3 + PERIOD - first) % PERIOD)
}

/// The parts of the room a recording holds, in the recording's order. One
/// part means nothing is missing and nothing is doubled inside it. Zeros
/// between two parts ([`Sends::Zeros`]) must be as many as the samples they
/// stand for.
pub(crate) fn heard(recording: &[i16]) -> Vec<Range<usize>> {
    let mut parts: Vec<Range<usize>> = Vec::new();
    let mut rest = recording;
    while !rest.is_empty() {
        let zeros = rest.iter().take_while(|sample| **sample == 0).count();
        rest = &rest[zeros..];
        if rest.is_empty() {
            break;
        }
        let from = position(rest).expect("a recording of the room");
        if let Some(before) = parts.last().filter(|_| zeros > 0) {
            assert_eq!(before.end + zeros, from, "zeros of another length");
        }
        let len = rest
            .iter()
            .enumerate()
            .take_while(|(index, value)| **value == sample(from + index))
            .count();
        assert!(len > 0, "a recording of the room");
        parts.push(from..from + len);
        rest = &rest[len..];
    }
    parts
}

/// The time these tests go by: it stands still until the test moves it on,
/// 5 ms at a time, and each time only once everyone who waits for it has
/// seen the time before. So it makes no difference how slow the machine is.
pub(crate) struct Clock(Mutex<Time>);

struct Time {
    now: Instant,
    round: u64,
    /// Who acts on the time, by thread.
    watchers: HashMap<ThreadId, Watcher>,
}

struct Watcher {
    what: &'static str,
    /// The round it is looking in, and the last one it looked in to the end.
    looks: u64,
    looked: u64,
}

pub(crate) const TICK: Duration = Duration::from_millis(5);

/// Waits for another thread, however long it takes. The limit only ends a
/// test that hangs.
pub(crate) fn wait_for(what: &str, done: impl Fn() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(
            started.elapsed() < Duration::from_secs(120),
            "timed out waiting for {what}"
        );
        std::thread::sleep(Duration::from_micros(200));
    }
}

impl Clock {
    fn time(&self) -> MutexGuard<'_, Time> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn now(&self) -> Instant {
        self.time().now
    }

    /// From here until the guard goes, the time waits for this thread.
    pub(crate) fn watch(self: &Arc<Self>, what: &'static str) -> Watch {
        let mut time = self.time();
        let looks = time.round;
        let thread = std::thread::current().id();
        let new = !time.watchers.contains_key(&thread);
        time.watchers.entry(thread).or_insert(Watcher {
            what,
            looks,
            looked: 0,
        });
        drop(time);
        Watch(new.then(|| (self.clone(), thread)))
    }

    /// This thread has looked at everything there is now; it looks again
    /// after `wait`.
    pub(crate) fn look_after<T>(&self, wait: impl FnOnce() -> T) -> T {
        let thread = std::thread::current().id();
        if let Some(watcher) = self.time().watchers.get_mut(&thread) {
            watcher.looked = watcher.looks;
        }
        let waited = wait();
        let mut time = self.time();
        let round = time.round;
        if let Some(watcher) = time.watchers.get_mut(&thread) {
            watcher.looks = round;
        }
        waited
    }

    /// Who watches the time.
    pub(crate) fn watchers(&self) -> Vec<&'static str> {
        let time = self.time();
        let mut watchers: Vec<_> = time.watchers.values().map(|watcher| watcher.what).collect();
        watchers.sort_unstable();
        watchers
    }

    /// Waits until every watcher acted on all that happened so far.
    fn settle(&self) {
        let round = {
            let mut time = self.time();
            time.round += 1;
            time.round
        };
        wait_for("everyone to look at the time", || {
            let time = self.time();
            time.watchers
                .values()
                .all(|watcher| watcher.looked >= round)
        });
    }
}

pub(crate) struct Watch(Option<(Arc<Clock>, ThreadId)>);

impl Drop for Watch {
    fn drop(&mut self) {
        if let Some((clock, thread)) = &self.0 {
            clock.time().watchers.remove(thread);
        }
    }
}

/// How a microphone behaves.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Microphone {
    /// How long opening it takes.
    pub(crate) opening: Duration,
    /// From its stream's start to the first sample it delivers.
    pub(crate) begins: Duration,
    /// How long it delivers zeros before it hears.
    pub(crate) zeros: Duration,
    /// From a buffer's last sample to its arrival.
    pub(crate) arrives: Duration,
}

/// What the microphones make of the room.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sends {
    /// A quiet room, below the level of speech.
    Quiet,
    /// Someone speaks: [`SPEECH`] times as loud.
    Speech,
    /// Exact zeros: a closed noise gate, or a mute switch.
    Zeros,
}

/// How much louder speech is than the room. Its quietest sample is louder
/// than the loudest of the quiet room, so a recording tells them apart.
const SPEECH: i16 = 4;
const LOUDEST_QUIET: i16 = QUIETEST + 2 * DIGITS as i16;

struct Stream {
    number: usize,
    arrives: Duration,
    /// The next buffer to deliver, and the first that is not zeros.
    buffer: usize,
    hears: usize,
    dead: bool,
    send: Box<dyn FnMut(Vec<f32>, Instant) + Send>,
    failed: Box<dyn Fn() + Send>,
}

/// The room, and the microphones opened in it, in order.
pub(crate) struct Room {
    pub(crate) clock: Arc<Clock>,
    since: Instant,
    microphones: Vec<Microphone>,
    opened: AtomicUsize,
    streams: Mutex<Vec<Stream>>,
    /// The buffer that holds this sample is lost on its way.
    pub(crate) loses: Mutex<Option<usize>>,
    /// What the microphones send from now on.
    pub(crate) sends: Mutex<Sends>,
    /// Scribe watches the microphones for a mute switch and learns about
    /// them, as [`Room::DEVICE`].
    pub(crate) live_check: AtomicBool,
    /// When each stream was closed, in order.
    closed: Mutex<Vec<(usize, Instant)>>,
    /// What every finished recording held.
    saved: Mutex<Vec<Vec<i16>>>,
}

impl Room {
    /// The microphones' id.
    pub(crate) const DEVICE: &'static str = "room";

    /// The last of `microphones` stands for all after it too.
    pub(crate) fn new(microphones: &[Microphone]) -> Self {
        let now = Instant::now();
        Self {
            clock: Arc::new(Clock(Mutex::new(Time {
                now,
                round: 0,
                watchers: HashMap::new(),
            }))),
            since: now,
            microphones: microphones.to_vec(),
            opened: AtomicUsize::new(0),
            streams: Mutex::default(),
            loses: Mutex::default(),
            sends: Mutex::new(Sends::Quiet),
            live_check: AtomicBool::new(false),
            closed: Mutex::default(),
            saved: Mutex::default(),
        }
    }

    /// The sample being heard now.
    pub(crate) fn now(&self) -> usize {
        self.sample_at(self.clock.now())
    }

    fn sample_at(&self, at: Instant) -> usize {
        ((at - self.since).as_micros() * u128::from(RATE) / 1_000_000) as usize
    }

    fn time_of(&self, buffer: usize) -> Instant {
        self.since + BUFFER_TIME * buffer as u32
    }

    /// Ms from `from` until the stream with this number was closed.
    pub(crate) fn closed_after(&self, stream: usize, from: usize) -> u64 {
        let closed = self.closed.lock().unwrap();
        let (_, at) = closed.iter().find(|(number, _)| *number == stream).unwrap();
        ((self.sample_at(*at) - from) * 1_000 / RATE as usize) as u64
    }

    fn microphone(&self, number: usize) -> Microphone {
        self.microphones[number.min(self.microphones.len() - 1)]
    }

    /// Opening the next microphone, for as long as that takes.
    pub(crate) fn open(&self) {
        let _watched = self.clock.watch("opening");
        let takes = self.microphone(self.opened.load(Ordering::SeqCst)).opening;
        let open = self.clock.now() + takes;
        while self.clock.now() < open {
            self.clock
                .look_after(|| std::thread::sleep(Duration::from_millis(1)));
        }
    }

    /// Starts a stream: `send` gets each buffer with the moment its last
    /// sample was captured, until `stop` closes.
    pub(crate) fn play(
        self: Arc<Self>,
        stop: Receiver<()>,
        send: impl FnMut(Vec<f32>, Instant) + Send + 'static,
        failed: impl Fn() + Send + 'static,
    ) -> JoinHandle<()> {
        let number = self.opened.fetch_add(1, Ordering::SeqCst);
        let microphone = self.microphone(number);
        let begins = self.clock.now() + microphone.begins;
        let buffer_at = |at: Instant| {
            (at - self.since)
                .as_micros()
                .div_ceil(BUFFER_TIME.as_micros()) as usize
        };
        self.streams.lock().unwrap().push(Stream {
            number,
            arrives: microphone.arrives,
            buffer: buffer_at(begins),
            hears: buffer_at(begins + microphone.zeros),
            dead: false,
            send: Box::new(send),
            failed: Box::new(failed),
        });
        std::thread::spawn(move || {
            let _ = stop.recv();
            // What it did not deliver yet is gone.
            self.streams
                .lock()
                .unwrap()
                .retain(|stream| stream.number != number);
            let now = self.clock.now();
            self.closed.lock().unwrap().push((number, now));
        })
    }

    fn deliver(&self, now: Instant) {
        let sends = *self.sends.lock().unwrap();
        for stream in self.streams.lock().unwrap().iter_mut() {
            while !stream.dead && self.time_of(stream.buffer + 1) + stream.arrives <= now {
                let from = stream.buffer * BUFFER;
                let hears = stream.buffer >= stream.hears;
                stream.buffer += 1;
                let mut loses = self.loses.lock().unwrap();
                if loses
                    .take_if(|at| (from..from + BUFFER).contains(at))
                    .is_some()
                {
                    continue;
                }
                let louder = match sends {
                    _ if !hears => 0,
                    Sends::Quiet => 1,
                    Sends::Speech => SPEECH,
                    Sends::Zeros => 0,
                };
                let samples = (from..from + BUFFER)
                    .map(|at| f32::from(sample(at) * louder) / f32::from(i16::MAX))
                    .collect();
                (stream.send)(samples, self.time_of(stream.buffer));
            }
        }
    }

    /// Time goes on for `ms`.
    pub(crate) fn pass(&self, ms: u64) {
        assert_eq!(ms % TICK.as_millis() as u64, 0);
        for _ in 0..ms / TICK.as_millis() as u64 {
            self.clock.settle();
            let now = self.clock.now() + TICK;
            self.deliver(now);
            self.clock.time().now = now;
        }
        self.clock.settle();
    }

    /// Time goes on until the first `streams` streams are closed.
    pub(crate) fn pass_until_closed(&self, streams: usize) {
        self.clock.settle();
        for _ in 0..4_000 {
            let closed = self.closed.lock().unwrap();
            let first = closed.iter().filter(|(number, _)| *number < streams);
            if first.count() == streams {
                return;
            }
            drop(closed);
            self.pass(TICK.as_millis() as u64);
        }
        panic!("the microphone was still open after 20 s");
    }

    /// The microphone goes away, and Windows says so or does not.
    pub(crate) fn unplug(&self, number: usize, says_so: bool) {
        let mut streams = self.streams.lock().unwrap();
        let stream = streams
            .iter_mut()
            .find(|stream| stream.number == number)
            .unwrap();
        stream.dead = true;
        if says_so {
            (stream.failed)();
        }
    }

    /// Reads a finished recording before anything moves or deletes it.
    pub(crate) fn save(&self, wav: Option<&str>) {
        let samples = wav.map_or_else(Vec::new, |wav| {
            hound::WavReader::open(wav)
                .unwrap()
                .into_samples::<i16>()
                .map(Result::unwrap)
                .map(|sample| {
                    if sample.abs() > LOUDEST_QUIET {
                        sample / SPEECH
                    } else {
                        sample
                    }
                })
                // The zeros before the microphone heard anything.
                .skip_while(|sample| *sample == 0)
                .collect()
        });
        self.saved.lock().unwrap().push(samples);
    }

    /// The parts of the room each finished recording holds.
    pub(crate) fn recordings(&self) -> Vec<Vec<Range<usize>>> {
        let saved = self.saved.lock().unwrap();
        saved.iter().map(|recording| heard(recording)).collect()
    }
}

#[test]
fn a_recording_says_exactly_what_it_holds() {
    let room = |range: Range<usize>| range.map(sample).collect::<Vec<_>>();
    for from in [0, 1, 2, 160, 49_151, 49_152, 500_000] {
        let whole = from..from + 9_000;
        assert_eq!(heard(&room(whole.clone())), std::slice::from_ref(&whole));
    }
    // A buffer missing, and one that is there twice.
    let lost = [room(320..640), room(800..1_600)].concat();
    assert_eq!(heard(&lost), [320..640, 800..1_600]);
    let doubled = [room(320..640), room(480..1_600)].concat();
    assert_eq!(heard(&doubled), [320..640, 480..1_600]);
    // Zeros in between, for as long as they lasted.
    let paused = [room(320..640), vec![0; 160], room(800..1_600)].concat();
    assert_eq!(heard(&paused), [320..640, 800..1_600]);
    // Low enough to pass for a quiet room.
    assert!(room(0..9_000).iter().all(|value| value.abs() < 560));
}
