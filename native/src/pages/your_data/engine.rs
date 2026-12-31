//! What the Your data page asks of the engine: the History card's settings
//! (`patch_settings`, through `actions.updateSettings` in `app/src/App.tsx`),
//! how much space everything takes, the folders and opening them, deleting
//! the last transcript, all audio and the whole history, export to a file,
//! and restore from a backup. What today's app has is the body of its Tauri
//! command (`app/src-tauri/src/commands/data.rs`, `commands/models.rs`); the
//! sizes and the times to keep audio are this app's alone.
//! [`CoreYourData`] is the real engine; a proof run gets the fixture engine
//! (`fixtures::FixtureYourData`) and the tests their own, so a test or a
//! proof never deletes anything real.

use std::path::Path;

use chrono::{DateTime, Utc};
pub use scribe_core::before_native::BackupInfo;
pub use scribe_core::db::{OlderEntries, PastWindow};
pub use scribe_core::settings::{AudioRetention, RetentionWindows};
pub use scribe_core::storage::{FilesSize, StorageSizes};
use scribe_core::{
    before_native,
    core::Core,
    data_hygiene::{self, effective_data_dir, failed_recordings_dir, logs_dir, open_folder},
    db::past_window,
    error::CommandError,
    import::{ImportReport, TranscriptImportPreview, load_transcript_import, verify_fingerprint},
    model_manager,
    settings::AppSettings,
    settings_store,
    transcript::TranscriptSort,
    usage_stats,
};
use serde_json::{Map, Value, json};

/// How long something is kept: a number of days, or forever (`None`), as
/// the setting stores it.
pub type Retention = Option<u16>;

/// The choices of the "Keep for" drop-downs, in today's order. An audio one
/// lists them up to its text's window (`model::audio_choices`).
pub const RETENTIONS: [Retention; 5] = [Some(7), Some(30), Some(90), Some(365), None];

/// One setting change, as the page sends it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    KeepHistory(bool),
    /// The text of dictations; their audio never outlives it.
    KeepDictations(Retention),
    KeepDictationAudio(Retention),
    /// The text of notes.
    KeepNotes(Retention),
    KeepNoteAudio(Retention),
    SaveClips(bool),
    KeepUsageStats(bool),
}

/// The stored names of the two audio timers.
const AUDIO_KEYS: [&str; 2] = ["historyAudioRetentionDays", "notesAudioRetentionDays"];

impl Change {
    /// The stored name of the setting the person changed.
    pub fn key(self) -> &'static str {
        match self {
            Change::KeepHistory(_) => "historyEnabled",
            Change::KeepDictations(_) => "historyRetentionDays",
            Change::KeepDictationAudio(_) => AUDIO_KEYS[0],
            Change::KeepNotes(_) => "notesRetentionDays",
            Change::KeepNoteAudio(_) => AUDIO_KEYS[1],
            Change::SaveClips(_) => "saveAudioClips",
            Change::KeepUsageStats(_) => "keepUsageStats",
        }
    }

    /// The value stored under [`Self::key`].
    pub fn value(self) -> Value {
        match self {
            Change::KeepHistory(on) | Change::SaveClips(on) | Change::KeepUsageStats(on) => {
                json!(on)
            }
            Change::KeepDictations(r)
            | Change::KeepDictationAudio(r)
            | Change::KeepNotes(r)
            | Change::KeepNoteAudio(r) => json!(r),
        }
    }

    /// Whether it is about notes, not dictations.
    pub fn of_notes(self) -> bool {
        matches!(self, Change::KeepNotes(_) | Change::KeepNoteAudio(_))
    }

    /// The settings after it. A time for text first stores the times audio
    /// is kept now as the person's choices, so the audio column of the page
    /// never moves by itself: an install from before audio had its own time
    /// follows the dictations until then, and text set from 30 days to
    /// Forever would have taken its audio along.
    pub fn apply(self, settings: &mut AppSettings) {
        match self {
            Change::KeepHistory(on) => settings.history_enabled = on,
            Change::SaveClips(on) => settings.save_audio_clips = on,
            Change::KeepUsageStats(on) => settings.keep_usage_stats = on,
            Change::KeepDictations(r) => {
                settings.keep_audio_windows();
                settings.history_retention_days = r;
            }
            Change::KeepNotes(r) => {
                settings.keep_audio_windows();
                settings.notes_retention_days = r;
            }
            Change::KeepDictationAudio(r) => settings.history_audio_retention_days = r.into(),
            Change::KeepNoteAudio(r) => settings.notes_audio_retention_days = r.into(),
        }
    }

    /// The settings patch for it on the `stored` settings: the one changed,
    /// and the audio times it stores along ([`Self::apply`]).
    pub fn patch(self, stored: &AppSettings) -> Map<String, Value> {
        let audio =
            |s: &AppSettings| [s.history_audio_retention_days, s.notes_audio_retention_days];
        let mut after = stored.clone();
        self.apply(&mut after);
        let mut patch = Map::new();
        patch.insert(self.key().into(), self.value());
        for (key, (was, is)) in AUDIO_KEYS
            .into_iter()
            .zip(audio(stored).into_iter().zip(audio(&after)))
        {
            if was != is {
                patch.insert(key.into(), json!(is));
            }
        }
        patch
    }
}

