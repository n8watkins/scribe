//! A fixture engine for the Listening page's proofs and tests: settings,
//! devices, status and room test kept in memory, never the real ones, and no
//! microphone. Every command it hears is written, one per line, to its
//! journal (`listening-calls.txt` in the data folder), so that a proof can
//! tell that a control reached the engine. What the room test "heard" is
//! never written there.

use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use scribe_core::{
    ambient::{
        pages::{About, audio::Time},
        shown::{Asked, CannotStart, Known, shown},
    },
    error::CommandError,
};

use super::ListeningController;
use super::engine::{
    Away, CallsState, Change, Ear, ListeningEngine, ListeningSettings, Mic, Now, Problem,
    RoomState, Setup, Silence, Speech, Status, Turned,
};
use crate::on_screen::join;
use crate::pages::microphone::fixtures::{devices, write_journal};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The fixture's scenes (`listening scene <name>` in a proof run):
///
/// - `new`: the setup was never done;
/// - `on`: set up and listening;
/// - `off`: set up and turned off;
/// - `muted`: listening, and the microphone is muted;
/// - `guest`: paused for a guest;
/// - `no-model`: listening without a speech model;
/// - `waits`: listening with a model that does not stay loaded;
/// - `unplugged`: a microphone of its own that is not connected;
/// - `failing`: the devices cannot be listed;
/// - `unreadable`: the stored settings cannot be read;
/// - `calls`: the setup was never done, and calls are asked about;
/// - `calls-cannot`: the same, and Scribe can't.
pub const SCENES: [&str; 12] = [
    "new",
    "on",
    "off",
    "muted",
    "guest",
    "no-model",
    "waits",
    "unplugged",
    "failing",
    "unreadable",
    "calls",
    "calls-cannot",
];

/// What the room test understands.
pub const HEARD: &str = "The kettle is on and the window is still open.";
/// The message of the `failing` scene's refusal.
pub const LIST_FAILURE: &str = "Scribe could not list the input devices.";
/// The message of the `unreadable` scene's refusal.
pub const READ_FAILURE: &str = "Scribe could not read its settings.";
/// What the engine says when it has no microphone or model for the room test.
pub const NO_MICROPHONE: &str = "No microphone is connected.";
pub const NO_MODEL: &str = "Scribe needs a speech model first.";

/// The states of the room test by name (`listening room <name>`).
pub fn room_named(name: &str) -> Option<RoomState> {
    Some(match name {
        "opening" => RoomState::Opening,
        "listening" => RoomState::Listening,
        "hearing" => RoomState::Hearing,
        "writing" => RoomState::Writing,
        "heard" => RoomState::Heard(HEARD.into()),
        "nothing" => RoomState::NothingHeard,
        "muted" => RoomState::Muted,
        "no-microphone" => RoomState::NoMicrophone(NO_MICROPHONE.into()),
        "no-model" => RoomState::NoModel(NO_MODEL.into()),
        "no-text" => RoomState::NoText,
        _ => return None,
    })
}

type Room = Arc<Mutex<(RoomState, f32)>>;

struct FixtureEar {
    room: Room,
    engine: Arc<Journal>,
}

impl Ear for FixtureEar {
    fn state(&self) -> RoomState {
        lock(&self.room).0.clone()
    }

    fn level(&self) -> f32 {
        lock(&self.room).1
    }
}

impl Drop for FixtureEar {
    fn drop(&mut self) {
        self.engine.write("room test ends");
    }
}

/// The commands heard.
struct Journal {
    calls: Mutex<Vec<String>>,
    file: Option<PathBuf>,
}

impl Journal {
    fn write(&self, call: &str) {
        log::info!("Fixture listening engine: {call}");
        write_journal(self.file.as_ref(), call);
        lock(&self.calls).push(call.to_string());
    }
}

struct State {
    settings: ListeningSettings,
    devices: Result<Vec<Mic>, String>,
    speech: Speech,
    /// Why calls can't be asked about.
    no_calls: Option<CannotStart>,
    status: Option<Status>,
    /// A guest is here: turning it on asks about them.
    guest: bool,
    /// That question waits.
    asked: bool,
    /// The next command fails with this message.
    fail_next: Option<String>,
    /// The stored settings cannot be read.
    unreadable: bool,
}

pub struct FixtureListening {
    state: Mutex<State>,
    room: Room,
    journal: Arc<Journal>,
    /// While set, a delete does not end.
    hold: Mutex<bool>,
    held: Condvar,
}

