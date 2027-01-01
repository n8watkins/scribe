//! What the Listening page asks of the engine: the stored settings of
//! all-day listening and of calls, the switch, the setup with its room test, and deleting
//! everything. [`CoreListening`] is the real engine; a proof run gets the
//! fixture engine (`fixtures::FixtureListening`) and the tests their own, so
//! a test or a proof never opens a microphone and never deletes anything
//! real.

use crate::on_screen::{self, Shown};
pub use scribe_core::ambient::{
    RoomState, Setup,
    on_calls::CallsState,
    pages::{Away, Problem, Status, Turned, audio::Reason as Silence},
};
pub use scribe_core::settings::DeleteFromTimelineToo;
use scribe_core::{
    ambient::{self, RoomTest},
    core::Core,
    error::CommandError,
    model_manager,
    settings::AppSettings,
    whisper_server,
};
use scribe_desktop::open::WindowsSettings;

pub use crate::pages::microphone::engine::Mic;

/// For how many days text and audio are kept when not forever.
pub const SHORT_KEEP: u16 = 30;

/// The settings the page shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListeningSettings {
    /// The setup is complete.
    pub set_up: bool,
    pub starts_with_scribe: bool,
    /// Its own microphone, or none for the one dictation uses.
    pub mic_id: Option<String>,
    pub asks_when_away: bool,
    pub shows_mark: bool,
    pub open_sound: bool,
    pub saves_audio: bool,
    /// For how many days text and audio are kept; none: forever.
    pub keep_days: Option<u16>,
    /// What a delete in History does to the Timeline's copy.
    pub history_deletes: DeleteFromTimelineToo,
    /// The key that turns it on and off ("Ctrl+Alt+L"), or "".
    pub key: String,
    /// "Ask to record calls". It needs no setup.
    pub asks_about_calls: bool,
}

impl ListeningSettings {
    pub fn from_settings(s: &AppSettings) -> Self {
        Self {
            set_up: ambient::is_set_up(s),
            starts_with_scribe: s.listening_starts_with_scribe,
            mic_id: s.listening_mic_id.clone(),
            asks_when_away: s.listening_asks_when_away,
            shows_mark: s.show_listening_mark,
            open_sound: s.listening_open_sound,
            saves_audio: s.listening_saves_audio,
            keep_days: s.listening_keep_days,
            history_deletes: s.delete_from_timeline_too,
            key: s.hotkeys.toggle_listening.clone().unwrap_or_default(),
            asks_about_calls: s.calls_ask,
        }
    }

    pub fn apply(&mut self, change: &Change) {
        match change {
            Change::StartsWithScribe(on) => self.starts_with_scribe = *on,
            Change::Mic(id) => self.mic_id.clone_from(id),
            Change::AsksWhenAway(on) => self.asks_when_away = *on,
            Change::ShowsMark(on) => self.shows_mark = *on,
            Change::OpenSound(on) => self.open_sound = *on,
            Change::SavesAudio(on) => self.saves_audio = *on,
            Change::KeepDays(days) => self.keep_days = *days,
            Change::HistoryDeletes(choice) => self.history_deletes = *choice,
            Change::AsksAboutCalls(on) => self.asks_about_calls = *on,
        }
    }
}

impl Default for ListeningSettings {
    fn default() -> Self {
        Self::from_settings(&AppSettings::default())
    }
}

/// One save.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    StartsWithScribe(bool),
    Mic(Option<String>),
    AsksWhenAway(bool),
    ShowsMark(bool),
    OpenSound(bool),
    SavesAudio(bool),
    KeepDays(Option<u16>),
    HistoryDeletes(DeleteFromTimelineToo),
    AsksAboutCalls(bool),
}

impl Change {
    /// The setting's stored name.
    pub fn key(&self) -> &'static str {
        match self {
            Change::StartsWithScribe(_) => "listeningStartsWithScribe",
            Change::Mic(_) => "listeningMicId",
            Change::AsksWhenAway(_) => "listeningAsksWhenAway",
            Change::ShowsMark(_) => "showListeningMark",
            Change::OpenSound(_) => "listeningOpenSound",
            Change::SavesAudio(_) => "listeningSavesAudio",
            Change::KeepDays(_) => "listeningKeepDays",
            Change::HistoryDeletes(_) => "deleteFromTimelineToo",
            Change::AsksAboutCalls(_) => "callsAsk",
        }
    }

    pub fn value(&self) -> serde_json::Value {
        match self {
            Change::Mic(id) => id.clone().into(),
            Change::KeepDays(days) => (*days).into(),
            Change::HistoryDeletes(choice) => serde_json::json!(choice),
            Change::StartsWithScribe(on)
            | Change::AsksWhenAway(on)
            | Change::ShowsMark(on)
            | Change::OpenSound(on)
            | Change::SavesAudio(on)
            | Change::AsksAboutCalls(on) => (*on).into(),
        }
    }

    pub fn patch(&self) -> serde_json::Map<String, serde_json::Value> {
        serde_json::Map::from_iter([(self.key().to_string(), self.value())])
    }
}

