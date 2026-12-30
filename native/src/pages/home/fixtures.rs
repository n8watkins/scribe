//! A fixture engine for the Home page's proofs, pictures and tests: every
//! answer invented and kept in memory, never the real settings, history or
//! devices. The default scene is today's capture fixture
//! (`native/gallery/web/mock-ipc.js`) answer for answer, so the two pages can
//! be set side by side. A proof run (`--frame-proof`) gets it instead of the
//! real engine; every command it hears is written, one per line, to its
//! journal (`home-calls.txt` in the data folder). The journal never holds a
//! transcript's text.

use std::io::Write as _;
use std::path::PathBuf;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

use chrono::{NaiveDate, TimeZone, Utc};
use scribe_core::{
    app_state::AppStatus,
    error::CommandError,
    hotkeys::HotkeyAction,
    output::{ClipboardPreservation, OutputAction, OutputResult, OutputStatus},
    settings::{AppSettings, GpuAcceleration, OutputMode, PasteMethod},
    speech_engine::EngineStatus,
    stats::BasicStats,
    transcript::Transcript,
    usage_stats::DictatedDays,
};

use super::engine::{
    Dashboard, Fix, Gpu, HomeEngine, HotkeyHealth, Microphone, Model, Replacements,
};
use crate::demo_text::not_in_demo;
use crate::pages::stats::fixtures as stats_fixtures;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The scenes a proof or a picture can ask for (`home <scene>`).
pub const SCENES: [&str; 11] = [
    "default",
    "empty",
    "no-model",
    "first-run",
    "downloading",
    "other-model",
    "no-microphone",
    "fallback",
    "warnings",
    "dictating",
    "stats-off",
];

/// The invented last transcript (no one's dictation).
pub const LAST_TEXT: &str = "Can you take a look at the pull request when you get a chance? I think the retry logic in the sync worker is finally right, but I want a second pair of eyes on the backoff numbers.";

/// The invented words of a dictation in progress.
pub const LIVE_TEXT: &str = "Remember to water the ferns on the balcony and";

/// The invented last transcript: 38 words, 14.4 s of audio, made on
/// 2026-12-08 at 17:39 UTC.
pub fn last_transcript() -> Transcript {
    let words = LAST_TEXT.split_whitespace().count() as u32;
    Transcript {
        id: "t1".into(),
        text: LAST_TEXT.into(),
        created_at: Utc.with_ymd_and_hms(2026, 12, 8, 17, 39, 0).unwrap(),
        duration_ms: Some(words * 380),
        word_count: words,
        character_count: LAST_TEXT.chars().count() as u32,
        model_id: Some("small.en-q5_1".into()),
        language: Some("en".into()),
        output_mode: Some(OutputMode::AutoPaste),
        paste_method: Some(PasteMethod::ClipboardPaste),
        transcription_latency_ms: Some(280),
        audio_path: None,
        is_note: false,
        analysis: None,
        analysis_model: None,
        analysis_created_at: None,
        started_at: None,
        stopped_at: None,
        utc_offset_minutes: None,
        origin: None,
        saved_by: None,
    }
}

/// `mock-ipc.js`'s settings, as far as Home reads them.
pub fn settings() -> AppSettings {
    let mut s = AppSettings {
        selected_mic_id: None,
        selected_model_id: Some("small.en-q5_1".into()),
        output_mode: OutputMode::AutoPaste,
        paste_method: PasteMethod::ClipboardPaste,
        gpu_acceleration: GpuAcceleration::Auto,
        vocabulary_prompt: not_in_demo!(
            "Scribe, Tauri, whisper.cpp, Vulkan, n8builds, Appturnity",
            "Scribe, Tauri, whisper.cpp, Vulkan, n8builds",
        )
        .into(),
        incremental_transcription_enabled: true,
        notes_analysis_enabled: true,
        // Today's fixture has neither, so its cell says Off.
        keep_whisper_loaded: false,
        keep_parakeet_loaded: false,
        ..AppSettings::default()
    };
    let h = &mut s.hotkeys;
    h.hold_to_talk = "Ctrl+Win".into();
    h.toggle_dictation = "Backquote".into();
    h.paste_last_transcript = "Ctrl+Alt+V".into();
    h.open_dashboard = "Ctrl+Alt+F".into();
    h.discard_dictation = "Ctrl+Alt+X".into();
    h.transform_selection = "Ctrl+Alt+R".into();
    s
}

