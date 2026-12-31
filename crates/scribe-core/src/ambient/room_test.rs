//! The room test, the last step of the setup of all-day listening: somebody
//! says a sentence from the farthest seat, and sees what Scribe made of it.
//!
//! **Nothing of it stays.** The sound is in memory
//! ([`scribe_ambient::audio::OneSentence`]) and gone with its text; only the
//! Parakeet program has to be handed a file, which is removed as soon as it
//! answered, and at the next start if Scribe ended in between
//! ([`remove_leftover`]). The text is on the page and nowhere else: not in
//! the Timeline, not in History, and never in the log.
//!
//! It works before the setup is finished and needs no engine. It uses the
//! microphone and the speech model listening would use.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

use scribe_ambient::{
    audio::{OneSentence, Sentence, SystemClock},
    NoText, Said,
};

use super::{
    app::{said, Devices},
    lock,
};
use crate::{
    backend::BackendState, error::CommandError, host::Host, paths::Paths,
    whisper_server::WarmTranscriber,
};

/// How often the microphone is looked at: the meter follows this.
const LOOK: Duration = Duration::from_millis(50);
/// A microphone that says nothing at all for this long is off.
const DEAD_AFTER: Duration = Duration::from_secs(2);
/// Without a sentence for this long there will be none.
const PATIENCE: Duration = Duration::from_secs(20);
/// How long the text may take: the speech model may have to be loaded first,
/// and a dictation goes before.
const TEXT_PATIENCE: Duration = Duration::from_secs(90);
const ASK_AGAIN: Duration = Duration::from_millis(200);

/// Where the test is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoomState {
    /// The microphone is being opened.
    Opening,
    /// It waits for somebody to speak.
    Listening,
    /// Somebody speaks.
    Hearing,
    /// The microphone is closed, and the sentence is being turned into text.
    Writing,
    /// What Scribe understood. The end of the test, as all below.
    Heard(String),
    /// Nobody was heard, or there were no words in it.
    NothingHeard,
    /// Not a sound comes from the microphone: it is muted or blocked. It goes
    /// on by itself when that changes.
    Muted,
    /// The microphone can't be used. In words for the user.
    NoMicrophone(String),
    /// There is no speech model to try. In words for the user.
    NoModel(String),
    /// The speech model gave no answer.
    NoText,
}

/// One go at the room test. Letting go of it closes the microphone within
/// moments and forgets what was heard.
pub struct RoomTest(Arc<Shared>);

struct Shared {
    now: Mutex<(RoomState, f32)>,
    over: AtomicBool,
}

impl RoomTest {
    pub(super) fn start(devices: Devices) -> Result<Self, CommandError> {
        let shared = Arc::new(Shared {
            now: Mutex::new((RoomState::Opening, 0.0)),
            over: AtomicBool::new(false),
        });
        let test = Arc::clone(&shared);
        thread::Builder::new()
            .name("ambient-room-test".into())
            .spawn(move || test.run(&devices))
            .map_err(|error| {
                log::error!("The room test has no thread: {error}");
                CommandError::new("room_test", "The room test couldn't start. Try again.")
            })?;
        Ok(Self(shared))
    }

    /// Never waits, so the window's thread may ask.
    pub fn state(&self) -> RoomState {
        lock(&self.0.now).0.clone()
    }

    /// How loud it is in the room, 0 to 1. Zero once the microphone is closed.
    pub fn level(&self) -> f32 {
        lock(&self.0.now).1
    }
}

impl Drop for RoomTest {
    fn drop(&mut self) {
        self.0.over.store(true, Ordering::SeqCst);
    }
}

impl Shared {
    fn is_over(&self) -> bool {
        self.over.load(Ordering::SeqCst)
    }

    fn set(&self, state: RoomState, level: f32) {
        *lock(&self.now) = (state, level);
    }

