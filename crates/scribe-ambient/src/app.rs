//! What the engine asks of Scribe, and what it tells it.

use std::{
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    time::Duration,
};

use scribe_ambient_audio::{call_sound::Captures, Input, Scorer, ServiceError, Space};
use scribe_ambient_store::{Keep, NewDictation};

use crate::questions::QuestionId;

/// The app around the engine. It is asked and told from the engine's threads
/// and from whichever thread calls the engine. **None of these may call the
/// engine**, and all should come back soon.
pub trait App: Send + Sync {
    /// Whether it may listen at all just now. Asked before every start, and
    /// about once a second: when it says no, listening stops.
    fn may_listen(&self) -> MayListen;

    /// The microphone listening uses, as the settings say. Asked once per
    /// start of the engine and once for every call that is recorded, so the
    /// device is chosen when the [`Input`] is opened:
    /// `scribe_ambient_audio::microphone::Microphone` takes one function for
    /// that and one for the mute state.
    fn microphone(&self) -> Box<dyn Input>;

    /// A fresh voice detector. Listening keeps one, and another goes over
    /// phrases from a crash or before they are transcribed.
    fn voice_detector(&self) -> Box<dyn Scorer>;

    /// The Keep setting. Asked often, with the database held.
    fn keep(&self) -> Keep;

    /// What became of a dictation the engine was told of. Asked at the start
    /// and about once a minute until it is settled, so that an event that got
    /// lost holds nothing up for good. `session` is what
    /// [`crate::Engine::dictation_started`] was given, maybe before a crash.
    fn dictation(&self, session: &str) -> Dictated;

    /// How long ago the keyboard or the mouse was last used, and `None` when
    /// that can't be told. Asked only when the away rule needs to know: a few
    /// times an hour, and once a second while it asks or the user is away.
    /// Never while listening is off, paused or kept to locking alone. It must
    /// not wait for anything.
    fn last_input(&self) -> Option<Duration>;

    /// Something the user should hear of. The engine holds no lock then.
    fn tell(&self, news: News);

    /// The microphone hears the room from now on, after it was closed: turned
    /// on, back from a pause or a lock, or at the start. Not when only the
    /// microphone was changed, or came back after trouble. Everyone in the
    /// room may be told with a sound. The engine holds no lock then.
    fn microphone_opened(&self) {}

    // ---- Recorded calls (docs/CALLS.md) ----

    /// Whether calls can be recorded: the app asks everyone's yes, shows that
    /// a call is recorded, and can stop it. Until this says yes,
    /// [`crate::Answer::RecordThisCall`] is refused. Asked about once a second
    /// during a call too: a no ends it.
    fn records_calls(&self) -> bool {
        false
    }

    /// Whether this app still runs, and as which process. `app` is what
    /// [`crate::MicrophoneUser::app`] said. Asked about once a second while a
    /// call in it is recorded, and each time its sound is opened. It must not
    /// wait for anything.
    fn call_app(&self, _app: &str) -> CallApp {
        CallApp::Unknown
    }

    /// Another source for what the app plays than Windows, for a test. It
    /// calls `told` each time it is opened. With `None` the engine takes
    /// [`CallSound`](scribe_ambient_audio::call_sound::CallSound) with the
    /// process of [`Self::call_app`].
    fn call_sound(&self, _app: &str, _told: OnCaptures) -> Option<Box<dyn Input>> {
        None
    }
}

/// Hears what is really captured of a call.
pub type OnCaptures = Box<dyn FnMut(Captures) + Send>;

/// The app a call is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallApp {
    /// It runs, and this is the process that all its others come from.
    Running(u32),
    /// It has closed, which ends the call.
    Closed,
    /// Windows doesn't let Scribe look. Then its sound can't be captured, and
    /// the call ends when it lets go of the microphone.
    Unknown,
}

/// The speech engine that dictation uses.
pub trait Speech: Send + Sync {
    /// Turns a phrase into text. It runs on the engine's text thread, one
    /// phrase at a time, and may take as long as it needs.
    ///
    /// Dictation goes first: look at `stop` before starting and wherever it
    /// can be stopped, and give [`NoText::NotNow`] when it is.
    fn transcribe(&self, phrase: &Phrase<'_>, stop: &Stop) -> Result<Said, NoText>;

    /// A dictation begins: whatever [`Self::transcribe`] is doing has to stop
    /// or make room now. Called from the thread that reports the dictation,
    /// also when nothing is being transcribed, so it must not wait.
    fn step_aside(&self);
}

/// The sound of one phrase, for the speech engine.
#[derive(Debug, Clone, Copy)]
pub struct Phrase<'a> {
    /// One channel at 16 kHz.
    pub samples: &'a [f32],
    /// How long the voice detector was sure of a voice in it. Whisper makes
    /// up a "Thank you" on near-silence: a silence phrase with less than half
    /// a second of voice is [`Said::MadeUp`].
    pub voice: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    Text(String),
    /// No words in it.
    Nothing,
    /// Text the engine invented. It is kept, and never shown.
    MadeUp(String),
}

/// Why there is no answer for a phrase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoText {
    /// It was stopped, or there is no speech model or engine just now. The
    /// phrase waits, and nothing counts as failed.
    NotNow,
    /// The engine failed on this phrase. Three in a row pause the text for
    /// ten minutes.
    Failed(String),
}

/// Whether text has to wait. It turns true in the middle of a phrase.
#[derive(Debug, Default)]
pub struct Stop {
    /// Dictations being reported right now.
    pub(crate) announced: AtomicUsize,
    /// A dictation is under way or being saved.
    pub(crate) dictating: AtomicBool,
    pub(crate) closing: AtomicBool,
}

impl Stop {
    pub fn asked(&self) -> bool {
        self.announced.load(Ordering::SeqCst) > 0
            || self.dictating.load(Ordering::SeqCst)
            || self.closing.load(Ordering::SeqCst)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MayListen {
    Yes,
    /// Setup was never completed.
    SetupFirst,
}

/// What became of a dictation.
#[derive(Debug, Clone)]
pub enum Dictated {
    /// It is still recorded, transcribed or saved.
    Underway,
    /// It is in History: as text, a note or pasted audio.
    Saved(NewDictation),
    /// It is not in History and will not be: cancelled, too short, nothing
    /// heard, a test, or lost in a crash.
    Gone,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum News {
    /// It should be listening and heard nothing for a minute.
    NotHearing(scribe_ambient_audio::Reason),
    /// The listening thread died or hangs. With [`ServiceError::Stuck`] the
    /// microphone may still be open.
    Broken(ServiceError),
    /// Room on the drive went down to [`Space::Low`] (a warning),
    /// [`Space::TextOnly`] (audio goes once its text exists) or
    /// [`Space::Full`] (it stopped listening).
    Space(Space),
    /// Is anybody still there? The time to ask it out loud:
    /// [`crate::Engine::prompt_begins`] says how.
    StillThere(QuestionId),
}