fn stats(empty: bool) -> BasicStats {
    if empty {
        BasicStats::default()
    } else {
        BasicStats {
            words_today: 412,
            dictations_today: 9,
            average_wpm: Some(148.0),
            average_transcription_latency_ms: Some(412.0),
            average_recording_duration_ms: Some(11800.0),
            most_used_model: Some("small.en-q5_1".into()),
            total_words_transcribed: 48213,
        }
    }
}

/// The Stats page's invented year, or nothing dictated yet.
fn days(empty: bool) -> DictatedDays {
    DictatedDays {
        on: true,
        totals: if empty {
            Vec::new()
        } else {
            stats_fixtures::year_of_days()
        },
    }
}

fn microphones() -> Vec<Microphone> {
    vec![
        Microphone {
            id: "default".into(),
            name: "Microphone (Realtek(R) Audio)".into(),
            is_default: true,
        },
        Microphone {
            id: "usb".into(),
            name: "Headset Microphone (HyperX Cloud II)".into(),
            is_default: false,
        },
    ]
}

fn models(downloaded: bool) -> Vec<Model> {
    let ids = ["small.en-q5_1", "base.en", "large-v3-turbo-q5_0"];
    [
        ("tiny.en", "Tiny English"),
        ("base.en", "Base English"),
        ("small.en-q5_1", "Small English Q5_1"),
        ("large-v3-turbo-q5_0", "Large v3 Turbo Q5_0 (Multilingual)"),
    ]
    .into_iter()
    .map(|(id, name)| {
        let dl = downloaded && ids.contains(&id);
        Model {
            id: id.into(),
            name: name.into(),
            selected: dl && id == "small.en-q5_1",
            downloaded: dl,
            downloading: false,
        }
    })
    .collect()
}

/// What the fixture holds; a scene sets it.
#[derive(Clone, Debug)]
pub struct State {
    pub status: AppStatus,
    pub settings: AppSettings,
    pub last: Option<Transcript>,
    pub stats: BasicStats,
    /// The words of each day, up to `today`; `None` fails their read alone.
    pub days: Option<DictatedDays>,
    pub today: NaiveDate,
    pub microphones: Vec<Microphone>,
    pub models: Vec<Model>,
    pub engine: Option<EngineStatus>,
    pub hotkeys: HotkeyHealth,
    pub replacements: Replacements,
    pub gpu: Gpu,
}

impl State {
    /// A scene by name, or `None`.
    pub fn scene(name: &str) -> Option<State> {
        let mut s = State {
            status: AppStatus::Idle,
            settings: settings(),
            last: Some(last_transcript()),
            stats: stats(false),
            days: Some(days(false)),
            today: stats_fixtures::today(),
            microphones: microphones(),
            models: models(true),
            engine: None,
            hotkeys: HotkeyHealth::default(),
            replacements: Replacements::default(),
            gpu: Gpu {
                available: true,
                name: Some("AMD Radeon RX 7800 XT".into()),
            },
        };
        match name {
            "default" => {}
            "empty" => {
                s.last = None;
                s.stats = stats(true);
                s.days = Some(days(true));
            }
            "no-model" => s.models = models(false),
            // A new install: no model, nothing dictated yet.
            "first-run" => {
                s.models = models(false);
                s.last = None;
                s.stats = stats(true);
                s.days = Some(days(true));
            }
            // The same with its first model on the way.
            "downloading" => {
                s.models = models(false);
                s.last = None;
                s.stats = stats(true);
                s.days = Some(days(true));
                for m in &mut s.models {
                    m.downloading = m.id == "small.en-q5_1";
                }
            }
            // The chosen model is gone; others are here.
            "other-model" => {
                for m in &mut s.models {
                    if m.id == "small.en-q5_1" {
                        m.selected = false;
                        m.downloaded = false;
                    }
                }
            }
            "no-microphone" => s.microphones.clear(),
            "fallback" => s.settings.selected_mic_id = Some("usb-old".into()),
            "warnings" => {
                s.settings.gpu_acceleration = GpuAcceleration::Off;
                s.settings.incremental_transcription_enabled = false;
                s.settings.vocabulary_prompt = "Scribe ".repeat(70);
                s.replacements = Replacements {
                    rows: 4,
                    skipped: 1,
                };
                s.hotkeys.failed = vec![HotkeyAction::ToggleDictation];
            }
            "dictating" => s.status = AppStatus::Recording,
            "stats-off" => s.settings.keep_usage_stats = false,
            // A copy started without `--hotkeys`: the engine reads every
            // binding as unregistered, which is no failure there.
            "hotkeys-off" => {
                s.hotkeys.failed = super::model::HOTKEY_ORDER.to_vec();
                s.hotkeys.off = true;
            }
            _ => return None,
        }
        Some(s)
    }
}

