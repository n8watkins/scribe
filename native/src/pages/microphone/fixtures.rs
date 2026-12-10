//! A fixture engine for the Microphone page's proofs and tests: settings and
//! input devices kept in memory, never the real ones, and no microphone: a
//! "test clip" is a quiet tone made here. A proof run (`--frame-proof`)
//! gets it instead of the real engine, and History's fixture player
//! (`pages::history::fixtures::FixturePlayer`) instead of the sound device;
//! every command they hear is written, one per line, to their journal
//! (`microphone-calls.txt` in the data folder), so a proof can tell that a
//! control reached the engine.
//!
//! The devices are the ones today's frontend is fed in the comparisons
//! (`native/gallery/web/mock-ipc.js`), so both pages show the same names.

use std::io::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use scribe_core::{
    app_state::{AppStateSnapshot, AppStatus},
    audio::AudioLevelEvent,
    error::CommandError,
    events::CoreEvent,
};

use super::MicrophoneController;
use super::engine::{Change, Mic, MicSettings, MicrophoneEngine};
use crate::pages::history::player::{Clip, ClipPlayer, tone_wav};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The two devices: Windows' "Microphone (Realtek(R) Audio)", the default,
/// and a headset.
pub fn devices() -> Vec<Mic> {
    vec![
        Mic {
            id: "default".into(),
            name: "Microphone (Realtek(R) Audio)".into(),
            is_default: true,
            is_available: true,
        },
        Mic {
            id: "usb".into(),
            name: "Headset Microphone (HyperX Cloud II)".into(),
            is_default: false,
            is_available: true,
        },
    ]
}

/// The fixture's scenes (`microphone <scene>` in a proof run):
///
/// - `ready`: the two devices, the default one used;
/// - `headset`: the headset saved and connected;
/// - `fallback`: a saved device that is not connected;
/// - `none`: no input device at all;
/// - `failing`: the devices cannot be listed.
pub const SCENES: [&str; 5] = ["ready", "headset", "fallback", "none", "failing"];

/// The message of the `failing` scene's refusal.
pub const LIST_FAILURE: &str = "Scribe could not list the input devices.";

/// Fixed settings, the same on every system: the engine's defaults, which
/// are the ones today's frontend is fed in the comparisons too.
pub fn settings() -> MicSettings {
    MicSettings::default()
}

/// A clip player that plays nothing: it writes what it is asked to the
/// journal and says the clip ended after the clip's length, or never while
/// it holds (the pictures of "Playing...").
pub struct FixtureClipPlayer {
    journal: Option<PathBuf>,
    hold: AtomicBool,
    calls: Mutex<Vec<String>>,
    token: Arc<AtomicU64>,
}

impl FixtureClipPlayer {
    pub fn new(journal: Option<PathBuf>) -> Self {
        Self {
            journal,
            hold: AtomicBool::new(false),
            calls: Mutex::new(Vec::new()),
            token: Arc::default(),
        }
    }

    pub fn set_hold(&self, hold: bool) {
        self.hold.store(hold, Ordering::SeqCst);
    }

    pub fn calls(&self) -> Vec<String> {
        lock(&self.calls).clone()
    }
}

impl ClipPlayer for FixtureClipPlayer {
    fn play(&self, wav: Vec<u8>, finished: Box<dyn FnOnce() + Send>) -> Result<(), String> {
        let clip = Clip::decode(&wav)?;
        let length = clip.duration();
        let call = format!("play {:.1}", length.as_secs_f32());
        write_journal(self.journal.as_ref(), &call);
        lock(&self.calls).push(call);
        let token = self.token.fetch_add(1, Ordering::SeqCst) + 1;
        if !self.hold.load(Ordering::SeqCst) {
            let current = self.token.clone();
            std::thread::spawn(move || {
                std::thread::sleep(length.max(Duration::from_millis(10)));
                if current.load(Ordering::SeqCst) == token {
                    finished();
                }
            });
        }
        Ok(())
    }

    fn stop(&self) {
        self.token.fetch_add(1, Ordering::SeqCst);
        write_journal(self.journal.as_ref(), "stop");
        lock(&self.calls).push("stop".into());
    }
}

/// One line, whole: the device list and a save are heard on two threads at
/// once, and `writeln!` on a file writes the text and the line break
/// separately, so two calls ran together on one line ("settingsmicrophones")
/// and the proof never saw either. The line goes in one write, one at a time.
pub(crate) fn write_journal(journal: Option<&PathBuf>, call: &str) {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    if let Some(path) = journal {
        let _turn = lock(&ONE_AT_A_TIME);
        let line = format!("{call}\n");
        let written = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .and_then(|mut file| file.write_all(line.as_bytes()));
        if let Err(error) = written {
            log::warn!(
                "The fixture microphone engine could not write {}: {error}",
                path.display()
            );
        }
    }
}