/// The engine's defaults with the key's own.
pub fn settings(set_up: bool) -> ListeningSettings {
    ListeningSettings {
        set_up,
        key: "Ctrl+Alt+L".into(),
        ..ListeningSettings::default()
    }
}

fn scene(name: &str) -> Option<State> {
    let listens = State {
        settings: settings(true),
        devices: Ok(devices()),
        speech: Speech::Ready,
        no_calls: None,
        status: Some(Status::Listening),
        guest: false,
        asked: false,
        fail_next: None,
        unreadable: false,
    };
    Some(match name {
        "new" => State {
            settings: settings(false),
            status: None,
            ..listens
        },
        "on" => listens,
        "off" => State {
            status: Some(Status::Paused { until: None }),
            ..listens
        },
        "muted" => State {
            status: Some(Status::Problem(Problem::NotHearing(Silence::Muted))),
            ..listens
        },
        "guest" => State {
            status: Some(Status::Away(Away::Guest)),
            guest: true,
            asked: true,
            ..listens
        },
        "no-model" => State {
            speech: Speech::NoModel,
            ..listens
        },
        "waits" => State {
            speech: Speech::WaitsForDictation,
            ..listens
        },
        "unplugged" => State {
            settings: ListeningSettings {
                mic_id: Some("gone".into()),
                ..settings(true)
            },
            ..listens
        },
        "failing" => State {
            devices: Err(LIST_FAILURE.into()),
            ..listens
        },
        "unreadable" => State {
            unreadable: true,
            ..listens
        },
        "calls" | "calls-cannot" => State {
            settings: ListeningSettings {
                asks_about_calls: true,
                ..settings(false)
            },
            no_calls: (name == "calls-cannot").then_some(CannotStart::MicrophoneList),
            status: None,
            ..listens
        },
        _ => return None,
    })
}

impl FixtureListening {
    /// In the `new` scene, with a room test that is still listening.
    pub fn new(journal: Option<PathBuf>) -> Self {
        Self {
            state: Mutex::new(scene("new").expect("it is one of the scenes")),
            room: Arc::new(Mutex::new((RoomState::Listening, 0.0))),
            journal: Arc::new(Journal {
                calls: Mutex::new(Vec::new()),
                file: journal,
            }),
            hold: Mutex::new(false),
            held: Condvar::new(),
        }
    }

    /// Sets a scene of [`SCENES`]; false for a name it does not know. The
    /// page shows it when it next reads.
    pub fn set_scene(&self, name: &str) -> bool {
        let Some(state) = scene(name) else {
            return false;
        };
        *lock(&self.state) = state;
        true
    }

    /// Where the room test is, also the next one.
    pub fn set_room(&self, state: RoomState, level: f32) {
        *lock(&self.room) = (state, level);
    }

    pub fn set_status(&self, status: Option<Status>) {
        let mut state = lock(&self.state);
        state.status = status;
        state.asked = false;
    }

    pub fn set_speech(&self, speech: Speech) {
        lock(&self.state).speech = speech;
    }

    pub fn set_key(&self, key: &str) {
        lock(&self.state).settings.key = key.into();
    }

    /// The next command fails with `message`.
    pub fn fail_next(&self, message: &str) {
        lock(&self.state).fail_next = Some(message.to_string());
    }

    /// A delete keeps running until this is turned off.
    pub fn hold_delete(&self, on: bool) {
        *lock(&self.hold) = on;
        self.held.notify_all();
    }

    pub fn stored(&self) -> ListeningSettings {
        lock(&self.state).settings.clone()
    }

    pub fn calls(&self) -> Vec<String> {
        lock(&self.journal.calls).clone()
    }

    fn hear(&self, call: &str) -> Result<(), CommandError> {
        self.journal.write(call);
        match lock(&self.state).fail_next.take() {
            Some(message) => Err(CommandError::new("fixture_failure", message)),
            None => Ok(()),
        }
    }
}

