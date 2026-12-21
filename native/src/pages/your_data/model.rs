//! What the Your data page shows, decided as today's window decides it, with
//! no toolkit in it: the History card's four settings and how a change is
//! saved (`updateSettings` in `app/src/App.tsx`, as General's), the folders
//! of "On this device" (`DataPrivacyView` in `app/src/views/DataPrivacy.tsx`),
//! the two deletes, and the export and restore cards
//! (`SyncView part="files"` in `app/src/views/Sync.tsx`), in today's words.

use scribe_core::error::CommandError;
use scribe_core::import::{ImportReport, TranscriptImportPreview};

use super::engine::{
    BackupInfo, Change, ChosenBackup, DataSettings, ExportFormat, ExportScope, Folder, Older,
    PastWindow, RETENTIONS, Retention,
};
use crate::pages::history::model::Confirm;
use crate::pages::settings_sync::SettingsSync;

/// Today's `commandErrorMessage` for these commands.
pub fn error_text(error: &CommandError) -> String {
    crate::friendly_error::friendly_message(error)
}

/// The drop-down's row (`ui/pages/your_data.slint` lists the words, in
/// [`RETENTIONS`]' order) for a stored retention. A value the drop-down does
/// not list (the settings refuse one) shows as 30 days, as today's
/// `retentionFromValue` falls back.
pub fn retention_index(retention: Retention) -> usize {
    RETENTIONS.iter().position(|r| *r == retention).unwrap_or(1)
}

/// Today's `formatCount`: "1 transcript", "2 transcripts".
pub fn count(n: u32, singular: &str) -> String {
    format!("{n} {singular}{}", if n == 1 { "" } else { "s" })
}

/// The restore dialog's message (`importPreviewMessage`).
pub fn import_message(preview: &TranscriptImportPreview) -> String {
    let conflicts = if preview.conflicts == 0 {
        "No existing transcript ids conflict.".to_string()
    } else {
        format!(
            "{} will be skipped unless replacement is selected.",
            count(preview.conflicts, "existing transcript")
        )
    };
    format!(
        "{} contains {}. {conflicts}",
        preview.file_name,
        count(preview.total, "transcript")
    )
}

/// What the restore dialog adds when the backup holds entries older than
/// their window: how many, and which window. "" when there are none.
pub fn older_message(older: &Older) -> String {
    [
        (older.dictations, "dictation", older.keep_dictations),
        (older.notes, "note", older.keep_notes),
    ]
    .into_iter()
    .filter(|(n, _, _)| *n > 0)
    .filter_map(|(n, what, window)| {
        let are = if n == 1 { "is" } else { "are" };
        window.map(|days| {
            format!(
                "{} {are} older than {days} days, which is how long Scribe keeps {what}s.",
                count(n, what)
            )
        })
    })
    .collect::<Vec<_>>()
    .join(" ")
}

/// The choice under it: what stays forever when it is ticked.
pub fn keep_older_label(older: &Older) -> String {
    let what = match (older.dictations > 0, older.notes > 0) {
        (true, true) => "dictations and notes",
        (false, true) => "notes",
        _ => "dictations",
    };
    format!("Keep {what} forever")
}

/// What the dialog says before a shorter window deletes anything.
pub fn shorter_confirm(shorter: &Shorter) -> Option<Confirm> {
    let (what, days, kept) = match shorter.change {
        Change::KeepDictations(Some(days)) => ("dictation", days, " Saved notes are kept."),
        Change::KeepNotes(Some(days)) => ("note", days, ""),
        _ => return None,
    };
    let PastWindow {
        entries,
        recordings,
    } = shorter.past;
    let mut gone = Vec::new();
    if entries > 0 {
        gone.push(count(entries, what));
    }
    if recordings > 0 {
        gone.push(count(recordings, "recording"));
    }
    Some(Confirm {
        title: format!("Delete {what}s older than {days} days?"),
        message: format!(
            "This permanently deletes {} older than {days} days now.{kept} Choosing a longer time later doesn't bring them back.",
            gone.join(" and ")
        ),
        confirm: format!("Delete older {what}s"),
    })
}

/// What a restore did (`formatImportReport`).
pub fn report_text(report: &ImportReport) -> String {
    let mut parts = vec![format!(
        "Restored {}.",
        count(report.imported + report.replaced, "transcript")
    )];
    if report.replaced > 0 {
        parts.push(format!(
            "Replaced {}.",
            count(report.replaced, "existing transcript")
        ));
    }
    if report.skipped > 0 {
        parts.push(format!(
            "Skipped {}.",
            count(report.skipped, "existing transcript")
        ));
    }
    parts.join(" ")
}

