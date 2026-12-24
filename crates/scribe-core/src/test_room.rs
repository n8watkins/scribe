//! Tests: a room in which every sample is different, and microphones that
//! hear it.
//!
//! A [`crate::test_audio::Clip`] starts over for every recording and never
//! loses anything, so it can't show whether two recordings together hold all
//! that was said. Here the sound goes on whether or not anyone records it,
//! and each sample says which one it is: a recording's WAV tells exactly what
//! it holds ([`heard`]), and which samples are missing or in two recordings,
//! however slow the machine is.
//!
//! The microphones do what a WASAPI stream does under cpal:
//!   - the start returns before the stream delivers (`play` only asks cpal's
//!     thread to start it), so its audio begins a little later;
//!   - a buffer arrives after its last sample was captured;
//!   - closing the stream leaves what was not delivered yet.

use std::{
    ops::Range,
    sync::Mutex,
    time::{Duration, Instant},
};

use crossbeam_channel::{Receiver, RecvTimeoutError};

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
/// part means nothing is missing and nothing is doubled inside it.
pub(crate) fn heard(recording: &[i16]) -> Vec<Range<usize>> {
    let mut parts = Vec::new();
    let mut rest = recording;
    while !rest.is_empty() {
        let from = position(rest).expect("a recording of the room");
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

pub(crate) struct Room {
    since: Instant,
    /// From a stream's start to the first sound it hears.
    pub(crate) begins_after: Duration,
    /// From a buffer's last sample to its arrival.
    pub(crate) arrives_after: Duration,
    /// How long opening each microphone takes, the first one first; no time
    /// for those not listed.
    pub(crate) opening: Mutex<Vec<Duration>>,
    /// The buffer that holds this sample is lost on its way.
    pub(crate) loses: Mutex<Option<usize>>,
    /// What every finished recording held.
    saved: Mutex<Vec<Vec<i16>>>,
}

impl Room {
    pub(crate) fn new(begins_after: Duration, arrives_after: Duration) -> Self {
        Self {
            since: Instant::now(),
            begins_after,
            arrives_after,
            opening: Mutex::default(),
            loses: Mutex::default(),
            saved: Mutex::default(),
        }
    }

    /// The sample being heard now.
    pub(crate) fn now(&self) -> usize {
        (self.since.elapsed().as_micros() * u128::from(RATE) / 1_000_000) as usize
    }

    fn time_of(&self, buffer: usize) -> Instant {
        self.since + BUFFER_TIME * buffer as u32
    }

    /// Opening a microphone, which takes as long as [`Room::opening`] says.
    pub(crate) fn open(&self) {
        let mut opening = self.opening.lock().unwrap();
        let takes = (!opening.is_empty()).then(|| opening.remove(0));
        drop(opening);
        std::thread::sleep(takes.unwrap_or_default());
    }

    /// A stream started at `started`: sends each buffer with the moment its
    /// last sample was captured, until `stop` closes.
    pub(crate) fn play(
        &self,
        started: Instant,
        stop: &Receiver<()>,
        mut send: impl FnMut(Vec<f32>, Instant) -> bool,
    ) {
        let begins = (started + self.begins_after).saturating_duration_since(self.since);
        let mut buffer = begins.as_micros().div_ceil(BUFFER_TIME.as_micros()) as usize;
        loop {
            let ends = self.time_of(buffer + 1);
            let wait = (ends + self.arrives_after).saturating_duration_since(Instant::now());
            // A thread that a busy machine runs late hands over all that is
            // due before it looks at the stop, as cpal's does.
            if !wait.is_zero() && !matches!(stop.recv_timeout(wait), Err(RecvTimeoutError::Timeout))
            {
                return;
            }
            let from = buffer * BUFFER;
            buffer += 1;
            let lost = self
                .loses
                .lock()
                .unwrap()
                .take_if(|at| (from..from + BUFFER).contains(at));
            if lost.is_some() {
                continue;
            }
            let samples = (from..from + BUFFER)
                .map(|at| f32::from(sample(at)) / f32::from(i16::MAX))
                .collect();
            if !send(samples, ends) {
                return;
            }
        }
    }

    /// Reads a finished recording before anything moves or deletes it.
    pub(crate) fn save(&self, wav: Option<&str>) {
        let samples = wav.map_or_else(Vec::new, |wav| {
            hound::WavReader::open(wav)
                .unwrap()
                .into_samples::<i16>()
                .map(Result::unwrap)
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
    // Low enough to pass for a quiet room.
    assert!(room(0..9_000).iter().all(|value| value.abs() < 560));
}
