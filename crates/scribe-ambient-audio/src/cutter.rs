//! Cuts a stream of 16 kHz sound into phrases (docs/ROADMAP.md, "Cutting
//! speech into phrases").
//!
//! Every decision is made on whole detector windows of 32 ms, counted from
//! the start of the stream, so the phrases are the same however the sound
//! arrives. Everything here is counted in samples since that start; what
//! time that was is the caller's business.
//!
//! - A window scoring [`Rules::start`] or more is a **voice**. The first one
//!   begins a phrase, [`Rules::lead`] before the window, but never before
//!   the end of the phrase before it, so nothing is kept twice.
//! - A phrase ends after a **pause**: [`Rules::pause`] without a voice, or
//!   [`Rules::long_pause`] once it is [`Rules::long_after`] long. The last
//!   [`Rules::tail`] of sound after the voice is kept; the rest is silence
//!   and is dropped.
//! - A phrase never gets longer than [`Rules::longest`]. It is cut at the
//!   quietest moment since `long_after`, and the next phrase begins with
//!   exactly the sample after the cut.
//!
//! So the only sound that is dropped lies more than `tail` after a voice and
//! more than `lead` before the next one.
//!
//! The sound of a phrase is handed out while it is spoken ([`Cut::Sound`]),
//! except silence that may turn out to be the pause that ends it. The cut at
//! the longest length is the one time the end lies in the past:
//! [`Cut::Split`] takes back what was handed out after it and gives it to
//! the next phrase.

use std::collections::VecDeque;

use crate::{
    detector::{Scorer, WINDOW},
    RATE,
};

/// The numbers of the plan, in samples at 16 kHz.
#[derive(Debug, Clone, PartialEq)]
pub struct Rules {
    /// A window with this score is a voice, and starts a phrase.
    pub start: f32,
    /// A phrase with a window of this score is worth transcribing.
    pub text: f32,
    /// Kept before the first voice.
    pub lead: usize,
    /// Kept after the last voice. At most [`Rules::long_pause`].
    pub tail: usize,
    /// This long without a voice ends a phrase.
    pub pause: usize,
    /// From this length on, the shorter pause ends it.
    pub long_after: usize,
    pub long_pause: usize,
    /// No phrase is longer.
    pub longest: usize,
}

impl Default for Rules {
    fn default() -> Self {
        let rate = RATE as usize;
        Self {
            start: 0.30,
            text: 0.50,
            lead: rate,
            tail: rate / 2,
            pause: rate * 2,
            long_after: rate * 12,
            long_pause: rate * 6 / 10,
            longest: rate * 25,
        }
    }
}

/// The quietest moment is looked for in steps of 10 ms, over 100 ms.
const QUIET_STEP: usize = RATE as usize / 100;
const QUIET_STEPS: usize = 10;

/// Enough for the soft beginning of a word, and too little to make a short
/// phrase look as if it began before the cut: 0.2 s.
const CUT_LEAD: u64 = RATE as u64 / 5;

/// What a finished phrase is, in samples since the start of the stream.
#[derive(Debug, Clone, PartialEq)]
pub struct Ended {
    pub start: u64,
    /// The first sample after it.
    pub end: u64,
    /// The highest score in it.
    pub peak: f32,
    /// Samples in windows scoring [`Rules::text`] or more.
    pub voice: u64,
    pub why: Why,
}

/// Why a phrase ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// Nobody spoke for a while.
    Pause,
    /// It reached the longest length; the next one goes on right after it.
    Longest,
    /// The caller asked, or the sound ended.
    Asked,
}

/// What happened to the sound, in order.
#[derive(Debug, Clone, PartialEq)]
pub enum Cut {
    /// A phrase began at this sample.
    Begin { start: u64 },
    /// More of the phrase, right after what came before.
    Sound(Vec<f32>),
    /// The phrase is over; its sound has all been handed out.
    End(Ended),
    /// The phrase ended at a sample already handed out, and another begins
    /// there. The next [`Cut::Sound`] starts again from that sample.
    Split(Ended),
}

/// A scored window.
#[derive(Debug, Clone, Copy)]
struct Window {
    start: u64,
    length: usize,
    score: f32,
}

impl Window {
    fn middle(&self) -> u64 {
        self.start + self.length as u64 / 2
    }
}

