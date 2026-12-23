//! What the Your data page asks of the engine: the four History settings
//! (`patch_settings`, through `actions.updateSettings` in `app/src/App.tsx`),
//! the four folders and opening them, clearing the last transcript and the
//! whole history, export to a file, and restore from a backup, each the
//! body of today's Tauri command (`app/src-tauri/src/commands/data.rs`,
//! `commands/models.rs`). [`CoreYourData`] is the real engine; a proof run
//! gets the fixture engine (`fixtures::FixtureYourData`) and the tests
//! their own, so a test or a proof never deletes anything real.

use std::path::Path;

use chrono::{DateTime, Utc};
pub use scribe_core::before_native::BackupInfo;
pub use scribe_core::db::{OlderEntries, PastWindow};
use scribe_core::{
    before_native,
    core::Core,
    data_hygiene::{self, effective_data_dir, failed_recordings_dir, logs_dir, open_folder},
    db::past_window,
    error::CommandError,
    import::{ImportReport, TranscriptImportPreview, load_transcript_import, verify_fingerprint},
    model_manager,
    settings::AppSettings,
    transcript::TranscriptSort,
};

/// "Keep dictations for" and "Keep notes for": a number of days, or
/// forever (`None`), as the setting stores it.
pub type Retention = Option<u16>;

/// The choices of both retention drop-downs, in today's order.
pub const RETENTIONS: [Retention; 5] = [Some(7), Some(30), Some(90), Some(365), None];

/// One setting change, as the page sends it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    KeepHistory(bool),
    KeepDictations(Retention),
    KeepNotes(Retention),
    SaveClips(bool),
}

impl Change {
    /// The setting's camelCase name and value, as the frontend patches it.
    pub fn patch(self) -> (&'static str, serde_json::Value) {
        let days = |r: Retention| r.map_or(serde_json::Value::Null, |d| d.into());
        match self {
            Change::KeepHistory(on) => ("historyEnabled", on.into()),
            Change::KeepDictations(r) => ("historyRetentionDays", days(r)),
            Change::KeepNotes(r) => ("notesRetentionDays", days(r)),
            Change::SaveClips(on) => ("saveAudioClips", on.into()),
        }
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

/// The settings the page shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DataSettings {
    pub keep_history: bool,
    pub keep_dictations: Retention,
    pub keep_notes: Retention,
    pub save_clips: bool,
}

impl DataSettings {
    pub fn from_settings(settings: &AppSettings) -> Self {
        Self {
            keep_history: settings.history_enabled,
            keep_dictations: settings.history_retention_days,
            keep_notes: settings.notes_retention_days,
            save_clips: settings.save_audio_clips,
        }
    }

    pub fn apply(&mut self, change: Change) {
        match change {
            Change::KeepHistory(on) => self.keep_history = on,
            Change::KeepDictations(r) => self.keep_dictations = r,
            Change::KeepNotes(r) => self.keep_notes = r,
            Change::SaveClips(on) => self.save_clips = on,
        }
    }
}

impl Default for DataSettings {
    fn default() -> Self {
        Self::from_settings(&AppSettings::default())
    }
}

/// The folders of "On this device" that open from the page, in the page's
/// order (their words are `ui/pages/your_data.slint`'s).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Folder {
    Data,
    Models,
    Logs,
    Failed,
}

impl Folder {
    pub const ALL: [Folder; 4] = [Folder::Data, Folder::Models, Folder::Logs, Folder::Failed];

    /// The word a journal and a proof use.
    pub fn key(self) -> &'static str {
        match self {
            Folder::Data => "data",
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
    /// `patch_settings` with the one field: the stored settings after it.
    fn set(&self, change: Change) -> Result<DataSettings, CommandError>;
    /// What a shorter "Keep dictations for" or "Keep notes for" deletes as
    /// it is stored. Nothing by default, and for any other change.
    fn past_window(&self, _change: Change) -> Result<PastWindow, CommandError> {
        Ok(PastWindow::default())
    }
    /// `get_data_dir`: the data folder the user chose, else the app's.
    fn data_dir(&self) -> Result<String, CommandError>;
    /// `get_logs_dir`.
    fn logs_dir(&self) -> Result<String, CommandError>;
    /// `get_failed_recordings_dir`.
    fn failed_dir(&self) -> Result<String, CommandError>;
    /// `open_data_folder`, `open_models_folder`, `open_logs_folder`,
    /// `open_failed_recordings_folder`.
    fn open(&self, folder: Folder) -> Result<(), CommandError>;
    /// A folder's path to the clipboard (today's `navigator.clipboard`).
    fn copy_text(&self, text: &str) -> Result<(), CommandError>;
    /// `clear_last_transcript`.
    fn clear_last_transcript(&self) -> Result<(), CommandError>;
    /// `clear_transcript_history`: every dictation with its audio, the last
    /// transcript, failed recordings and editor copies, as they were when
    /// the user agreed to it at `confirmed`; notes are kept.
    fn clear_history(&self, confirmed: DateTime<Utc>) -> Result<(), CommandError>;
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
        let (key, value) = change.patch();
        let mut patch = serde_json::Map::new();
        patch.insert(key.to_string(), value);
        let stored = scribe_core::settings_store::patch_settings_now(&self.0, &patch)?;
        Ok(DataSettings::from_settings(&stored))
    }

    fn past_window(&self, change: Change) -> Result<PastWindow, CommandError> {
        let state = self.0.backend();
        match change {
            Change::KeepDictations(Some(days)) => data_hygiene::dictations_past(state, days),
            Change::KeepNotes(Some(days)) => state.db()?.notes_past(days),
            _ => Ok(PastWindow::default()),
        }
    }

    fn data_dir(&self) -> Result<String, CommandError> {
        Ok(effective_data_dir(&self.0).to_string_lossy().into_owned())
    }

    fn logs_dir(&self) -> Result<String, CommandError> {
        Ok(logs_dir(self.0.host().as_ref())
            .to_string_lossy()
            .into_owned())
    }

    fn failed_dir(&self) -> Result<String, CommandError> {
        Ok(failed_recordings_dir(&self.0)
            .to_string_lossy()
            .into_owned())
    }

    fn open(&self, folder: Folder) -> Result<(), CommandError> {
        let core = &self.0;
        let host = core.host();
        match folder {
            Folder::Data => open_folder(host.as_ref(), effective_data_dir(core)),
            Folder::Models => model_manager::open_models_folder(host.as_ref()),
            Folder::Logs => open_folder(host.as_ref(), logs_dir(host.as_ref())),
            Folder::Failed => open_folder(host.as_ref(), failed_recordings_dir(core)),
        }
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

    fn clear_last_transcript(&self) -> Result<(), CommandError> {
        let state = self.0.backend();
        state.set_unsaved_last_transcript(None);
        state.db()?.clear_last_transcript()
    }

    fn clear_history(&self, confirmed: DateTime<Utc>) -> Result<(), CommandError> {
        data_hygiene::clear_history_confirmed(self.0.backend(), confirmed)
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
mod pick {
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
