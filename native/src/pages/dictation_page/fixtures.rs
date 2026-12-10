//! A fixture engine for the Dictation page's proofs and tests: settings
//! kept in memory, never the real ones. A proof run (`--frame-proof`) gets
//! it instead of the real engine; every command it hears is written, one per
//! line, to its journal (`dictation-page-calls.txt` in the data folder), so
//! a proof can tell that a control reached the engine.

use std::io::Write as _;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use scribe_core::error::CommandError;
use serde_json::{Map, Value};

use super::engine::{DictationEngine, DictationSettings};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct FixtureDictation {
    settings: Mutex<DictationSettings>,
    /// The next command fails with this message (a proof of the error line).
    fail_next: Mutex<Option<String>>,
    calls: Mutex<Vec<String>>,
    journal: Option<PathBuf>,
}

/// One saved field as the journal writes it: `outputMode=copy_clipboard`.
fn field(key: &str, value: &Value) -> String {
    match value {
        Value::String(s) => format!("{key}={s}"),
        other => format!("{key}={other}"),
    }
}

/// The page's pictured states, by name, as settings a person reaches them
/// with (the proof's `dictation-page <scene>` request, the golden pictures
/// and today's capture, `gallery/web/dictation_page-scenes.mjs`):
/// `default` (Insert at cursor, pasting with the clipboard put back),
/// `keep` (pasting and leaving it on the clipboard), `type` (typing it
/// out), `copy` (Copy only), `save` (Save only) and `pill-off` (the pill
/// hidden, with the note under its style).
pub const SCENES: [&str; 6] = ["default", "keep", "type", "copy", "save", "pill-off"];

pub fn scene(name: &str) -> Option<DictationSettings> {
    use super::engine::{After, Change, Method};
    let base = DictationSettings::default();
    let change = match name {
        "default" => return Some(base),
        "keep" => Change::Method(Method::PasteKeep),
        "type" => Change::Method(Method::Type),
        "copy" => Change::After(After::Copy),
        "save" => Change::After(After::Save),
        "pill-off" => Change::ShowPill(false),
        _ => return None,
    };
    Some(base.with(&change))
}

impl FixtureDictation {
    /// The engine's defaults, the same on every system: Insert at cursor,
    /// pasting with the clipboard put back, the pill shown as the waveform
    /// and text, and Ctrl+Alt+V to paste the last one.
    pub fn new(journal: Option<PathBuf>) -> Self {
        Self {
            settings: Mutex::new(DictationSettings::default()),
            fail_next: Mutex::new(None),
            calls: Mutex::new(Vec::new()),
            journal,
        }
    }

    pub fn set_settings(&self, settings: DictationSettings) {
        *lock(&self.settings) = settings;
    }

    pub fn stored(&self) -> DictationSettings {
        lock(&self.settings).clone()
    }

    /// The next command fails with `message`.
    pub fn fail_next(&self, message: &str) {
        *lock(&self.fail_next) = Some(message.to_string());
    }

    pub fn calls(&self) -> Vec<String> {
        lock(&self.calls).clone()
    }

    fn record(&self, call: String) -> Result<(), CommandError> {
        log::info!("Fixture dictation page engine: {call}");
        if let Some(path) = &self.journal {
            let written = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .and_then(|mut file| writeln!(file, "{call}"));
            if let Err(error) = written {
                log::warn!(
                    "The fixture dictation page engine could not write {}: {error}",
                    path.display()
                );
            }
        }
        lock(&self.calls).push(call);
        match lock(&self.fail_next).take() {
            Some(message) => Err(CommandError::new("fixture_failure", message)),
            None => Ok(()),
        }
    }
}

impl DictationEngine for FixtureDictation {
    fn settings(&self) -> Result<DictationSettings, CommandError> {
        self.record("settings".into())?;
        Ok(self.stored())
    }

    fn save(&self, patch: &Map<String, Value>) -> Result<DictationSettings, CommandError> {
        // Sorted, so a call reads the same whatever order the map keeps.
        let mut fields: Vec<String> = patch.iter().map(|(k, v)| field(k, v)).collect();
        fields.sort();
        self.record(format!("set {}", fields.join(" ")))?;
        let mut settings = lock(&self.settings);
        *settings = settings.patched(patch)?;
        Ok(settings.clone())
    }
}