/// The backup the user chose: what is in the file, and what of it "Keep
/// dictations for" and "Keep notes for" would delete again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChosenBackup {
    pub file: TranscriptImportPreview,
    pub older: Older,
}

/// The entries of a backup older than the windows they would be restored
/// into, and those windows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Older {
    pub dictations: u32,
    pub keep_dictations: Retention,
    pub notes: u32,
    pub keep_notes: Retention,
}

impl Older {
    pub fn any(&self) -> bool {
        self.dictations > 0 || self.notes > 0
    }
}

/// The settings the page shows. The audio times are as stored; what the
/// page shows of them, and what is deleted, is [`Self::windows`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DataSettings {
    pub keep_history: bool,
    pub keep_dictations: Retention,
    pub keep_dictation_audio: AudioRetention,
    pub keep_notes: Retention,
    pub keep_note_audio: AudioRetention,
    pub save_clips: bool,
    /// Off: no dictation, app, replacement or hotkey is counted.
    pub keep_usage_stats: bool,
}

impl DataSettings {
    pub fn from_settings(settings: &AppSettings) -> Self {
        Self {
            keep_history: settings.history_enabled,
            keep_dictations: settings.history_retention_days,
            keep_dictation_audio: settings.history_audio_retention_days,
            keep_notes: settings.notes_retention_days,
            keep_note_audio: settings.notes_audio_retention_days,
            save_clips: settings.save_audio_clips,
            keep_usage_stats: settings.keep_usage_stats,
        }
    }

    /// The engine's settings with these in them, for its rules.
    pub fn to_settings(self) -> AppSettings {
        AppSettings {
            history_enabled: self.keep_history,
            history_retention_days: self.keep_dictations,
            history_audio_retention_days: self.keep_dictation_audio,
            notes_retention_days: self.keep_notes,
            notes_audio_retention_days: self.keep_note_audio,
            save_audio_clips: self.save_clips,
            keep_usage_stats: self.keep_usage_stats,
            ..AppSettings::default()
        }
    }

    pub fn apply(&mut self, change: Change) {
        let mut settings = self.to_settings();
        change.apply(&mut settings);
        *self = Self::from_settings(&settings);
    }

    /// How long each thing is really kept.
    pub fn windows(self) -> RetentionWindows {
        self.to_settings().retention_windows()
    }
}

impl Default for DataSettings {
    fn default() -> Self {
        Self::from_settings(&AppSettings::default())
    }
}

/// How much space everything takes ("On this device").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sizes {
    pub storage: StorageSizes,
    /// The letter of the drive the data is on, when it is on one.
    pub drive: Option<char>,
}

/// The folders of "On this device" that open from the page, in the page's
/// order (their words are `ui/pages/your_data.slint`'s).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Folder {
    /// The saved recordings.
    Audio,
    /// The data folder, which holds the database.
    Text,
    Models,
    Logs,
    Failed,
}

impl Folder {
    pub const ALL: [Folder; 5] = [
        Folder::Audio,
        Folder::Text,
        Folder::Models,
        Folder::Logs,
        Folder::Failed,
    ];

    /// The word a journal and a proof use.
    pub fn key(self) -> &'static str {
        match self {
            Folder::Audio => "audio",
            Folder::Text => "text",
            Folder::Models => "models",
            Folder::Logs => "logs",
            Folder::Failed => "failed",
        }
    }
}

/// "What to export", in today's order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExportScope {
    #[default]
    All,
    Notes,
    Dictation,
}

impl ExportScope {
    pub const ALL: [ExportScope; 3] =
        [ExportScope::All, ExportScope::Notes, ExportScope::Dictation];

    pub fn key(self) -> &'static str {
        match self {
            ExportScope::All => "all",
            ExportScope::Notes => "notes",
            ExportScope::Dictation => "dictation",
        }
    }
}

