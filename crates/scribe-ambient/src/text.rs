//! Text for the phrases, in the background: the oldest waiting one, one at a
//! time, and never while a dictation is under way or being saved. While
//! Scribe asks whether anybody is there, what was said since goes first: it
//! may be the answer.
//!
//! A phrase waits until its text is stored. Whatever stops the work in
//! between (a dictation, a crash, a missing model) leaves it waiting.

use std::time::Duration;

use scribe_ambient_audio::{read_phrase, voice_in, For};
use scribe_ambient_store::{self as store, Outcome};

use crate::{
    app::{NoText, Phrase, Said},
    engine::{lock, Engine},
};

/// After the engine said "not now" without a dictation.
const NOT_NOW: Duration = Duration::from_secs(30);
/// After [`IN_A_ROW`] phrases failed.
const REST: Duration = Duration::from_secs(10 * 60);
const IN_A_ROW: u32 = 3;
/// What failed gets another try once the engine works again, not more often
/// than this.
const RETRY: Duration = Duration::from_secs(60 * 60);

/// How one phrase went.
enum Done {
    /// Its text, or that there is none.
    Text(Outcome),
    /// Its file can't be read. That says nothing about the engine.
    NoSound,
    NotNow,
    Failed,
}

impl Engine {
    /// Turns the next waiting phrase into text. Returns whether it dealt with
    /// one: then there may be another. Only one thread may call this.
    pub fn make_text(&self) -> bool {
        let clock = &self.parts.clock;
        if self.stop.asked() {
            return false;
        }
        let next = self.with_core(|core| {
            if clock.now().steady < core.text.wait_until {
                return Ok(None);
            }
            core.next_pending()
        });
        let phrase = match next {
            Ok(Some(phrase)) => phrase,
            Ok(None) => return false,
            Err(error) => {
                log::error!("The next phrase to transcribe can't be read: {error}");
                return false;
            }
        };
        let done = self.transcribe(&phrase);
        let stored = self.with_core(|core| -> store::Result<bool> {
            let now = clock.now().steady;
            let outcome = match done {
                Done::Text(outcome) => outcome,
                Done::NoSound => Outcome::Failed,
                Done::NotNow => {
                    // A dictation is over when it is over.
                    if !self.stop.asked() {
                        core.text.wait_until = now + NOT_NOW;
                    }
                    return Ok(false);
                }
                Done::Failed => {
                    core.text.failed += 1;
                    if core.text.failed >= IN_A_ROW {
                        core.text.failed = 0;
                        core.text.trouble = true;
                        core.text.wait_until = now + REST;
                        log::warn!("Transcribing fails: listening's text waits ten minutes");
                    }
                    Outcome::Failed
                }
            };
            // False when it became part of a dictation or was deleted.
            let mine = core.store.finish_phrase(phrase.id, &outcome)?;
            if outcome == Outcome::Failed {
                return Ok(true);
            }
            core.text.failed = 0;
            if mine {
                if let Outcome::Text(text) = &outcome {
                    core.may_answer(&phrase, text);
                }
                core.audio_may_go(&[phrase.id])?;
            }
            let retried = core.text.retried;
            if core.text.trouble && retried.is_none_or(|at| now.saturating_sub(at) >= RETRY) {
                core.text.trouble = false;
                core.text.retried = Some(now);
                core.store.retry_failed()?;
            }
            Ok(true)
        });
        stored.unwrap_or_else(|error| {
            log::error!("A phrase's text can't be stored: {error}");
            false
        })
    }

    fn transcribe(&self, phrase: &store::Phrase) -> Done {
        let Some(path) = &phrase.audio else {
            return Done::NoSound;
        };
        let sound = match read_phrase(&self.parts.folder.join(path), For::Text) {
            Ok(sound) => sound,
            Err(error) => {
                log::warn!("A phrase can't be read: {error}");
                return Done::NoSound;
            }
        };
        let rules = &self.parts.rules;
        let (_, voice) = voice_in(&sound.samples, rules, &mut **lock(&self.scorer));
        if self.stop.asked() {
            return Done::NotNow;
        }
        let heard = Phrase {
            samples: &sound.samples,
            voice,
        };
        match self.parts.speech.transcribe(&heard, &self.stop) {
            Ok(Said::Text(text)) if text.trim().is_empty() => Done::Text(Outcome::NoText),
            Ok(Said::Text(text)) => Done::Text(Outcome::Text(text)),
            Ok(Said::Nothing) => Done::Text(Outcome::NoText),
            Ok(Said::MadeUp(text)) => Done::Text(Outcome::Filtered(text)),
            // An engine that was killed for a dictation reports a failure.
            Err(_) if self.stop.asked() => Done::NotNow,
            Err(NoText::NotNow) => Done::NotNow,
            Err(NoText::Failed(error)) => {
                log::warn!("A phrase could not be transcribed: {error}");
                Done::Failed
            }
        }
    }
}