struct Phrase {
    start: u64,
    /// The end of its last voice.
    voice_end: u64,
    /// The first sample not handed out yet.
    given: u64,
    windows: Vec<Window>,
}

pub struct Cutter {
    rules: Rules,
    /// The sound still needed; its first sample is number `kept_from`.
    kept: VecDeque<f32>,
    kept_from: u64,
    /// Samples before this one have been scored.
    scored: u64,
    /// The end of the last phrase: nothing before it is kept again.
    done: u64,
    phrase: Option<Phrase>,
}

impl Cutter {
    /// A new stream. The scorer must be fresh too.
    pub fn new(mut rules: Rules) -> Self {
        rules.tail = rules.tail.min(rules.long_pause).min(rules.pause);
        rules.long_after = rules.long_after.min(rules.longest / 2);
        Self {
            rules,
            kept: VecDeque::new(),
            kept_from: 0,
            scored: 0,
            done: 0,
            phrase: None,
        }
    }

    /// Whether a phrase is being spoken.
    pub fn in_phrase(&self) -> bool {
        self.phrase.is_some()
    }

    /// Samples of the stream so far.
    pub fn heard(&self) -> u64 {
        self.kept_from + self.kept.len() as u64
    }

    /// The next sound of the stream, of any length.
    pub fn push(&mut self, samples: &[f32], scorer: &mut dyn Scorer, out: &mut Vec<Cut>) {
        // In parts, so that a long piece doesn't pile up in `kept`.
        for part in samples.chunks(WINDOW) {
            self.kept.extend(part);
            while self.heard() - self.scored >= WINDOW as u64 {
                self.next_window(WINDOW, scorer, out);
            }
        }
    }

    /// No phrase that begins later reaches back before this sample.
    pub fn not_before(&mut self, sample: u64) {
        self.done = self.done.max(sample.min(self.scored));
    }

    /// Ends the phrase being spoken, if there is one, with the sound heard
    /// so far. The stream goes on; if the voice does too, the next phrase
    /// begins right where this one ended. If nobody speaks just now, the next
    /// phrase reaches back over this moment by [`CUT_LEAD`] at most, so that
    /// it belongs to what comes after the cut.
    pub fn end_phrase(&mut self, out: &mut Vec<Cut>) {
        if let Some(phrase) = &self.phrase {
            let end = self.keep_until(phrase, self.scored);
            self.end_at(end, Why::Asked, out);
        }
        self.not_before(self.scored.saturating_sub(CUT_LEAD));
    }

    /// The stream is over: scores what is left of it (filled up with zeros,
    /// as the shipped detector does) and ends the phrase.
    pub fn finish(&mut self, scorer: &mut dyn Scorer, out: &mut Vec<Cut>) {
        let left = (self.heard() - self.scored) as usize;
        if left > 0 {
            self.next_window(left, scorer, out);
        }
        self.end_phrase(out);
    }

    /// How far a phrase reaches when nothing more is said, looking at the
    /// sound up to `until`.
    fn keep_until(&self, phrase: &Phrase, until: u64) -> u64 {
        until
            .min(phrase.voice_end + self.rules.tail as u64)
            .min(phrase.start + self.rules.longest as u64)
    }

    fn next_window(&mut self, length: usize, scorer: &mut dyn Scorer, out: &mut Vec<Cut>) {
        let start = self.scored;
        let end = start + length as u64;
        let mut samples = [0.0; WINDOW];
        for (to, from) in samples.iter_mut().zip(self.range(start, end)) {
            *to = *from;
        }
        let score = scorer.score(&samples);
        self.scored = end;
        let voice = score >= self.rules.start;

        if voice && self.phrase.is_none() {
            let start = start.saturating_sub(self.rules.lead as u64).max(self.done);
            self.phrase = Some(Phrase {
                start,
                voice_end: end,
                given: start,
                windows: Vec::new(),
            });
            out.push(Cut::Begin { start });
        }
        if let Some(phrase) = &mut self.phrase {
            if voice {
                phrase.voice_end = end;
            }
            phrase.windows.push(Window {
                start,
                length,
                score,
            });
            self.give(out);
            self.end_if_over(out);
        }
        self.forget();
    }