/// "Export format", in today's order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExportFormat {
    #[default]
    Markdown,
    Csv,
    Json,
}

impl ExportFormat {
    pub const ALL: [ExportFormat; 3] = [
        ExportFormat::Markdown,
        ExportFormat::Csv,
        ExportFormat::Json,
    ];

    pub fn key(self) -> &'static str {
        match self {
            ExportFormat::Markdown => "markdown",
            ExportFormat::Csv => "csv",
            ExportFormat::Json => "json",
        }
    }

    fn extension(self) -> &'static str {
        match self {
            ExportFormat::Markdown => "md",
            ExportFormat::Csv => "csv",
            ExportFormat::Json => "json",
        }
    }
}

/// The engine's commands behind the page. Every call blocks; the page runs
/// them off the interface thread (`YourDataController`), the file dialogs
/// ([`YourDataEngine::export`], [`YourDataEngine::preview_import`]) each on
/// a thread of its own.
pub trait YourDataEngine: Send + Sync + 'static {
    /// `get_settings`.
    fn settings(&self) -> Result<DataSettings, CommandError>;
    /// Stores the change ([`Change::patch`]): the stored settings after it.
    fn set(&self, change: Change) -> Result<DataSettings, CommandError>;
    /// What a shorter time to keep something deletes as it is stored.
    /// Nothing by default, and for a change of no time.
    fn past_window(&self, _change: Change) -> Result<PastWindow, CommandError> {
        Ok(PastWindow::default())
    }
    /// How much space everything takes. It reads whole folders, so the page
    /// asks on a thread of its own. Nothing by default.
    fn sizes(&self) -> Result<Sizes, CommandError> {
        Ok(Sizes::default())
    }
    /// Opens the folder in the system's file manager (today's
    /// `open_data_folder`, `open_models_folder`, `open_logs_folder` and
    /// `open_failed_recordings_folder`).
    fn open(&self, folder: Folder) -> Result<(), CommandError>;
    /// `clear_last_transcript`.
    fn clear_last_transcript(&self) -> Result<(), CommandError>;
    /// The audio of every dictation, as it was when the user agreed to it
    /// at `confirmed`, with the recordings no entry has: failed ones, a kept
    /// "Nothing heard" one and clips nothing points at. Every text is kept,
    /// and so is the audio of notes.
    fn delete_audio(&self, confirmed: DateTime<Utc>) -> Result<(), CommandError>;
    /// `clear_transcript_history`: every dictation with its audio, the last
    /// transcript, failed recordings and editor copies, as they were when
    /// the user agreed to it at `confirmed`; notes are kept.
    fn clear_history(&self, confirmed: DateTime<Utc>) -> Result<(), CommandError>;
    /// Every daily total, the names of the apps and the counts of the
    /// hotkeys (`scribe_core::usage_stats::delete_all`).
    fn delete_usage_stats(&self) -> Result<(), CommandError>;
    /// `export_transcripts`: the saved file's path, or `None` when the save
    /// dialog was cancelled.
    fn export(
        &self,
        scope: ExportScope,
        format: ExportFormat,
    ) -> Result<Option<String>, CommandError>;
    /// `preview_transcript_import`: what the chosen backup holds, or `None`
    /// when the open dialog was cancelled.
    fn preview_import(&self) -> Result<Option<ChosenBackup>, CommandError>;
    /// `restore_transcript_import`, with what the user answered about entries
    /// older than the windows.
    fn restore(
        &self,
        path: &str,
        replace_existing: bool,
        fingerprint: &str,
        older: OlderEntries,
    ) -> Result<ImportReport, CommandError>;
    /// The backup from before the native switch, if one is kept
    /// (`scribe_core::before_native::info`). None by default: an engine
    /// without one (a proof's, a test's) shows no row for it.
    fn switch_backup(&self) -> Option<BackupInfo> {
        None
    }
    /// "Remove now": that backup removed for good
    /// (`scribe_core::before_native::remove_now`).
    fn remove_switch_backup(&self) -> Result<(), CommandError> {
        Ok(())
    }
}

/// The real engine's answers.
pub struct CoreYourData(pub Core);

impl YourDataEngine for CoreYourData {
    fn settings(&self) -> Result<DataSettings, CommandError> {
        let settings = self.0.backend().db()?.get_settings()?;
        Ok(DataSettings::from_settings(&settings))
    }