fn on_off(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

impl ListeningEngine for FixtureListening {
    fn settings(&self) -> Result<ListeningSettings, CommandError> {
        // Nor is this one: the page also reads when the window comes to the
        // front.
        self.journal.write("settings");
        let state = lock(&self.state);
        match state.unreadable {
            true => Err(CommandError::new("fixture_unreadable", READ_FAILURE)),
            false => Ok(state.settings.clone()),
        }
    }

    fn save(&self, change: &Change) -> Result<ListeningSettings, CommandError> {
        self.hear(&format!("set {}={}", change.key(), change.value()))?;
        let mut state = lock(&self.state);
        state.settings.apply(change);
        Ok(state.settings.clone())
    }

    fn microphones(&self) -> Result<Vec<Mic>, CommandError> {
        // Not among the calls that `fail_next` is for: it is made on a thread
        // of its own, so nobody could tell which of them failed.
        self.journal.write("microphones");
        lock(&self.state)
            .devices
            .clone()
            .map_err(|message| CommandError::new("microphone_unavailable_list", message))
    }

    fn speech(&self) -> Speech {
        lock(&self.state).speech
    }

    fn now(&self) -> Now {
        let state = lock(&self.state);
        let shown = state.status.map(|status| {
            let known = Known {
                status,
                asked: state.asked.then_some(Asked {
                    number: 1,
                    about: &About::Guest,
                    since: Time(0),
                }),
                just_over: None,
                apps: &["Discord".into()],
                since: None,
                asks_when_away: state.settings.asks_when_away,
            };
            shown(&known, |_| "3:30 PM".into())
        });
        Now {
            status: state.status,
            shown: join(shown.as_ref(), &Default::default()),
            calls: Some(match (state.settings.asks_about_calls, state.no_calls) {
                (true, Some(why)) => CallsState::CannotStart(why),
                (true, None) => CallsState::On,
                (false, _) => CallsState::Off,
            }),
        }
    }

    fn turn(&self, on: bool) -> Result<Turned, CommandError> {
        self.hear(&format!("turn {}", on_off(on)))?;
        let mut state = lock(&self.state);
        if on && state.guest {
            state.asked = true;
            return Ok(Turned::GuestCheck);
        }
        state.status = Some(match on {
            true => Status::Listening,
            false => Status::Paused { until: None },
        });
        Ok(if on { Turned::On } else { Turned::Off })
    }

    fn room_test(&self) -> Result<Box<dyn Ear>, CommandError> {
        self.hear("room test")?;
        Ok(Box::new(FixtureEar {
            room: self.room.clone(),
            engine: self.journal.clone(),
        }))
    }

    fn finish_setup(&self, setup: Setup) -> Result<(), CommandError> {
        let keep = setup
            .keep_days
            .map_or("forever".into(), |days| format!("{days} days"));
        self.hear(&format!(
            "finish setup agreed={} audio={} keep={keep}",
            setup.everyone_agrees,
            on_off(setup.saves_audio)
        ))?;
        let mut state = lock(&self.state);
        state.settings.set_up = true;
        state.settings.saves_audio = setup.saves_audio;
        state.settings.keep_days = setup.keep_days;
        state.status = Some(Status::Listening);
        Ok(())
    }

    fn try_calls_again(&self) {
        self.journal.write("try calls again");
        lock(&self.state).no_calls = None;
    }

    fn delete_everything(&self) -> Result<(), CommandError> {
        self.hear("delete everything")?;
        let mut hold = lock(&self.hold);
        while *hold {
            hold = self.held.wait(hold).unwrap_or_else(PoisonError::into_inner);
        }
        drop(hold);
        lock(&self.state).status = Some(Status::Off);
        self.journal.write("deleted everything");
        Ok(())
    }

    fn open_drive_encryption(&self) -> Result<(), CommandError> {
        self.hear("open drive encryption")
    }
}

/// A proof run's request for the page (`--frame-proof`, `listening …` lines
/// of `window::REQUEST_FILE`); false for one it does not know.
///
/// - `listening scene <name>`: one of [`SCENES`];
/// - `listening room <name> [level]`: where the room test is
///   ([`room_named`]) and how loud it is there, 0 to 1;
/// - `listening key [name]`: the key that turns it on and off, or none;
/// - `listening fail <message>`: the next command fails;
/// - `listening hold on|off`: a delete keeps running, or ends.
pub fn request(
    fixture: &FixtureListening,
    page: Option<&ListeningController>,
    words: &[&str],
) -> bool {
    match words {
        ["scene", name] => {
            if !fixture.set_scene(name) {
                return false;
            }
        }
        ["room", name, level @ ..] => {
            let Some(state) = room_named(name) else {
                return false;
            };
            let level = level.first().and_then(|level| level.parse().ok());
            fixture.set_room(state, level.unwrap_or(0.0));
            // The step looks for itself.
            return true;
        }
        ["key", name @ ..] => fixture.set_key(name.first().unwrap_or(&"")),
        ["fail", message @ ..] => {
            fixture.fail_next(&message.join(" "));
            // A read would take the failure.
            return true;
        }
        ["hold", on] => {
            fixture.hold_delete(*on == "on");
            return true;
        }
        _ => return false,
    }
    if let Some(page) = page {
        page.refresh();
    }
    true
}
