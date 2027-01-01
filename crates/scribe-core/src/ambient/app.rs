//! What the engine of all-day listening asks of Scribe ([`Scribe`]), and the
//! speech engine it shares with dictation ([`DictationEngine`]).
//!
//! Nothing here may call the engine.

use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use chrono::FixedOffset;
use scribe_ambient::{
    audio::{microphone::Microphone, Detector, Input, InputError, Reason, Scorer, Space},
    store::{Keep, KeepFor, NewDictation, SavedAs},
    App, CallApp, Dictated, MayListen, News, NoText, OnCaptures, Phrase, Said, Speech, Stop,
};

use super::{
    calls::Microphones,
    lock,
    reports::Known,
    room_test::{self, RoomText, TextOfThisPc},
    watch::Look,
    Pc,
};
#[cfg(not(windows))]
use super::{calls::TheseMicrophones, pc::ThisPc};
#[cfg(windows)]
use crate::platform::{TheseMicrophones, ThisPc};
use crate::{
    audio::{listening_microphone, MuteSwitch},
    backend::BackendState,
    core::Core,
    host::Host,
    settings::AppSettings,
    sounds::{self, Cue},
    transcript::{RecordingTimes, Transcript},
    whisper_server::WarmTranscriber,
};

/// Where the Parakeet program is handed a phrase, in listening's folder.
pub(super) const PHRASE_FILE: &str = "phrase.wav";

/// The speech models write "Thank you" for near-silence. With less voice than
/// this in a phrase, such words are theirs.
const ENOUGH_VOICE: Duration = Duration::from_millis(500);

pub(crate) type MakeMicrophone = Arc<dyn Fn() -> Box<dyn Input> + Send + Sync>;
/// It is told what is really captured.
pub(crate) type MakeCallSound = Arc<dyn Fn(OnCaptures) -> Box<dyn Input> + Send + Sync>;
pub(crate) type MakeDetector = Box<dyn Fn() -> Box<dyn Scorer> + Send + Sync>;

/// What it hears and transcribes with, and the PC it runs on. The tests bring
/// their own.
#[derive(Clone)]
pub(crate) struct Devices {
    pub microphone: MakeMicrophone,
    /// What a call app plays. `None`: Windows is asked for it.
    pub call_sound: Option<MakeCallSound>,
    /// Reads the detector's model once, when the engine opens.
    pub load_voice_detector: Arc<dyn Fn() -> Result<MakeDetector, String> + Send + Sync>,
    pub speech: Arc<dyn Speech>,
    /// The same for the room test of the setup.
    pub room_text: Arc<dyn RoomText>,
    pub pc: Arc<dyn Pc>,
    /// Who else has a microphone of this PC open.
    pub microphones: Arc<dyn Microphones>,
}

impl Devices {
    /// The microphone the settings name, the voice detector Scribe ships, and
    /// the speech model dictation has loaded.
    pub fn of_this_pc(core: &Core) -> Self {
        let backend = core.backend().clone();
        let model = core
            .paths()
            .resource_dir()
            .map(|folder| folder.join("models").join(crate::voice::VAD_MODEL));
        Self {
            microphone: Arc::new(move || Box::new(microphone(backend.clone()))),
            call_sound: None,
            load_voice_detector: Arc::new(move || {
                let model = model.as_ref().ok_or("the app's resources are missing")?;
                let detector = Detector::from_file(model)
                    .map_err(|error| format!("the voice detector's model: {error}"))?;
                Ok(Box::new(move || Box::new(detector.fresh())))
            }),
            speech: Arc::new(DictationEngine {
                warm: core.warm_transcriber().clone(),
                folder: super::folder(core.paths()),
            }),
            room_text: Arc::new(TextOfThisPc {
                host: core.host().clone(),
                backend: core.backend().clone(),
                warm: core.warm_transcriber().clone(),
                file: room_test::file(core.paths()),
            }),
            #[cfg(windows)]
            pc: Arc::new(ThisPc::default()),
            #[cfg(not(windows))]
            pc: Arc::new(ThisPc),
            #[cfg(windows)]
            microphones: Arc::new(TheseMicrophones::default()),
            #[cfg(not(windows))]
            microphones: Arc::new(TheseMicrophones),
        }
    }
}

/// Which microphone the settings say, for listening. `None`: Windows chooses.
pub(super) fn chosen_microphone(settings: &AppSettings) -> Option<&str> {
    let own = settings.listening_mic_id.as_deref();
    own.or(settings.selected_mic_id.as_deref())
}

/// What the settings say is kept.
pub(super) fn keep(settings: &AppSettings) -> Keep {
    let text = match settings.listening_keep_days {
        Some(days) => KeepFor::Days(u32::from(days)),
        None => KeepFor::Forever,
    };
    let audio = match settings.listening_saves_audio {
        true => text,
        false => KeepFor::Days(0),
    };
    Keep { text, audio }
}