    fn set(&self, change: Change) -> Result<DataSettings, CommandError> {
        // The patch is made from the stored settings under the write lock.
        let stored =
            settings_store::patch_settings_now_with(&self.0, |stored| Ok(change.patch(stored)))?;
        Ok(DataSettings::from_settings(&stored))
    }

    fn past_window(&self, change: Change) -> Result<PastWindow, CommandError> {
        if matches!(
            change,
            Change::KeepHistory(_) | Change::SaveClips(_) | Change::KeepUsageStats(_)
        ) {
            return Ok(PastWindow::default());
        }
        let state = self.0.backend();
        let mut after = state.db()?.get_settings()?;
        change.apply(&mut after);
        data_hygiene::past_retention(state, change.of_notes(), &after)
    }

    fn sizes(&self) -> Result<Sizes, CommandError> {
        Ok(Sizes {
            storage: scribe_core::storage::storage_sizes(&self.0)?,
            drive: drive_letter(&self.0.backend().dirs().data_dir),
        })
    }

    fn open(&self, folder: Folder) -> Result<(), CommandError> {
        let core = &self.0;
        let host = core.host();
        let dirs = core.backend().dirs();
        match folder {
            Folder::Audio => open_folder(host.as_ref(), dirs.clips()),
            // Where the database is, whatever folder was chosen for exports.
            Folder::Text => open_folder(host.as_ref(), dirs.data_dir.clone()),
            Folder::Models => model_manager::open_models_folder(host.as_ref()),
            Folder::Logs => open_folder(host.as_ref(), logs_dir(host.as_ref())),
            Folder::Failed => open_folder(host.as_ref(), failed_recordings_dir(core)),
        }
    }

    fn clear_last_transcript(&self) -> Result<(), CommandError> {
        data_hygiene::clear_last_transcript(self.0.backend())
    }

    fn delete_audio(&self, confirmed: DateTime<Utc>) -> Result<(), CommandError> {
        data_hygiene::delete_dictation_audio_confirmed(self.0.backend(), confirmed)
    }

    fn clear_history(&self, confirmed: DateTime<Utc>) -> Result<(), CommandError> {
        data_hygiene::clear_history_confirmed(self.0.backend(), confirmed)
    }

    fn delete_usage_stats(&self) -> Result<(), CommandError> {
        usage_stats::delete_all(self.0.backend())
    }

    fn export(
        &self,
        scope: ExportScope,
        format: ExportFormat,
    ) -> Result<Option<String>, CommandError> {
        let contents = export_contents(&self.0, scope, format)?;
        let name = default_export_name(format, chrono::Local::now().date_naive());
        let Some(path) = pick::save_file(&effective_data_dir(&self.0), &name)? else {
            return Ok(None);
        };
        write_export(&path, &contents)?;
        Ok(Some(path.to_string_lossy().into_owned()))
    }

    fn preview_import(&self) -> Result<Option<ChosenBackup>, CommandError> {
        let Some(path) = pick::open_backup(&effective_data_dir(&self.0))? else {
            return Ok(None);
        };
        preview_backup(&self.0, &path).map(Some)
    }

    fn restore(
        &self,
        path: &str,
        replace_existing: bool,
        fingerprint: &str,
        older: OlderEntries,
    ) -> Result<ImportReport, CommandError> {
        let loaded = load_transcript_import(Path::new(path))?;
        verify_fingerprint(&loaded.fingerprint, fingerprint)?;
        data_hygiene::restore_backup(
            &self.0,
            &loaded.prepared.transcripts,
            replace_existing,
            older,
        )
    }

    fn switch_backup(&self) -> Option<BackupInfo> {
        before_native::info(&self.0.backend().dirs().data_dir)
    }

    fn remove_switch_backup(&self) -> Result<(), CommandError> {
        before_native::remove_now(&self.0.backend().dirs().data_dir)
            .map(|_| ())
            .map_err(|why| {
                CommandError::new(
                    "backup_remove_failed",
                    format!("Could not remove the backup from before the update: {why}."),
                )
            })
    }
}

/// The letter of the drive `path` is on ("C" of `C:\Users`); none for a
/// network folder, and none outside Windows.
pub fn drive_letter(path: &Path) -> Option<char> {
    use std::path::{Component, Prefix};
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return None;
    };
    match prefix.kind() {
        Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
            Some(char::from(letter).to_ascii_uppercase())
        }
        _ => None,
    }
}

