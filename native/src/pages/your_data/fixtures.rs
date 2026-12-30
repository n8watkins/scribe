//! A fixture engine for the Your data page's proofs and tests: settings and
//! sizes kept in memory, never the real ones, and nothing opened, cleared,
//! exported or restored for real. A proof run (`--frame-proof`)
//! gets it instead of the real engine; every command it hears is written,
//! one per line, to its journal (`your-data-calls.txt` in the data folder),
//! so a proof can tell that a control reached the engine. Its backup is the
//! one today's fixture answers give (mock-ipc.js), so the two pages show the
//! same words.

use std::io::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

use scribe_core::error::CommandError;
use scribe_core::import::{ImportReport, TranscriptImportPreview};

use super::engine::{
    AudioRetention, Change, ChosenBackup, DataSettings, ExportFormat, ExportScope, FilesSize,
    Folder, Older, OlderEntries, PastWindow, Sizes, StorageSizes, YourDataEngine,
    default_export_name,
};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Where the fixture's save dialog "saves" an export.
pub const EXPORT_FOLDER: &str = "C:\\Users\\you\\Documents";

/// The settings of an install from before audio had its own time: everything
/// goes with the dictations, after 30 days.
pub fn old_install() -> DataSettings {
    DataSettings {
        keep_dictations: Some(30),
        keep_dictation_audio: AudioRetention::WithHistory,
        keep_note_audio: AudioRetention::WithHistory,
        ..DataSettings::default()
    }
}

/// `count` files of `kb` kilobytes together.
fn files(count: u64, kb: u64) -> FilesSize {
    FilesSize {
        files: count,
        bytes: kb * 1024,
    }
}

/// The space everything takes: "1.8 GB" of audio, "3 MB" of text and
/// "118 GB free on C:".
pub fn sizes() -> Sizes {
    Sizes {
        storage: StorageSizes {
            dictation_audio: files(1385, 1_800 * 1024),
            note_audio: files(24, 42 * 1024),
            other_audio: files(2, 900),
            failed_recordings: files(2, 300),
            text: files(2, 3 * 1024),
            models: files(3, 607 * 1024),
            logs: files(4, 12 * 1024),
            free_bytes: Some(118 * 1024 * 1024 * 1024),
        },
        drive: Some('C'),
    }
}

/// The longest texts the sizes can come to.
pub fn long_sizes() -> Sizes {
    let most = files(98_000, 888 * 1024 * 1024);
    Sizes {
        storage: StorageSizes {
            dictation_audio: most,
            note_audio: files(0, 0),
            other_audio: files(0, 0),
            failed_recordings: most,
            text: most,
            models: most,
            logs: most,
            free_bytes: Some(8_888 * 1024 * 1024 * 1024),
        },
        drive: Some('W'),
    }
}

/// The backup the fixture's open dialog "picks": twelve transcripts, two of
/// them already here, none older than the windows.
pub fn backup() -> ChosenBackup {
    ChosenBackup {
        file: TranscriptImportPreview {
            path: "C:\\Users\\you\\Documents\\scribe-export-2026-12-01.json".into(),
            file_name: "scribe-export-2026-12-01.json".into(),
            total: 12,
            notes: 3,
            dictations: 9,
            conflicts: 2,
            audio_paths_removed: 0,
            metadata_corrected: 0,
            fingerprint: "fixture-fingerprint".into(),
        },
        older: Older {
            dictations: 0,
            keep_dictations: Some(30),
            notes: 0,
            keep_notes: None,
        },
    }
}

/// What the fixture's dialogs answer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Dialogs {
    /// A file is chosen.
    #[default]
    Choose,
    /// The dialog is cancelled.
    Cancel,
}

/// Holds callers until it is opened (a dialog someone has not answered
/// yet, an engine call that takes long).
#[derive(Default)]
struct Gate {
    held: Mutex<bool>,
    opened: Condvar,
}

impl Gate {
    fn hold(&self, on: bool) {
        *lock(&self.held) = on;
        self.opened.notify_all();
    }