    fn run(&self, devices: &Devices) {
        let text = devices.room_text.as_ref();
        if let Some(why) = text.blocker() {
            return self.set(RoomState::NoModel(why), 0.0);
        }
        text.prepare();
        let end = match self.listen(devices) {
            Ok(None) => return,
            Ok(Some(sentence)) => {
                self.set(RoomState::Writing, 0.0);
                self.write(text, &sentence)
            }
            Err(state) => state,
        };
        self.set(end, 0.0);
    }

    /// The sentence, or how the test ended without one. `None`: nobody waits
    /// for it any more. The microphone is closed when this returns.
    fn listen(&self, devices: &Devices) -> Result<Option<Sentence>, RoomState> {
        let detector = (devices.load_voice_detector)().map_err(|error| {
            log::error!("The room test has no voice detector: {error}");
            RoomState::NoText
        })?;
        let failed = |error: scribe_ambient::audio::InputError| RoomState::NoMicrophone(error.0);
        let clock = Arc::new(SystemClock::default());
        let mut hears =
            OneSentence::open((devices.microphone)(), detector(), clock).map_err(failed)?;
        let opened = Instant::now();
        loop {
            if self.is_over() {
                return Ok(None);
            }
            if let Some(sentence) = hears.step().map_err(failed)? {
                return Ok(Some(sentence));
            }
            let open_for = opened.elapsed();
            let dead = hears.is_dead() && open_for >= DEAD_AFTER;
            // Somebody who speaks may finish.
            if open_for >= PATIENCE && !hears.in_sentence() {
                return Err(match dead {
                    true => RoomState::Muted,
                    false => RoomState::NothingHeard,
                });
            }
            let state = match (dead, hears.in_sentence()) {
                (true, _) => RoomState::Muted,
                (_, true) => RoomState::Hearing,
                _ => RoomState::Listening,
            };
            self.set(state, hears.level());
            thread::sleep(LOOK);
        }
    }

    fn write(&self, text: &dyn RoomText, sentence: &Sentence) -> RoomState {
        let since = Instant::now();
        loop {
            match text.text(sentence) {
                Ok(Said::Text(text)) => return RoomState::Heard(text),
                Ok(Said::Nothing | Said::MadeUp(_)) => return RoomState::NothingHeard,
                Err(NoText::NotNow) if since.elapsed() < TEXT_PATIENCE => {}
                Err(error) => {
                    log::error!("The room test got no text: {error:?}");
                    return RoomState::NoText;
                }
            }
            if self.is_over() {
                return RoomState::NoText;
            }
            thread::sleep(ASK_AGAIN);
        }
    }
}

/// The speech engine, for one sentence somebody waits for.
pub(crate) trait RoomText: Send + Sync {
    /// Why there can't be any text, in words for the user.
    fn blocker(&self) -> Option<String>;
    /// Loads the model if it is not there. Returns at once.
    fn prepare(&self);
    fn text(&self, sentence: &Sentence) -> Result<Said, NoText>;
}

/// The model dictation uses. A dictation still goes first.
pub(super) struct TextOfThisPc {
    pub host: Arc<dyn Host>,
    pub backend: BackendState,
    pub warm: WarmTranscriber,
    pub file: PathBuf,
}

impl RoomText for TextOfThisPc {
    fn blocker(&self) -> Option<String> {
        crate::model_manager::speech_model_blocker(self.host.as_ref(), &self.backend)
            .map(|error| error.message)
    }

    /// Like the start of a dictation: with "Keep the speech model loaded" off
    /// it goes again after as long as after one.
    fn prepare(&self) {
        self.warm.prewarm();
    }

    fn text(&self, sentence: &Sentence) -> Result<Said, NoText> {
        self.warm
            .transcribe_in_background(&sentence.samples, &self.file)
            .map(|text| said(text, sentence.voice))
    }
}

/// Where the Parakeet program is handed the sentence. Not in listening's
/// folder: before the setup there is none.
pub(super) fn file(paths: &Paths) -> PathBuf {
    paths.cache_dir().join("room-test.wav")
}

/// Of a test that was going on when Scribe crashed.
pub(super) fn remove_leftover(file: &Path) {
    let _ = fs::remove_file(file);
}
