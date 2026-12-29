//! What the Words page asks of the engine: the settings its three cards
//! show and save (`get_settings`, `patch_settings` through
//! `actions.updateSettings` in `app/src/App.tsx`), the replacements file
//! (`get_replacements`, `add_replacements`, `remove_replacement`,
//! `open_replacements_file` in `app/src-tauri/src/commands/data.rs`), the
//! format guide's link (`open_release_page`), and what today's page does in
//! the web view itself: the clipboard (Copy all) and the file picker
//! (Import file); and what assistants suggest
//! (`scribe_core::assistants::suggestions`). [`CoreWords`] is the real
//! engine, each call the body of the command it stands for; a proof run gets
//! the fixture engine (`fixtures::FixtureWords`) and the tests their own.

#[cfg(not(target_arch = "wasm32"))]
use scribe_core::assistants::suggestions;
use scribe_core::{
    core::Core,
    error::CommandError,
    models::PARAKEET_V3_ID,
    replacements_file::{self, AddReport, ReplacementsInfo},
    settings::AppSettings,
    text_replace::TextReplacement,
};

/// The format guide's "Full guide" link (`GUIDE_URL` in Replacements.tsx).
pub const GUIDE_URL: &str = "https://github.com/n8watkins/scribe/blob/main/docs/REPLACEMENTS.md";

/// The lowest and highest pause the filler removal takes, in milliseconds
/// (the field's `min` and `max`; the engine refuses others).
pub const PAUSE_MIN_MS: u32 = 100;
pub const PAUSE_MAX_MS: u32 = 1500;

/// The settings the page shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WordsSettings {
    /// Custom words (`vocabularyPrompt`).
    pub vocabulary: String,
    /// Remove filler words (`fillerSuppressionEnabled`).
    pub filler_on: bool,
    /// Filler words (`fillerWords`).
    pub filler_words: Vec<String>,
    /// Pause before removing, in ms (`fillerPauseThresholdMs`).
    pub pause_ms: u32,
    /// The speech model in use is Parakeet, which reads no custom words
    /// (`isParakeetModel(settings.selectedModelId)`).
    pub parakeet: bool,
}

impl WordsSettings {
    pub fn from_settings(settings: &AppSettings) -> Self {
        Self {
            vocabulary: settings.vocabulary_prompt.clone(),
            filler_on: settings.filler_suppression_enabled,
            filler_words: settings.filler_words.clone(),
            pause_ms: settings.filler_pause_threshold_ms,
            parakeet: settings.selected_model_id.as_deref() == Some(PARAKEET_V3_ID),
        }
    }

    /// The settings after `patch`, as the engine stores them.
    pub fn with(&self, patch: &Patch) -> Self {
        let mut next = self.clone();
        match patch {
            Patch::Vocabulary(text) => next.vocabulary = text.clone(),
            Patch::FillerOn(on) => next.filler_on = *on,
            Patch::FillerWords(words) => next.filler_words = words.clone(),
            Patch::Pause(ms) => next.pause_ms = *ms,
        }
        next
    }
}

impl Default for WordsSettings {
    fn default() -> Self {
        Self::from_settings(&AppSettings::default())
    }
}

/// One setting the page saves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Patch {
    Vocabulary(String),
    FillerOn(bool),
    FillerWords(Vec<String>),
    Pause(u32),
}

impl Patch {
    /// The setting's camelCase name, as the frontend patches it.
    pub fn key(&self) -> &'static str {
        match self {
            Patch::Vocabulary(_) => "vocabularyPrompt",
            Patch::FillerOn(_) => "fillerSuppressionEnabled",
            Patch::FillerWords(_) => "fillerWords",
            Patch::Pause(_) => "fillerPauseThresholdMs",
        }
    }

    pub fn value(&self) -> serde_json::Value {
        match self {
            Patch::Vocabulary(text) => text.as_str().into(),
            Patch::FillerOn(on) => (*on).into(),
            Patch::FillerWords(words) => words.clone().into(),
            Patch::Pause(ms) => (*ms).into(),
        }
    }

    /// How a proof's journal writes it.
    pub fn journal(&self) -> String {
        format!("set {}={}", self.key(), self.value())
    }
}

/// What assistants suggest and what the user decided
/// (`scribe_core::assistants::suggestions::Review`), as far as the page
/// shows it. Types of the page's own, because the web demo builds the page
/// without that part of the engine.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Review {
    /// Newest first.
    pub waiting: Vec<Waiting>,
    /// The last 30 days, newest first.
    pub decided: Vec<Decided>,
}