    fn pass(&self) {
        let mut held = lock(&self.held);
        while *held {
            held = self
                .opened
                .wait(held)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

pub struct FixtureYourData {
    settings: Mutex<DataSettings>,
    dialogs: Mutex<Dialogs>,
    /// The save and open dialogs stay open while held.
    dialog_gate: Gate,
    /// Every command waits while held.
    call_gate: Gate,
    /// "Clear history" waits while held; the other commands go on.
    clear_gate: Gate,
    /// The backup has no transcript that is already here.
    no_conflicts: Mutex<bool>,
    /// How many of the backup's dictations are older than the window.
    older: Mutex<u32>,
    /// What any shorter window would delete.
    past: Mutex<PastWindow>,
    /// The space everything takes, or why it cannot be read.
    sizes: Mutex<Result<Sizes, String>>,
    /// The sizes wait while held (they are read beside the other commands,
    /// so they are counted and not journaled).
    sizes_gate: Gate,
    sizes_read: AtomicU32,
    /// The next command fails with this message.
    fail_next: Mutex<Option<String>>,
    calls: Mutex<Vec<String>>,
    journal: Option<PathBuf>,
}

impl FixtureYourData {
    /// The defaults: history kept, all text forever, all audio 30 days,
    /// recordings saved.
    pub fn new(journal: Option<PathBuf>) -> Self {
        Self {
            settings: Mutex::new(DataSettings::default()),
            dialogs: Mutex::new(Dialogs::Choose),
            dialog_gate: Gate::default(),
            call_gate: Gate::default(),
            clear_gate: Gate::default(),
            no_conflicts: Mutex::new(false),
            older: Mutex::new(0),
            past: Mutex::new(PastWindow::default()),
            sizes: Mutex::new(Ok(sizes())),
            sizes_gate: Gate::default(),
            sizes_read: AtomicU32::new(0),
            fail_next: Mutex::new(None),
            calls: Mutex::new(Vec::new()),
            journal,
        }
    }

    pub fn set_settings(&self, settings: DataSettings) {
        *lock(&self.settings) = settings;
    }

    pub fn stored(&self) -> DataSettings {
        *lock(&self.settings)
    }

    pub fn set_dialogs(&self, dialogs: Dialogs) {
        *lock(&self.dialogs) = dialogs;
    }

    /// While true, the save and open dialogs stay open (their call is
    /// recorded, and answers once released).
    pub fn hold_dialogs(&self, on: bool) {
        self.dialog_gate.hold(on);
    }

    /// While true, every command waits before it is recorded.
    pub fn hold_calls(&self, on: bool) {
        self.call_gate.hold(on);
    }

    /// While true, "Clear history" waits before it is recorded.
    pub fn hold_clears(&self, on: bool) {
        self.clear_gate.hold(on);
    }

    pub fn set_no_conflicts(&self, none: bool) {
        *lock(&self.no_conflicts) = none;
    }

    pub fn set_older(&self, dictations: u32) {
        *lock(&self.older) = dictations;
    }

    pub fn set_past(&self, entries: u32, recordings: u32) {
        *lock(&self.past) = PastWindow {
            entries,
            recordings,
        };
    }

    /// What the next reads of the sizes answer: them, or this error.
    pub fn set_sizes(&self, sizes: Result<Sizes, &str>) {
        *lock(&self.sizes) = sizes.map_err(str::to_string);
    }

    /// While true, a read of the sizes waits.
    pub fn hold_sizes(&self, on: bool) {
        self.sizes_gate.hold(on);
    }

    /// How many times the sizes were asked for.
    pub fn sizes_read(&self) -> u32 {
        self.sizes_read.load(Ordering::SeqCst)
    }

    /// The next command fails with `message`.
    pub fn fail_next(&self, message: &str) {
        *lock(&self.fail_next) = Some(message.to_string());
    }

    pub fn calls(&self) -> Vec<String> {
        lock(&self.calls).clone()
    }

    fn record(&self, call: String) -> Result<(), CommandError> {
        self.call_gate.pass();
        log::info!("Fixture Your data engine: {call}");
        if let Some(path) = &self.journal {
            let written = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .and_then(|mut file| writeln!(file, "{call}"));
            if let Err(error) = written {
                log::warn!(
                    "The fixture Your data engine could not write {}: {error}",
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

    fn chosen(&self) -> bool {
        *lock(&self.dialogs) == Dialogs::Choose
    }
}

impl YourDataEngine for FixtureYourData {
    fn settings(&self) -> Result<DataSettings, CommandError> {
        self.record("settings".into())?;
        Ok(self.stored())
    }

    fn set(&self, change: Change) -> Result<DataSettings, CommandError> {
        // The setting changed first, then what is stored along with it.
        let patch = change.patch(&self.stored().to_settings());
        let along = patch
            .iter()
            .filter(|(key, _)| *key != change.key())
            .map(|(key, value)| format!(" {key}={value}"))
            .collect::<String>();
        self.record(format!("set {}={}{along}", change.key(), change.value()))?;
        let mut settings = lock(&self.settings);
        settings.apply(change);
        Ok(*settings)
    }

    fn past_window(&self, change: Change) -> Result<PastWindow, CommandError> {
        self.record(format!("past {}={}", change.key(), change.value()))?;
        Ok(*lock(&self.past))
    }

    fn sizes(&self) -> Result<Sizes, CommandError> {
        self.sizes_gate.pass();
        self.sizes_read.fetch_add(1, Ordering::SeqCst);
        lock(&self.sizes)
            .clone()
            .map_err(|message| CommandError::new("fixture_failure", message))
    }

    fn open(&self, folder: Folder) -> Result<(), CommandError> {
        self.record(format!("open {}", folder.key()))
    }

    fn clear_last_transcript(&self) -> Result<(), CommandError> {
        self.record("clear-last".into())
    }

    fn delete_audio(&self, _: chrono::DateTime<chrono::Utc>) -> Result<(), CommandError> {
        self.record("delete-audio".into())
    }

    fn clear_history(&self, _: chrono::DateTime<chrono::Utc>) -> Result<(), CommandError> {
        self.clear_gate.pass();
        self.record("clear-history".into())
    }

    fn delete_usage_stats(&self) -> Result<(), CommandError> {
        self.record("delete-usage-stats".into())
    }

    fn export(
        &self,
        scope: ExportScope,
        format: ExportFormat,
    ) -> Result<Option<String>, CommandError> {
        self.record(format!("export {} {}", scope.key(), format.key()))?;
        self.dialog_gate.pass();
        if !self.chosen() {
            return Ok(None);
        }
        let day = chrono::NaiveDate::from_ymd_opt(2026, 12, 8).expect("a day");
        Ok(Some(format!(
            "{EXPORT_FOLDER}\\{}",
            default_export_name(format, day)
        )))
    }

    fn preview_import(&self) -> Result<Option<ChosenBackup>, CommandError> {
        self.record("preview-import".into())?;
        self.dialog_gate.pass();
        if !self.chosen() {
            return Ok(None);
        }
        let mut preview = backup();
        if *lock(&self.no_conflicts) {
            preview.file.conflicts = 0;
        }
        preview.older.dictations = *lock(&self.older);
        Ok(Some(preview))
    }

    fn restore(
        &self,
        path: &str,
        replace_existing: bool,
        fingerprint: &str,
        older: OlderEntries,
    ) -> Result<ImportReport, CommandError> {
        // Said only when it was asked, as the dialog asks only then.
        let answer = match (*lock(&self.older), older) {
            (0, _) => "",
            (_, OlderEntries::KeepForever) => " older=keep",
            (_, OlderEntries::FollowWindow) => " older=window",
        };
        self.record(format!(
            "restore {path} replace={replace_existing} {fingerprint}{answer}"
        ))?;
        let conflicts = if *lock(&self.no_conflicts) { 0 } else { 2 };
        Ok(if replace_existing {
            ImportReport {
                imported: 12 - conflicts,
                skipped: 0,
                replaced: conflicts,
            }
        } else {
            ImportReport {
                imported: 12 - conflicts,
                skipped: conflicts,
                replaced: 0,
            }
        })
    }
}