/// Whether what is heard becomes text at once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Speech {
    #[default]
    Ready,
    /// The text waits for the next dictation: listening only uses a model
    /// that is loaded, and "Keep the speech model loaded" is off.
    WaitsForDictation,
    /// There is no speech model on this PC.
    NoModel,
}

/// One go at the room test. Letting go of it closes the microphone and
/// forgets what was heard. Neither call ever waits.
pub trait Ear: Send {
    fn state(&self) -> RoomState;
    /// How loud it is in the room, 0 to 1.
    fn level(&self) -> f32;
}

impl Ear for RoomTest {
    fn state(&self) -> RoomState {
        RoomTest::state(self)
    }

    fn level(&self) -> f32 {
        RoomTest::level(self)
    }
}

/// How listening is doing, for the switch, and how every part of Scribe says
/// it. Both none while there is no engine, as before the setup is complete.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Now {
    pub status: Option<Status>,
    pub shown: Option<Shown>,
    /// How far asking about calls got. `None` when this Scribe can't record
    /// any, and then the page has nothing about them.
    pub calls: Option<CallsState>,
}

/// Every call but [`Self::now`] may block: the controller makes them off
/// the interface thread.
pub trait ListeningEngine: Send + Sync + 'static {
    fn settings(&self) -> Result<ListeningSettings, CommandError>;
    /// Saves the one setting: the stored settings after it.
    fn save(&self, change: &Change) -> Result<ListeningSettings, CommandError>;
    fn microphones(&self) -> Result<Vec<Mic>, CommandError>;
    fn speech(&self) -> Speech;
    fn now(&self) -> Now;
    /// The switch, and what came of it: a guest may have to agree first.
    fn turn(&self, on: bool) -> Result<Turned, CommandError>;
    fn room_test(&self) -> Result<Box<dyn Ear>, CommandError>;
    /// The end of the setup: saves it and turns listening on.
    fn finish_setup(&self, setup: Setup) -> Result<(), CommandError>;
    /// Opens what asks about calls once more, after it could not.
    fn try_calls_again(&self);
    /// Text, audio, titles, everything. Listening is off after it.
    fn delete_everything(&self) -> Result<(), CommandError>;
    /// Windows' own page for encrypting the drive.
    fn open_drive_encryption(&self) -> Result<(), CommandError>;
}

/// The real engine's answers.
pub struct CoreListening(pub Core);

impl ListeningEngine for CoreListening {
    fn settings(&self) -> Result<ListeningSettings, CommandError> {
        let settings = self.0.backend().db()?.get_settings()?;
        Ok(ListeningSettings::from_settings(&settings))
    }

    fn save(&self, change: &Change) -> Result<ListeningSettings, CommandError> {
        let stored = scribe_core::settings_store::patch_settings_now(&self.0, &change.patch())?;
        Ok(ListeningSettings::from_settings(&stored))
    }

    fn microphones(&self) -> Result<Vec<Mic>, CommandError> {
        let list = scribe_core::audio::list_microphones(&self.0)?;
        Ok(list.iter().map(Mic::from_info).collect())
    }

    fn speech(&self) -> Speech {
        if model_manager::dictation_blocker(&self.0).is_some() {
            return Speech::NoModel;
        }
        let settings = self.0.backend().db().and_then(|db| db.get_settings());
        match settings {
            Ok(settings) if !whisper_server::keeps_chosen_model_loaded(&settings) => {
                Speech::WaitsForDictation
            }
            _ => Speech::Ready,
        }
    }

    fn now(&self) -> Now {
        let listening = self.0.listening();
        Now {
            status: listening.status(),
            shown: on_screen::join(listening.shown().as_ref(), &listening.calls()),
            calls: self
                .0
                .host()
                .records_calls()
                .then(|| listening.calls_state()),
        }
    }

    fn turn(&self, on: bool) -> Result<Turned, CommandError> {
        // Not kept: closing Scribe waits for whoever holds the engine.
        let engine = self.0.listening().engine().ok_or_else(|| {
            CommandError::new(
                "listening_not_open",
                "Listening isn't ready yet. Try again in a moment.",
            )
        })?;
        let turned = if on {
            engine.turn_on()
        } else {
            engine.turn_off().map(|()| Turned::Off)
        };
        turned.map_err(crate::pages::timeline::engine::failed)
    }

    fn room_test(&self) -> Result<Box<dyn Ear>, CommandError> {
        Ok(Box::new(self.0.listening().room_test()?))
    }

    fn finish_setup(&self, setup: Setup) -> Result<(), CommandError> {
        self.0.listening().finish_setup(&self.0, setup)
    }

    fn try_calls_again(&self) {
        self.0.listening().try_again(&self.0);
    }

    fn delete_everything(&self) -> Result<(), CommandError> {
        self.0.listening().delete_everything(&self.0)
    }

    fn open_drive_encryption(&self) -> Result<(), CommandError> {
        scribe_desktop::open::windows_settings(WindowsSettings::DriveEncryption).map_err(|error| {
            log::warn!("Windows Settings could not be opened: {error}");
            CommandError::new(
                "windows_settings",
                "Windows Settings couldn't be opened. Search for \"device encryption\" in the Start menu.",
            )
        })
    }
}