/// What the backup at `path` holds, beside what is here
/// (`preview_transcript_import`, after its dialog).
pub fn preview_backup(core: &Core, path: &Path) -> Result<ChosenBackup, CommandError> {
    let loaded = load_transcript_import(path)?;
    let transcripts = &loaded.prepared.transcripts;
    let db = core.backend().db()?;
    let conflicts = db.count_existing_transcripts(transcripts)?;
    let settings = DataSettings::from_settings(&db.get_settings()?);
    drop(db);
    let older = |note: bool, window: Retention| {
        let past = transcripts
            .iter()
            .filter(|entry| entry.is_note == note && past_window(entry, window));
        u32::try_from(past.count()).unwrap_or(u32::MAX)
    };
    Ok(ChosenBackup {
        older: Older {
            dictations: older(false, settings.keep_dictations),
            keep_dictations: settings.keep_dictations,
            notes: older(true, settings.keep_notes),
            keep_notes: settings.keep_notes,
        },
        file: TranscriptImportPreview {
            path: path.to_string_lossy().into_owned(),
            file_name: path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("Scribe backup.json")
                .to_string(),
            total: loaded.prepared.total,
            notes: loaded.prepared.notes,
            dictations: loaded.prepared.dictations,
            conflicts,
            audio_paths_removed: loaded.prepared.audio_paths_removed,
            metadata_corrected: loaded.prepared.metadata_corrected,
            fingerprint: loaded.fingerprint,
        },
    })
}

/// The rows for `scope`, rendered as `format` (the first half of
/// `export_transcripts`).
pub fn export_contents(
    core: &Core,
    scope: ExportScope,
    format: ExportFormat,
) -> Result<String, CommandError> {
    let db = core.backend().db()?;
    let transcripts = match scope {
        ExportScope::All | ExportScope::Notes => {
            db.search_transcripts(
                None,
                scope == ExportScope::Notes,
                None,
                None,
                TranscriptSort::OldestFirst,
                1_000_000,
                0,
            )?
            .transcripts
        }
        ExportScope::Dictation => db.search_dictation_transcripts(1_000_000, 0)?.transcripts,
    };
    drop(db);
    Ok(match format {
        ExportFormat::Markdown => scribe_core::export::to_markdown(&transcripts),
        ExportFormat::Csv => scribe_core::export::to_csv(&transcripts),
        ExportFormat::Json => scribe_core::export::to_json(&transcripts),
    })
}

/// The save dialog's suggested name: `scribe-export-2026-12-08.md`.
pub fn default_export_name(format: ExportFormat, day: chrono::NaiveDate) -> String {
    format!(
        "scribe-export-{}.{}",
        day.format("%Y-%m-%d"),
        format.extension()
    )
}

/// Writes the export, with today's words when it cannot.
pub fn write_export(path: &Path, contents: &str) -> Result<(), CommandError> {
    std::fs::write(path, contents.as_bytes()).map_err(|error| {
        CommandError::new(
            "export_failed",
            format!("Could not write {}. {}", path.display(), error),
        )
    })
}

/// The system's save and open dialogs, as today's commands show them
/// (`rfd`, the library the Tauri app uses, on Windows only; elsewhere
/// today's refusals). Each is shown on a thread of its own (the controller's
/// `run_dialog`, as today's `on_dialog_thread`), and, as today's, with no
/// parent window: an owner would be disabled by Windows while the dialog is
/// open, and its handle would have to cross from the interface thread.
pub(crate) mod pick {
    use std::path::{Path, PathBuf};

    use scribe_core::error::CommandError;

    #[cfg(windows)]
    pub fn save_file(start: &Path, name: &str) -> Result<Option<PathBuf>, CommandError> {
        Ok(rfd::FileDialog::new()
            .set_title("Export transcripts")
            .set_directory(start)
            .set_file_name(name)
            .save_file())
    }

    #[cfg(not(windows))]
    pub fn save_file(_start: &Path, _name: &str) -> Result<Option<PathBuf>, CommandError> {
        Err(CommandError::new(
            "save_dialog_unsupported",
            "The export save dialog is only available in the Windows build.",
        ))
    }

    #[cfg(windows)]
    pub fn open_backup(start: &Path) -> Result<Option<PathBuf>, CommandError> {
        Ok(rfd::FileDialog::new()
            .set_title("Restore Scribe backup")
            .set_directory(start)
            .add_filter("Scribe JSON export", &["json"])
            .pick_file())
    }

    #[cfg(not(windows))]
    pub fn open_backup(_start: &Path) -> Result<Option<PathBuf>, CommandError> {
        Err(CommandError::new(
            "open_dialog_unsupported",
            "The restore file picker is only available in the Windows build.",
        ))
    }
}