/// A size as people read it: "820 bytes", "14 KB", "2.4 MB", "1.1 GB".
pub fn size_text(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if b < KB {
        format!("{bytes} bytes")
    } else if b < KB * KB {
        format!("{:.0} KB", b / KB)
    } else if b < KB * KB * KB {
        format!("{:.1} MB", b / (KB * KB))
    } else {
        format!("{:.1} GB", b / (KB * KB * KB))
    }
}

/// What "On this device"'s "Backup from the update" row says of the backup
/// from before the native switch: when it was taken (a date in this computer's
/// time zone), its size, and that it goes by itself after 30 days.
pub fn switch_backup_note(info: &BackupInfo) -> String {
    let size = size_text(info.bytes);
    let taken = info
        .taken_at
        .and_then(|secs| chrono::DateTime::from_timestamp(i64::try_from(secs).ok()?, 0))
        .map(|at| {
            at.with_timezone(&chrono::Local)
                .format("%b %-d, %Y")
                .to_string()
        });
    match taken {
        Some(day) => format!("{day}, {size}; removed after 30 days"),
        None => format!("{size}; removed after 30 days"),
    }
}

/// The words of the "Remove now" confirm dialog.
pub const REMOVE_BACKUP_TITLE: &str = "Remove the backup from the update?";
pub const REMOVE_BACKUP_MESSAGE: &str = "This permanently deletes the copy of your history and settings Scribe kept when it updated to the new Windows app. Your history and settings themselves are not changed. This can't be undone.";
pub const REMOVE_BACKUP_CONFIRM: &str = "Remove backup";

/// The words of the "All history" confirm dialog.
pub const CLEAR_TITLE: &str = "Clear transcript history?";
pub const CLEAR_MESSAGE: &str = "This permanently deletes every saved dictation on this computer, with its audio, plus the last transcript, failed recordings and copies opened in an editor. Saved notes are kept. This can't be undone.";
pub const CLEAR_CONFIRM: &str = "Clear history";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct YourDataModel {
    pub settings: DataSettings,
    /// A save is running: every setting waits (`savingSettings`).
    pub saving: bool,
    /// The window's `saveError`: a refused setting or "Last transcript"; it
    /// stays until the next save or clear starts.
    pub error: Option<String>,
    /// "On this device"'s own error line (`dataError`): the data folder
    /// could not be read, a folder could not be opened, or clearing the
    /// history failed.
    pub data_error: Option<String>,
    /// The folders; `None` until read, or when reading failed.
    pub data_dir: Option<String>,
    pub logs_dir: Option<String>,
    pub failed_dir: Option<String>,
    /// "Last transcript" is clearing ("Clearing...").
    pub clearing_last: bool,
    /// "All history" is clearing.
    pub clearing_history: bool,
    pub export_format: ExportFormat,
    pub export_scope: ExportScope,
    pub exporting: bool,
    /// A backup is being read, or restored.
    pub importing: bool,
    /// The backup chosen, shown in the restore dialog until it is restored
    /// or cancelled.
    pub preview: Option<ChosenBackup>,
    /// "Replace existing transcript data".
    pub replace: bool,
    /// "Keep dictations forever", offered when the backup holds entries
    /// older than their window; ticked until the user says otherwise.
    pub keep_older: bool,
    /// A shorter window that would delete something, until its dialog opens.
    pub shorter: Option<Shorter>,
    /// The export and restore cards' last result line, and their error.
    pub notice: Option<String>,
    pub sync_error: Option<String>,
    /// How many times each folder's path went to the clipboard, in
    /// [`Folder::ALL`]'s order: each new one shows the copy button's check.
    pub copies: [u32; 4],
    /// The backup from before the native switch, while one is kept: "On
    /// this device" names it with "Remove now" (`scribe_core::before_native`).
    pub switch_backup: Option<BackupInfo>,
    /// "Remove now" is running.
    pub removing_backup: bool,
    /// The settings events heard (`pages::settings_sync`): an older answer
    /// or read does not undo another window's save.
    sync: SettingsSync<DataSettings>,
}

/// A shorter window the user picked, and what it would delete.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shorter {
    pub change: Change,
    pub past: PastWindow,
}