/// A proof run's request for the page (`--frame-proof`, `microphone…`
/// lines of `window::REQUEST_FILE`); false for one it does not know.
///
/// - `microphone <scene>`: a scene of [`SCENES`] (the page shows it when it
///   next reads the settings and the devices: opening, Refresh);
/// - `microphone-fail <message>`: the next command fails;
/// - `microphone-record-fail <code> <message>`: the next test clip fails;
/// - `microphone-hold on|off`: test clips keep recording, or end;
/// - `microphone-player hold|run`: the clip "plays" until stopped, or for
///   its length;
/// - `microphone-level <0 to 1>`: the engine's level event, as a
///   recording sends it; `microphone-rest`: the dictation state left
///   Recording.
pub fn request(
    engine: Option<&Arc<FixtureMicrophone>>,
    page: Option<&MicrophoneController>,
    verb: &str,
    words: &[&str],
) -> bool {
    let Some(engine) = engine else {
        return false;
    };
    match (verb, words) {
        ("microphone", [scene]) => return engine.set_scene(scene),
        ("microphone-fail", words) => engine.fail_next(&words.join(" ")),
        ("microphone-record-fail", [code, words @ ..]) => {
            engine.fail_record(code, &words.join(" "))
        }
        ("microphone-hold", [on]) => {
            if *on == "on" {
                engine.hold();
            } else {
                engine.release();
            }
        }
        ("microphone-player", [mode]) => engine.player().set_hold(*mode == "hold"),
        ("microphone-level", [level]) => {
            let Ok(level) = level.parse::<f32>() else {
                return false;
            };
            if let Some(page) = page {
                page.on_event(&CoreEvent::AudioLevel(AudioLevelEvent {
                    session_id: "fixture".into(),
                    level,
                    peak: level,
                    rms: level * crate::wave::RMS_CEILING,
                }));
            }
        }
        ("microphone-rest", []) => {
            if let Some(page) = page {
                page.on_event(&CoreEvent::AppState(AppStateSnapshot {
                    status: AppStatus::Idle,
                    error: None,
                    updated_at: chrono::Utc::now(),
                }));
            }
        }
        _ => return false,
    }
    true
}

pub struct FixtureMicrophone {
    player: Arc<FixtureClipPlayer>,
    settings: Mutex<MicSettings>,
    devices: Mutex<Result<Vec<Mic>, String>>,
    /// The next command fails with this message.
    fail_next: Mutex<Option<String>>,
    /// The next test clip fails with this code and message.
    record_fails: Mutex<Option<(String, String)>>,
    /// While set, a test clip keeps recording (`release` ends it).
    hold: Mutex<bool>,
    held: Condvar,
    /// How long a test clip takes, at most the length asked for.
    record_ms: Mutex<u64>,
    /// How long reading the settings takes (tests: a save queued behind it).
    read_ms: Mutex<u64>,
    /// While set, listing the devices does not answer (a hung driver;
    /// `release_list` ends it).
    list_hold: Mutex<bool>,
    list_held: Condvar,
    has_clip: Mutex<bool>,
    calls: Mutex<Vec<String>>,
    journal: Option<PathBuf>,
}

impl FixtureMicrophone {
    pub fn new(journal: Option<PathBuf>) -> Self {
        Self {
            player: Arc::new(FixtureClipPlayer::new(journal.clone())),
            settings: Mutex::new(settings()),
            devices: Mutex::new(Ok(devices())),
            fail_next: Mutex::new(None),
            record_fails: Mutex::new(None),
            hold: Mutex::new(false),
            held: Condvar::new(),
            record_ms: Mutex::new(u64::MAX),
            read_ms: Mutex::new(0),
            list_hold: Mutex::new(false),
            list_held: Condvar::new(),
            has_clip: Mutex::new(false),
            calls: Mutex::new(Vec::new()),
            journal,
        }
    }

    /// The player that goes with it.
    pub fn player(&self) -> Arc<FixtureClipPlayer> {
        self.player.clone()
    }