/// A stream of its own from the microphone the settings name at that moment.
/// It may be the one a dictation uses: Windows mixes for both, so neither
/// notices the other.
fn microphone(backend: BackendState) -> Microphone {
    let opened: Arc<Mutex<Option<MuteSwitch>>> = Arc::default();
    let switch = Arc::clone(&opened);
    Microphone::new(
        move || {
            let chosen = backend
                .db()
                .and_then(|db| db.get_settings())
                .and_then(|settings| listening_microphone(chosen_microphone(&settings)));
            let (device, mute) = chosen.map_err(|error| InputError(error.message))?;
            *lock(&opened) = Some(mute);
            Ok(device)
        },
        move || lock(&switch).as_ref()?.is_muted(),
    )
}

pub(super) struct Scribe {
    pub host: Arc<dyn Host>,
    pub backend: BackendState,
    pub set_up: Arc<AtomicBool>,
    /// The user wants to be asked about calls, and the app can record them.
    pub asks_about_calls: Arc<AtomicBool>,
    pub microphone: MakeMicrophone,
    pub call_sound: Option<MakeCallSound>,
    pub voice_detector: MakeDetector,
    pub look: Look,
    pub pc: Arc<dyn Pc>,
    /// As the settings say. It is asked for with the database held, so it is
    /// not read from there.
    pub keep: Arc<Mutex<Keep>>,
}

impl App for Scribe {
    /// The guest check and the calls are the engine's own. Asked about once a
    /// second, which is also when what the engine did by itself is noticed.
    fn may_listen(&self) -> MayListen {
        self.look.again();
        match self.set_up.load(Ordering::SeqCst) {
            true => MayListen::Yes,
            false => MayListen::SetupFirst,
        }
    }

    fn microphone(&self) -> Box<dyn Input> {
        (self.microphone)()
    }

    fn voice_detector(&self) -> Box<dyn Scorer> {
        (self.voice_detector)()
    }

    fn keep(&self) -> Keep {
        *lock(&self.keep)
    }

    fn dictation(&self, session: &str) -> Dictated {
        let known = self.backend.reports().known(session);
        let found = match &known {
            Known::Underway => return Dictated::Underway,
            Known::Gone => return Dictated::Gone,
            Known::Saved { transcript_id, .. } => self
                .backend
                .db()
                .and_then(|db| db.get_transcript_by_id(transcript_id)),
            Known::Before { started_at } => self
                .backend
                .db()
                .and_then(|db| db.get_transcript_begun_at(started_at)),
        };
        match found {
            Ok(Some(transcript)) => match known {
                Known::Saved {
                    times,
                    pasted_audio,
                    ..
                } => saved(transcript, times, pasted_audio),
                _ => match transcript.recording_times() {
                    Some(times) => saved(transcript, times, false),
                    None => Dictated::Gone,
                },
            },
            // History is off, or the save failed: what was said is ordinary
            // talk, which listening has the words of itself.
            Ok(None) => Dictated::Gone,
            Err(error) => {
                log::warn!("Listening can't look into History: {}", error.message);
                Dictated::Underway
            }
        }
    }

    fn last_input(&self) -> Option<Duration> {
        self.pc.last_input()
    }

    /// **Here Scribe's voice comes in.** [`News::StillThere`] is told once
    /// for every time it is asked whether anybody is there, when the question
    /// is on the screen already. What asks out loud, on a thread of its own:
    /// 1. calls `Engine::prompt_begins` with the question, and says nothing
    ///    if that is `false`;
    /// 2. speaks, and stops when `Engine::question` has that one no more;
    /// 3. calls `Engine::prompt_ends` when the room is silent again.
    ///
    /// What is heard in between is erased, whoever says it.
    fn tell(&self, news: News) {
        if let News::StillThere(_) = news {
            log::info!("All-day listening asks whether anybody is still there");
        }
        let words = match self.set_up.load(Ordering::SeqCst) {
            true => words_for(&news),
            false => words_without_listening(&news),
        };
        if let Some((title, body)) = words {
            log::warn!("All-day listening: {news:?}");
            notify(self.host.as_ref(), title, body);
        }
    }

    fn microphone_opened(&self) {
        let settings = self.backend.db().and_then(|db| db.get_settings());
        if settings.is_ok_and(|settings| settings.listening_open_sound) {
            sounds::play(&self.backend, Cue::Room);
        }
    }

    fn records_calls(&self) -> bool {
        self.asks_about_calls.load(Ordering::SeqCst)
    }

    fn call_app(&self, app: &str) -> CallApp {
        self.pc.call_app(app)
    }

    fn call_sound(&self, _: &str, told: OnCaptures) -> Option<Box<dyn Input>> {
        self.call_sound.as_ref().map(|make| make(told))
    }
}