pub struct FixtureHome {
    state: Mutex<State>,
    /// The next such command fails with this message.
    fail_next: Mutex<Option<(String, String)>>,
    /// The next such command panics.
    panic_next: Mutex<Option<String>>,
    /// This command waits until [`FixtureHome::release`] (a held clipboard,
    /// a slow database).
    hold: Mutex<Option<String>>,
    released: Condvar,
    calls: Mutex<Vec<String>>,
    /// The journal file. The lock is held while a line is written, and a
    /// line is one `write_all`: lines from the page's threads never mix.
    journal: Mutex<Option<PathBuf>>,
}

impl FixtureHome {
    pub fn new(journal: Option<PathBuf>) -> Self {
        Self {
            state: Mutex::new(State::scene("default").expect("the default scene")),
            fail_next: Mutex::new(None),
            panic_next: Mutex::new(None),
            hold: Mutex::new(None),
            released: Condvar::new(),
            calls: Mutex::new(Vec::new()),
            journal: Mutex::new(journal),
        }
    }

    /// Sets a scene; false for an unknown name.
    pub fn set_scene(&self, name: &str) -> bool {
        match State::scene(name) {
            Some(state) => {
                *lock(&self.state) = state;
                true
            }
            None => false,
        }
    }

    pub fn state(&self) -> State {
        lock(&self.state).clone()
    }

    pub fn edit(&self, edit: impl FnOnce(&mut State)) {
        edit(&mut lock(&self.state));
    }

    /// The next command whose journal line starts with `call` fails with
    /// `message`.
    pub fn fail_next(&self, call: &str, message: &str) {
        *lock(&self.fail_next) = Some((call.to_string(), message.to_string()));
    }

    /// The next command whose journal line starts with `call` panics (a bug
    /// in the engine), to show the page contains it.
    pub fn panic_next(&self, call: &str) {
        *lock(&self.panic_next) = Some(call.to_string());
    }

    /// The command `call` (as the journal names it) waits until released.
    pub fn hold(&self, call: &str) {
        *lock(&self.hold) = Some(call.to_string());
    }

    pub fn release(&self) {
        *lock(&self.hold) = None;
        self.released.notify_all();
    }