    /// Sets a scene of [`SCENES`], the settings back to [`settings`]; false
    /// for a name it does not know.
    pub fn set_scene(&self, scene: &str) -> bool {
        let (devices, selected) = match scene {
            "ready" => (Ok(devices()), None),
            "headset" => (Ok(devices()), Some("usb".to_string())),
            "fallback" => (Ok(devices()), Some("gone".to_string())),
            "none" => (Ok(Vec::new()), None),
            "failing" => (Err(LIST_FAILURE.to_string()), None),
            _ => return false,
        };
        *lock(&self.devices) = devices;
        *lock(&self.settings) = MicSettings {
            selected_mic_id: selected,
            ..settings()
        };
        true
    }

    /// The devices the next list gives (a device plugged in, pulled or
    /// listed in another order).
    pub fn set_devices(&self, devices: Vec<Mic>) {
        *lock(&self.devices) = Ok(devices);
    }

    pub fn set_settings(&self, settings: MicSettings) {
        *lock(&self.settings) = settings;
    }

    pub fn stored(&self) -> MicSettings {
        lock(&self.settings).clone()
    }

    /// The next command fails with `message`.
    pub fn fail_next(&self, message: &str) {
        *lock(&self.fail_next) = Some(message.to_string());
    }

    /// The next test clip fails with `code` (a microphone-off code, or
    /// another) and `message`.
    pub fn fail_record(&self, code: &str, message: &str) {
        *lock(&self.record_fails) = Some((code.to_string(), message.to_string()));
    }

    /// Test clips keep recording until [`Self::release`].
    pub fn hold(&self) {
        *lock(&self.hold) = true;
    }

    pub fn release(&self) {
        *lock(&self.hold) = false;
        self.held.notify_all();
    }

    /// A test clip takes `ms` (tests: a few; the default is the length
    /// asked for).
    pub fn set_record_ms(&self, ms: u64) {
        *lock(&self.record_ms) = ms;
    }

    /// Reading the settings takes `ms`.
    pub fn set_read_ms(&self, ms: u64) {
        *lock(&self.read_ms) = ms;
    }

    /// Listing the devices hangs until [`Self::release_list`].
    pub fn hold_list(&self) {
        *lock(&self.list_hold) = true;
    }

    pub fn release_list(&self) {
        *lock(&self.list_hold) = false;
        self.list_held.notify_all();
    }

    pub fn calls(&self) -> Vec<String> {
        lock(&self.calls).clone()
    }

    fn record(&self, call: String) -> Result<(), CommandError> {
        log::info!("Fixture microphone engine: {call}");
        write_journal(self.journal.as_ref(), &call);
        lock(&self.calls).push(call);
        match lock(&self.fail_next).take() {
            Some(message) => Err(CommandError::new("fixture_failure", message)),
            None => Ok(()),
        }
    }
}

impl MicrophoneEngine for FixtureMicrophone {
    fn settings(&self) -> Result<MicSettings, CommandError> {
        self.record("settings".into())?;
        let wait = *lock(&self.read_ms);
        std::thread::sleep(Duration::from_millis(wait));
        Ok(self.stored())
    }

    fn save(&self, change: &Change) -> Result<MicSettings, CommandError> {
        self.record(change.describe())?;
        let mut settings = lock(&self.settings);
        settings.apply(change);
        Ok(settings.clone())
    }

    fn microphones(&self) -> Result<Vec<Mic>, CommandError> {
        self.record("microphones".into())?;
        let mut hold = lock(&self.list_hold);
        while *hold {
            hold = self
                .list_held
                .wait(hold)
                .unwrap_or_else(PoisonError::into_inner);
        }
        drop(hold);
        lock(&self.devices)
            .clone()
            .map_err(|message| CommandError::new("microphone_unavailable_list", message))
    }

    fn record_test(&self, ms: u64) -> Result<(), CommandError> {
        self.record(format!("record {ms}"))?;
        let wait = Duration::from_millis(ms.min(*lock(&self.record_ms)));
        std::thread::sleep(wait);
        let mut hold = lock(&self.hold);
        while *hold {
            hold = self.held.wait(hold).unwrap_or_else(PoisonError::into_inner);
        }
        drop(hold);
        if let Some((code, message)) = lock(&self.record_fails).take() {
            return Err(CommandError::new(code, message));
        }
        *lock(&self.has_clip) = true;
        Ok(())
    }

    fn test_clip(&self) -> Result<Vec<u8>, CommandError> {
        self.record("clip".into())?;
        if !*lock(&self.has_clip) {
            return Err(CommandError::new(
                "no_test_clip",
                "No test clip is available yet. Record a test clip first.",
            ));
        }
        Ok(tone_wav(1.6))
    }
}