    /// Hands out the phrase's sound up to the last scored sample, less a
    /// pause that may end it.
    fn give(&mut self, out: &mut Vec<Cut>) {
        let Some(phrase) = &self.phrase else { return };
        let (from, to) = (phrase.given, self.keep_until(phrase, self.scored));
        if to > from {
            out.push(Cut::Sound(self.range(from, to).copied().collect()));
            if let Some(phrase) = &mut self.phrase {
                phrase.given = to;
            }
        }
    }

    fn end_if_over(&mut self, out: &mut Vec<Cut>) {
        let Some(phrase) = &self.phrase else { return };
        let rules = &self.rules;
        let length = self.scored - phrase.start;
        let pause = self.scored - phrase.voice_end;
        let long = length >= rules.long_after as u64;
        if pause >= rules.pause as u64 || (long && pause >= rules.long_pause as u64) {
            let end = self.keep_until(phrase, self.scored);
            return self.end_at(end, Why::Pause, out);
        }
        if length < rules.longest as u64 {
            return;
        }
        let at = self.quietest(
            phrase.start + rules.long_after as u64,
            phrase.start + rules.longest as u64,
        );
        let goes_on = phrase
            .windows
            .iter()
            .any(|window| window.score >= rules.start && window.middle() >= at);
        if !goes_on {
            // The quietest moment is in the pause at its end: nothing is
            // left to begin another phrase with.
            let end = self.keep_until(phrase, self.scored);
            return self.end_at(end, Why::Pause, out);
        }
        self.split_at(at, out);
        self.give(out);
    }

    fn end_at(&mut self, end: u64, why: Why, out: &mut Vec<Cut>) {
        if let Some(phrase) = self.phrase.take() {
            self.done = end;
            out.push(Cut::End(self.ended(&phrase, end, why)));
        }
    }

    fn split_at(&mut self, at: u64, out: &mut Vec<Cut>) {
        let Some(phrase) = self.phrase.take() else {
            return;
        };
        out.push(Cut::Split(self.ended(&phrase, at, Why::Longest)));
        self.done = at;
        self.phrase = Some(Phrase {
            start: at,
            voice_end: phrase.voice_end,
            given: at,
            windows: phrase
                .windows
                .into_iter()
                .filter(|window| window.middle() >= at)
                .collect(),
        });
    }

    fn ended(&self, phrase: &Phrase, end: u64, why: Why) -> Ended {
        let mut ended = Ended {
            start: phrase.start,
            end,
            peak: 0.0,
            voice: 0,
            why,
        };
        for window in phrase.windows.iter().filter(|window| window.middle() < end) {
            ended.peak = ended.peak.max(window.score);
            if window.score >= self.rules.text {
                ended.voice += window.length as u64;
            }
        }
        ended
    }

    /// The middle of the quietest 100 ms between two samples; the latest one
    /// when several are as quiet.
    fn quietest(&self, from: u64, to: u64) -> u64 {
        let sound: Vec<f32> = self.range(from, to).copied().collect();
        let energy: Vec<f64> = sound
            .as_chunks::<QUIET_STEP>()
            .0
            .iter()
            .map(|step| step.iter().map(|s| f64::from(*s) * f64::from(*s)).sum())
            .collect();
        let quietest = energy
            .windows(QUIET_STEPS)
            .map(|steps| steps.iter().sum::<f64>())
            .enumerate()
            .fold((0, f64::INFINITY), |best, (at, energy)| {
                if energy <= best.1 {
                    (at, energy)
                } else {
                    best
                }
            })
            .0;
        from + ((quietest + QUIET_STEPS / 2) * QUIET_STEP) as u64
    }

    fn range(&self, from: u64, to: u64) -> impl Iterator<Item = &f32> {
        let from = (from - self.kept_from) as usize;
        let to = (to - self.kept_from) as usize;
        self.kept.range(from..to)
    }

    /// Lets go of the sound no rule can ask for any more.
    fn forget(&mut self) {
        let needed_from = match &self.phrase {
            // What wasn't handed out, and where the quietest moment may be.
            Some(phrase) => phrase
                .given
                .min(phrase.start + self.rules.long_after as u64),
            // The lead of a phrase that begins with the next window.
            None => self
                .scored
                .saturating_sub(self.rules.lead as u64)
                .max(self.done),
        };
        let drop = needed_from.saturating_sub(self.kept_from) as usize;
        self.kept.drain(..drop.min(self.kept.len()));
        self.kept_from += drop as u64;
    }
}