    fn wait_if_held(&self, call: &str) {
        let mut held = lock(&self.hold);
        while held.as_deref() == Some(call) {
            held = self
                .released
                .wait(held)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    pub fn calls(&self) -> Vec<String> {
        lock(&self.calls).clone()
    }

    fn record(&self, call: &str) -> Result<(), CommandError> {
        log::info!("Fixture home engine: {call}");
        let journal = lock(&self.journal);
        if let Some(path) = journal.as_ref() {
            let line = format!("{call}\n");
            let written = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .and_then(|mut file| file.write_all(line.as_bytes()));
            if let Err(error) = written {
                log::warn!(
                    "The fixture home engine could not write {}: {error}",
                    path.display()
                );
            }
        }
        drop(journal);
        lock(&self.calls).push(call.to_string());
        self.wait_if_held(call);
        let panics = {
            let mut next = lock(&self.panic_next);
            match next.take() {
                Some(failing) if call.starts_with(failing.as_str()) => true,
                other => {
                    *next = other;
                    false
                }
            }
        };
        assert!(
            !panics,
            "{} {call}",
            not_in_demo!("the fixture home engine panics on", "the engine panics on")
        );
        let mut fail = lock(&self.fail_next);
        match fail.take() {
            Some((failing, message)) if call.starts_with(failing.as_str()) => {
                Err(CommandError::new("fixture_failure", message))
            }
            other => {
                *fail = other;
                Ok(())
            }
        }
    }

    fn output(&self, action: OutputAction, pasted: bool) -> Result<OutputResult, CommandError> {
        let state = self.state();
        let Some(last) = state.last else {
            return Err(CommandError::new(
                "no_last_transcript",
                "There is no last transcript yet.",
            ));
        };
        Ok(OutputResult {
            transcript_id: last.id,
            action,
            status: OutputStatus::Completed,
            output_mode: state.settings.output_mode,
            paste_method: pasted.then_some(PasteMethod::ClipboardPaste),
            copied: !pasted,
            pasted,
            clipboard_restored: pasted.then_some(true),
            clipboard_preservation: if pasted {
                ClipboardPreservation::RestoredAfterPaste
            } else {
                ClipboardPreservation::ReplacedWithTranscript
            },
            clipboard_restore_error: None,
            message: if pasted {
                "Inserted.".into()
            } else {
                "Copied to clipboard.".into()
            },
        })
    }
}

impl HomeEngine for FixtureHome {
    fn dashboard(&self) -> Result<Dashboard, CommandError> {
        self.record("dashboard")?;
        let s = self.state();
        let on = s.settings.keep_usage_stats;
        Ok(Dashboard {
            status: s.status,
            settings: s.settings,
            last: s.last,
            stats: s.stats,
            days: s.days.map(|days| DictatedDays { on, ..days }),
            today: s.today,
        })
    }

    fn microphones(&self) -> Result<Vec<Microphone>, CommandError> {
        self.record("microphones")?;
        Ok(self.state().microphones)
    }

    fn models(&self) -> Result<Vec<Model>, CommandError> {
        self.record("models")?;
        Ok(self.state().models)
    }

    fn engine_status(&self) -> Result<EngineStatus, CommandError> {
        self.record("engine-status")?;
        // Today's capture fixture answers nothing here.
        self.state()
            .engine
            .ok_or_else(|| CommandError::new("fixture_none", "No engine status in this scene."))
    }

    fn hotkeys(&self) -> Result<HotkeyHealth, CommandError> {
        self.record("hotkeys")?;
        Ok(self.state().hotkeys)
    }

    fn replacements(&self) -> Result<Replacements, CommandError> {
        self.record("replacements")?;
        Ok(self.state().replacements)
    }

    fn gpu(&self) -> Result<Gpu, CommandError> {
        self.record("gpu")?;
        Ok(self.state().gpu)
    }

    fn paste_last(&self) -> Result<OutputResult, CommandError> {
        self.record("paste-last")?;
        self.output(OutputAction::Paste, true)
    }

    fn copy_last(&self) -> Result<OutputResult, CommandError> {
        self.record("copy-last")?;
        self.output(OutputAction::CopyClipboard, false)
    }

    fn clear_last(&self) -> Result<(), CommandError> {
        self.record("clear-last")?;
        lock(&self.state).last = None;
        Ok(())
    }

    fn fix(&self, fix: &Fix) -> Result<AppSettings, CommandError> {
        // The setting's name only: a microphone's id is no one's business.
        self.record(&format!("set {}", fix.describe()))?;
        let mut state = lock(&self.state);
        fix.apply(&mut state.settings);
        Ok(state.settings.clone())
    }
}