/// One suggestion that waits for the user.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Waiting {
    pub id: String,
    pub heard: String,
    pub written: String,
    /// The assistant's name.
    pub from: String,
    /// Why, in the assistant's own words.
    pub reason: Option<String>,
    /// The sentences of the engine's warnings.
    pub warnings: Vec<String>,
    /// Whether the replay's count says something: not for a pair that
    /// changes a rule (the old rule already changed those dictations, so it
    /// is about 0), and not when a warning gives the same count.
    pub count: bool,
    /// Dictations it would have changed, of the last so many.
    pub changed: u32,
    pub of: u32,
    /// Before and after, the newest few.
    pub examples: Vec<(String, String)>,
}

/// One suggestion the user decided.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decided {
    pub id: String,
    pub heard: String,
    pub written: String,
    /// The assistant's name; `None` for the user's own fix.
    pub from: Option<String>,
    pub decision: Decision,
    /// Whether replacements.txt has it now.
    pub is_rule: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Approved,
    TurnedDown,
    /// Approved, and off since the user put its words back twice.
    Off,
}

/// What approving did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Approved {
    /// How many became a rule.
    pub added: u32,
    pub info: ReplacementsInfo,
}

#[cfg(not(target_arch = "wasm32"))]
impl From<suggestions::Review> for Review {
    fn from(review: suggestions::Review) -> Self {
        Self {
            waiting: review.waiting.into_iter().map(Waiting::from).collect(),
            decided: review.decided.into_iter().map(Decided::from).collect(),
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl From<suggestions::Waiting> for Waiting {
    fn from(waiting: suggestions::Waiting) -> Self {
        use suggestions::Warning;
        let suggestions::Waiting {
            suggestion,
            preview,
        } = waiting;
        Self {
            id: suggestion.id,
            heard: suggestion.heard,
            written: suggestion.written,
            // Only assistants' suggestions wait: the user's own fix is a
            // rule at once.
            from: assistant(suggestion.source).unwrap_or_default(),
            reason: suggestion.reason,
            count: !preview.warnings.iter().any(|warning| {
                matches!(
                    warning,
                    Warning::ChangesRule { .. } | Warning::ManyEntries { .. }
                )
            }),
            warnings: preview.warnings.iter().map(Warning::text).collect(),
            changed: preview.replay.changed,
            of: preview.replay.of,
            examples: preview
                .replay
                .examples
                .into_iter()
                .map(|example| (example.before, example.after))
                .collect(),
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl From<suggestions::Decided> for Decided {
    fn from(decided: suggestions::Decided) -> Self {
        use suggestions::SuggestionState;
        let suggestion = decided.suggestion;
        Self {
            id: suggestion.id,
            heard: suggestion.heard,
            written: suggestion.written,
            from: assistant(suggestion.source),
            decision: match suggestion.state {
                SuggestionState::Approved => Decision::Approved,
                SuggestionState::Off => Decision::Off,
                // The engine lists no waiting one here.
                SuggestionState::TurnedDown | SuggestionState::Waiting => Decision::TurnedDown,
            },
            is_rule: decided.is_rule,
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn assistant(source: suggestions::SuggestionSource) -> Option<String> {
    match source {
        suggestions::SuggestionSource::Assistant { name, .. } => Some(name),
        suggestions::SuggestionSource::You => None,
    }
}

/// The engine's commands behind the page. Every call blocks; the page runs
/// them on a thread of its own (`WordsController`).
pub trait WordsEngine: Send + Sync + 'static {
    /// `get_settings`.
    fn settings(&self) -> Result<WordsSettings, CommandError>;
    /// `patch_settings` with the one field: the stored settings after it.
    fn patch(&self, patch: &Patch) -> Result<WordsSettings, CommandError>;
    /// `get_replacements`.
    fn replacements(&self) -> Result<ReplacementsInfo, CommandError>;
    /// `add_replacements`.
    fn add(&self, rows: &[TextReplacement]) -> Result<AddReport, CommandError>;
    /// `remove_replacement`.
    fn remove(&self, row: &TextReplacement) -> Result<ReplacementsInfo, CommandError>;
    /// `open_replacements_file`: the file in the default text editor,
    /// through the engine's opener.
    fn open_file(&self) -> Result<(), CommandError>;
    /// `open_release_page` with the format guide's address.
    fn open_guide(&self) -> Result<(), CommandError>;
    /// Copy all (`navigator.clipboard.writeText` today): an ordinary
    /// clipboard write.
    fn copy_text(&self, text: &str) -> Result<(), CommandError>;
    /// Import file (`<input type="file" accept=".txt,.csv,.md,text/plain">`
    /// today): the text of the file the user picked, or `None` when the
    /// picker was canceled. `parent` is the main window's handle, which the
    /// picker is owned by.
    fn pick_list_file(&self, parent: Option<isize>) -> Result<Option<String>, CommandError>;
    /// What assistants suggest and what was decided (`suggestions::list`).
    fn review(&self) -> Result<Review, CommandError>;
    /// Makes rules of these suggestions; also turns one back on that is off
    /// (`suggestions::approve`). After an error those before it are rules.
    fn approve(&self, ids: &[String]) -> Result<Approved, CommandError>;
    /// Turns these down (`suggestions::turn_down`).
    fn turn_down(&self, ids: &[String]) -> Result<(), CommandError>;
}

/// The real engine's answers.
pub struct CoreWords(pub Core);

// Not in the web demo (`native/web-demo`), which has no engine.
#[cfg(not(target_arch = "wasm32"))]
impl WordsEngine for CoreWords {
    fn settings(&self) -> Result<WordsSettings, CommandError> {
        let settings = self.0.backend().db()?.get_settings()?;
        Ok(WordsSettings::from_settings(&settings))
    }

    fn patch(&self, patch: &Patch) -> Result<WordsSettings, CommandError> {
        let mut map = serde_json::Map::new();
        map.insert(patch.key().to_string(), patch.value());
        let stored = scribe_core::settings_store::patch_settings_now(&self.0, &map)?;
        Ok(WordsSettings::from_settings(&stored))
    }

    fn replacements(&self) -> Result<ReplacementsInfo, CommandError> {
        // A file that could not be read is said on the page, which keeps the
        // rows it shows; the engine keeps using the last list it read.
        let info = self.0.replacements().current();
        self.0.replacements().problem().map_or(Ok(info), Err)
    }

    fn add(&self, rows: &[TextReplacement]) -> Result<AddReport, CommandError> {
        let report = self
            .0
            .replacements()
            .add(rows)
            .map_err(replacements_file::replacements_error)?;
        replacements_file::notify_backup(&self.0);
        Ok(report)
    }

    fn remove(&self, row: &TextReplacement) -> Result<ReplacementsInfo, CommandError> {
        let info = self
            .0
            .replacements()
            .remove(row)
            .map_err(replacements_file::replacements_error)?;
        replacements_file::notify_backup(&self.0);
        Ok(info)
    }

    fn open_file(&self) -> Result<(), CommandError> {
        replacements_file::open_replacements_file(&self.0)
    }

    fn open_guide(&self) -> Result<(), CommandError> {
        self.0
            .host()
            .open_url(GUIDE_URL)
            .map_err(|error| CommandError::new("open_url_failed", error))
    }

    fn copy_text(&self, text: &str) -> Result<(), CommandError> {
        let failed = |error: arboard::Error| {
            CommandError::new(
                "clipboard_write_failed",
                format!("Could not write the clipboard. {error}"),
            )
        };
        arboard::Clipboard::new()
            .map_err(failed)?
            .set_text(text.to_string())
            .map_err(failed)
    }

    fn pick_list_file(&self, parent: Option<isize>) -> Result<Option<String>, CommandError> {
        pick_list_file(parent)
    }

    fn review(&self) -> Result<Review, CommandError> {
        suggestions::list(&self.0, chrono::Utc::now()).map(Review::from)
    }

    fn approve(&self, ids: &[String]) -> Result<Approved, CommandError> {
        let approval = suggestions::approve(&self.0, ids, chrono::Utc::now())?;
        Ok(Approved {
            added: approval.added,
            info: approval.rules,
        })
    }

    fn turn_down(&self, ids: &[String]) -> Result<(), CommandError> {
        suggestions::turn_down(&self.0, ids, chrono::Utc::now())
    }
}

/// The system's file picker for a list of replacements, as today's file
/// input offers it (`.txt`, `.csv`, `.md`), owned by the main window, and
/// the file's text (a byte order mark dropped, as `File.text()` drops it).
/// An error names the file, never its folder.
#[cfg(windows)]
fn pick_list_file(parent: Option<isize>) -> Result<Option<String>, CommandError> {
    let mut dialog = rfd::FileDialog::new().add_filter("Text", &["txt", "csv", "md"]);
    if let Some(hwnd) = parent {
        dialog = dialog.set_parent(&crate::win::DialogParent(crate::win::Hwnd(hwnd)));
    }
    let Some(path) = dialog.pick_file() else {
        return Ok(None);
    };
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    std::fs::read(&path)
        .map(|bytes| {
            let text = String::from_utf8_lossy(&bytes);
            Some(text.strip_prefix('\u{feff}').unwrap_or(&text).to_string())
        })
        .map_err(|error| {
            CommandError::new(
                "replacements_import_failed",
                format!("Could not read {name}. {error}"),
            )
        })
}

/// The native shell runs on Windows only; elsewhere it builds for its
/// tests, which never reach the picker.
#[cfg(not(windows))]
fn pick_list_file(_parent: Option<isize>) -> Result<Option<String>, CommandError> {
    Err(CommandError::new(
        "replacements_import_unavailable",
        "Importing a file works on Windows only.",
    ))
}
