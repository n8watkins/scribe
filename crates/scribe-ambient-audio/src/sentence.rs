//! One sentence from a microphone, for the room test of the setup: how well
//! is somebody understood from where they sit? The sound is in memory only,
//! and gone with [`OneSentence`]. Nothing here can write a file.

use std::{sync::Arc, time::Duration};

use crate::{
    input::{sink, Message, Source},
    listener::DIGITAL_SILENCE,
    resample::Resampler,
    time::samples_to_micros,
    Clock, Cut, Cutter, Ended, Input, InputError, Rules, Scorer, RATE,
};

/// A sentence was said when a voice was heard for this long: a cough or a
/// chair is none.
const LEAST_VOICE: Duration = Duration::from_millis(300);

/// Somebody waits for the text here, so a shorter pause than in the room's
/// talk ends it.
const PAUSE: usize = RATE as usize * 12 / 10;

/// What was said, at 16 kHz.
#[derive(Debug, Clone, PartialEq)]
pub struct Sentence {
    pub samples: Vec<f32>,
    /// How long the voice detector was sure of a voice in it.
    pub voice: Duration,
}

/// An open microphone that waits for one sentence. Dropping it closes the
/// microphone.
pub struct OneSentence {
    /// Closed before the source is let go of.
    open: Option<Box<dyn Send>>,
    source: Source,
    input: Box<dyn Input>,
    scorer: Box<dyn Scorer>,
    resampler: Resampler,
    cutter: Cutter,
    sound: Vec<f32>,
    level: f32,
    /// Something other than digital silence arrived.
    alive: bool,
}

impl OneSentence {
    /// Opens the microphone.
    pub fn open(
        mut input: Box<dyn Input>,
        mut scorer: Box<dyn Scorer>,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, InputError> {
        let (sink, source) = sink(clock);
        let open = input.open(sink)?;
        let resampler = Resampler::new(open.rate)
            .ok_or_else(|| InputError(format!("an unusable rate: {}", open.rate)))?;
        scorer.reset();
        Ok(Self {
            open: Some(open.stream),
            source,
            input,
            scorer,
            resampler,
            cutter: Cutter::new(Rules {
                pause: PAUSE,
                ..Rules::default()
            }),
            sound: Vec::new(),
            level: 0.0,
            alive: false,
        })
    }

    /// Takes what the microphone heard since the last call. The sentence comes
    /// once, when it is over, and the microphone is closed then. Call it a few
    /// times a second.
    pub fn step(&mut self) -> Result<Option<Sentence>, InputError> {
        while self.open.is_some() {
            let Some(message) = self.source.next() else {
                break;
            };
            let samples = match message {
                Message::Sound { samples, .. } => samples,
                Message::Failed(error) => {
                    self.open = None;
                    return Err(error);
                }
            };
            if let Some(sentence) = self.hear(samples) {
                self.open = None;
                return Ok(Some(sentence));
            }
        }
        Ok(None)
    }

    fn hear(&mut self, mut samples: Vec<f32>) -> Option<Sentence> {
        for sample in &mut samples {
            if !sample.is_finite() {
                *sample = 0.0;
            }
        }
        self.alive |= samples.iter().any(|s| s.abs() > DIGITAL_SILENCE);
        if !samples.is_empty() {
            let power: f32 = samples.iter().map(|s| s * s).sum();
            self.level = (power / samples.len() as f32).sqrt().clamp(0.0, 1.0);
        }
        let (mut converted, mut cuts) = (Vec::new(), Vec::new());
        self.resampler.push(&samples, &mut converted);
        self.cutter.push(&converted, &mut *self.scorer, &mut cuts);
        for cut in cuts {
            match cut {
                Cut::Begin { .. } => self.sound.clear(),
                Cut::Sound(sound) => self.sound.extend(sound),
                Cut::End(ended) => {
                    if let Some(sentence) = self.over(&ended) {
                        return Some(sentence);
                    }
                }
                // Longer than any sentence: this much is enough of it.
                Cut::Split(ended) => {
                    self.sound.truncate((ended.end - ended.start) as usize);
                    if let Some(sentence) = self.over(&ended) {
                        return Some(sentence);
                    }
                }
            }
        }
        None
    }

    fn over(&mut self, ended: &Ended) -> Option<Sentence> {
        let samples = std::mem::take(&mut self.sound);
        let voice = Duration::from_micros(samples_to_micros(ended.voice) as u64);
        (voice >= LEAST_VOICE).then_some(Sentence { samples, voice })
    }

    /// How loud the newest sound was, 0 to 1.
    pub fn level(&self) -> f32 {
        self.level
    }

    /// Whether somebody is speaking, as far as it can tell.
    pub fn in_sentence(&self) -> bool {
        self.cutter.in_phrase()
    }

    /// Nothing but digital silence so far: the microphone is muted, blocked or
    /// off. One that works is never that quiet.
    pub fn is_dead(&self) -> bool {
        !self.alive
    }

    /// Whether the system says the microphone is muted.
    pub fn muted(&self) -> Option<bool> {
        self.input.muted()
    }
}