fn saved(transcript: Transcript, times: RecordingTimes, pasted_audio: bool) -> Dictated {
    let offset = FixedOffset::east_opt(times.utc_offset_minutes.saturating_mul(60));
    let offset = offset.unwrap_or(FixedOffset::east_opt(0).expect("UTC"));
    Dictated::Saved(NewDictation {
        history_id: transcript.id,
        saved_as: match (transcript.is_note, pasted_audio) {
            (true, _) => SavedAs::Note,
            (false, true) => SavedAs::Audio,
            (false, false) => SavedAs::Text,
        },
        started_at: times.started_at.with_timezone(&offset),
        ended_at: times.stopped_at,
        text: transcript.text,
    })
}

pub(super) fn notify(host: &dyn Host, title: &str, body: &str) {
    if let Err(error) = host.notify(title, body) {
        log::warn!("Could not show the \"{title}\" notification: {error}");
    }
}

/// The notification for a piece of news.
fn words_for(news: &News) -> Option<(&'static str, &'static str)> {
    use scribe_ambient::audio::ServiceError;
    Some(match news {
        News::NotHearing(reason) => (
            "Scribe can't hear the room",
            match reason {
                Reason::NoMicrophone => {
                    "All-day listening is on, but there is no microphone that works."
                }
                Reason::Muted => {
                    "All-day listening is on, but your microphone is muted or blocked."
                }
                _ => "All-day listening is on, but no sound comes from your microphone.",
            },
        ),
        News::Broken(ServiceError::Gone) => (
            "All-day listening stopped",
            "Something went wrong. Scribe starts it again within a minute.",
        ),
        News::Broken(ServiceError::Stuck) => (
            "All-day listening doesn't answer",
            "Your microphone may still be on. Restart Scribe to be sure it's off.",
        ),
        News::Space(Space::Low) => (
            "Your drive is filling up",
            "Less than 20 GB is free. All-day listening saves its audio there.",
        ),
        News::Space(Space::TextOnly) => (
            "Your drive is almost full",
            "All-day listening keeps only the text of what it hears until there is more room.",
        ),
        News::Space(Space::Full) => (
            "All-day listening stopped",
            "Your drive is full. Free up some space to go on.",
        ),
        // It is asked, not notified.
        News::Space(Space::Enough) | News::StillThere(_) => return None,
    })
}

/// The same while only calls are recorded: nothing is said of a feature the
/// user never turned on. What goes wrong in a call is shown with the call.
fn words_without_listening(news: &News) -> Option<(&'static str, &'static str)> {
    use scribe_ambient::audio::ServiceError;
    Some(match news {
        News::Broken(ServiceError::Stuck) => (
            "Your microphone may still be on",
            "Something that records calls doesn't answer. Restart Scribe to be sure it's off.",
        ),
        News::Space(Space::Low) => (
            "Your drive is filling up",
            "Less than 20 GB is free. Scribe saves recorded calls there.",
        ),
        News::Space(Space::TextOnly) => (
            "Your drive is almost full",
            "Scribe keeps only the text of recorded calls until there is more room.",
        ),
        News::Space(Space::Full) => (
            "Your drive is full",
            "Scribe can't record calls until you free up some space.",
        ),
        News::NotHearing(_)
        | News::Broken(ServiceError::Gone)
        | News::Space(Space::Enough)
        | News::StillThere(_) => return None,
    })
}

/// The speech model dictation uses, for phrases (`whisper_server/background.rs`).
struct DictationEngine {
    warm: WarmTranscriber,
    folder: PathBuf,
}

impl Speech for DictationEngine {
    fn transcribe(&self, phrase: &Phrase<'_>, stop: &Stop) -> Result<Said, NoText> {
        if stop.asked() {
            return Err(NoText::NotNow);
        }
        let file = self.folder.join(PHRASE_FILE);
        let text = self.warm.transcribe_in_background(phrase.samples, &file)?;
        Ok(said(text, phrase.voice))
    }

    /// Nothing to do: from the key on no phrase is started, and the one being
    /// worked on may finish while the user talks. If the dictation needs the
    /// engine before that, it takes it (`Background::go_first`).
    fn step_aside(&self) {}
}

pub(super) fn said(text: String, voice: Duration) -> Said {
    if text.trim().is_empty() {
        Said::Nothing
    } else if voice < ENOUGH_VOICE && crate::voice::is_silence_phrase(&text, voice.is_zero()) {
        Said::MadeUp(text)
    } else {
        Said::Text(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_for_silence_count_only_with_a_voice() {
        let short = Duration::from_millis(300);
        let made_up = |text: &str| Said::MadeUp(text.to_string());
        let real = |text: &str| Said::Text(text.to_string());
        assert_eq!(said(" ".into(), ENOUGH_VOICE), Said::Nothing);
        assert_eq!(said("Thank you.".into(), short), made_up("Thank you."));
        assert_eq!(said("Thank you.".into(), ENOUGH_VOICE), real("Thank you."));
        // A short real word, unless there was no voice at all.
        assert_eq!(said("Okay.".into(), short), real("Okay."));
        assert_eq!(said("Okay.".into(), Duration::ZERO), made_up("Okay."));
        assert_eq!(said("Come in.".into(), Duration::ZERO), real("Come in."));
    }
}