/// What a setting change asks of the engine, if anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Save {
    pub change: Change,
    /// The settings to put back if the save is refused.
    pub before: DataSettings,
}

impl YourDataModel {
    /// The models folder: the data folder's `models` (today's page derives
    /// it the same way, with the separator the data folder's path uses).
    pub fn models_dir(&self) -> Option<String> {
        let dir = self.data_dir.as_deref()?;
        let trimmed = dir.trim_end_matches(['\\', '/']);
        let separator = if dir.contains('\\') { '\\' } else { '/' };
        Some(format!("{trimmed}{separator}models"))
    }

    pub fn path(&self, folder: Folder) -> Option<String> {
        match folder {
            Folder::Data => self.data_dir.clone(),
            Folder::Models => self.models_dir(),
            Folder::Logs => self.logs_dir.clone(),
            Folder::Failed => self.failed_dir.clone(),
        }
    }

    /// The user changed a setting: shown at once, and the save to run, or
    /// `None` when nothing changes or a save is already running.
    pub fn change(&mut self, change: Change) -> Option<Save> {
        let before = self.settings;
        let mut after = before;
        after.apply(change);
        if self.saving || after == before {
            return None;
        }
        self.error = None;
        self.saving = true;
        self.sync.save_started();
        self.settings = after;
        Some(Save { change, before })
    }

    /// Whether `change` shortens one of the windows, so that storing it
    /// deletes what is older.
    pub fn shortens(&self, change: Change) -> bool {
        let shorter = |to: Retention, from: Retention| match (to, from) {
            (Some(to), Some(from)) => to < from,
            (Some(_), None) => true,
            (None, _) => false,
        };
        match change {
            Change::KeepDictations(to) => shorter(to, self.settings.keep_dictations),
            Change::KeepNotes(to) => shorter(to, self.settings.keep_notes),
            _ => false,
        }
    }

    /// The save waits for an answer about what it deletes: the setting shows
    /// what is stored, and the dialog is asked for.
    pub fn ask_first(&mut self, save: Save, past: PastWindow) {
        self.saving = false;
        self.settings = self.sync.answered(None).unwrap_or(save.before);
        self.shorter = Some(Shorter {
            change: save.change,
            past,
        });
    }

    /// The save's answer: the stored settings, or the refusal. The last
    /// settings event heard while it ran is shown in place of the answer,
    /// as it is never older (`pages::settings_sync`).
    pub fn saved(&mut self, save: Save, answer: Result<DataSettings, CommandError>) {
        self.saving = false;
        let stored = match answer {
            Ok(stored) => Some(stored),
            Err(error) => {
                self.settings = save.before;
                self.error = Some(error_text(&error));
                None
            }
        };
        if let Some(settings) = self.sync.answered(stored) {
            self.settings = settings;
        }
    }

    /// The engine announced the stored settings (another window, a save of
    /// this page). A save that is running keeps showing its change; the
    /// event is kept for its answer.
    pub fn follow(&mut self, settings: DataSettings) {
        if let Some(settings) = self.sync.event(settings, self.saving) {
            self.settings = settings;
        }
    }

    /// The number a read of the settings is asked with (see `loaded`).
    pub fn heard(&self) -> u64 {
        self.sync.heard()
    }

    /// After a save's answer: whether the settings must be read again (a
    /// read was dropped while it ran, it was refused and no event came,
    /// `pages::settings_sync`).
    pub fn read_again(&mut self) -> bool {
        !self.saving && self.sync.read_again()
    }

    /// A read of the stored settings (the page opened, Refresh, the reload
    /// after a clear or a restore), asked for when [`Self::heard`] was
    /// `asked`: an event heard since is newer and stays; so does a running
    /// save.
    pub fn loaded(&mut self, settings: DataSettings, asked: u64) {
        if let Some(settings) = self.sync.read(settings, asked, self.saving) {
            self.settings = settings;
        }
    }

    /// Starts an export or a restore step: the cards' line is cleared.
    pub fn sync_started(&mut self) {
        self.notice = None;
        self.sync_error = None;
    }

    /// `folder`'s path went to the clipboard.
    pub fn copied(&mut self, folder: Folder) {
        if let Some(i) = Folder::ALL.iter().position(|f| *f == folder) {
            self.copies[i] = self.copies[i].wrapping_add(1);
        }
    }
}
