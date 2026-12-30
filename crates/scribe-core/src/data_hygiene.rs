//! Keeps Scribe's folders from collecting data nobody can see or delete.
//!
//! - The LocalDictate to Scribe rename copied the old data folder but left the
//!   database pointing into the old one; [`repair_rebrand_paths`] repoints
//!   those references at the identical copies and the old folder is removed
//!   once nothing refers to it.
//! - [`set_orphan_clips_aside`] moves clips no transcript points at into a
//!   dated folder of their own, which is deleted [`SET_ASIDE_FOR`] later.
//!   Clips older than the database itself are left where they are: a new
//!   database (a damaged one was moved away) says nothing about them.
//! - Temp recordings, "open in editor" copies and failed recordings are
//!   cleaned up by age, at startup and when the user clears history. A
//!   recording left half-written by a crash joins the failed recordings at
//!   startup (`recording_file::keep_interrupted_recordings`).
//! - The last "Nothing heard" recording goes at startup when it was kept for
//!   the last run only or is past the window of the dictations' audio
//!   ([`sweep_nothing_heard`], called in each shell's setup, not on the
//!   clean-up thread), and when the user clears history
//!   (`crate::nothing_heard`).
//! - Voice files, the copies of recordings "Copy audio" puts on the
//!   clipboard, go with their entry when the user deletes it, an hour after
//!   the copy when its recording goes on its own, and by age otherwise
//!   ([`sweep_voice_files`], `crate::voice_files`).
//!
//! Everything here is best-effort: a file that can't be removed is logged and
//! skipped, never an error that blocks startup.

use std::{
    collections::HashSet,
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use chrono::{DateTime, Utc};

use crate::{
    backend::BackendState, core::Core, db::made_since, error::CommandError, host::Host,
    nothing_heard::Cleared, rebrand::LogPaths, settings::AppSettings,
};

/// Temp recordings and segment WAVs older than this are leftovers from a
/// crash or an interrupted session.
const STALE_TEMP_AGE: Duration = Duration::from_secs(24 * 60 * 60);

/// A clip newer than this is never treated as orphaned: its transcript may be
/// in the middle of being saved while the sweep runs.
const ORPHAN_GRACE: Duration = Duration::from_secs(60 * 60);

/// How many days clips no transcript points at are kept, once set aside.
pub const SET_ASIDE_FOR: i64 = 30;

/// The folders Scribe writes to.
#[derive(Debug, Clone)]
pub struct DataDirs {
    /// `%APPDATA%\<identifier>`: database, clips, models, failed recordings.
    pub data_dir: PathBuf,
    /// `%LOCALAPPDATA%\<identifier>`: temp recordings, editor copies and
    /// voice files.
    pub cache_dir: PathBuf,
}

impl DataDirs {
    pub fn clips(&self) -> PathBuf {
        self.data_dir.join("clips")
    }

    /// Clips no transcript points at, in a folder per day they were moved
    /// ([`set_orphan_clips_aside`]).
    pub fn clips_set_aside(&self) -> PathBuf {
        self.data_dir.join("clips-set-aside")
    }

    pub fn failed_recordings(&self) -> PathBuf {
        self.data_dir.join("failed")
    }

    pub fn temp_recordings(&self) -> PathBuf {
        self.cache_dir.join("recordings")
    }

    /// Where "Open in editor" writes a transcript's text for the editor.
    pub fn editor_copies(&self) -> PathBuf {
        self.cache_dir.join("scribe-export")
    }

    pub fn editor_copy(&self, transcript_id: &str) -> PathBuf {
        self.editor_copies().join(format!("{}.txt", transcript_id))
    }
}

/// What a startup maintenance pass removed, for the log.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct SweepReport {
    pub files: usize,
    pub bytes: u64,
}

impl SweepReport {
    fn add(&mut self, other: SweepReport) {
        self.files += other.files;
        self.bytes += other.bytes;
    }
}

/// For each stored path inside `old_dir`, the same relative path inside
/// `new_dir` when a byte-identical copy exists there. Returns `(old, new)`
/// pairs; paths without an identical copy are left out, so they keep pointing
/// at the old folder and keep it from being deleted.
pub fn plan_rebrand_repoints(
    stored: &[String],
    old_dir: &Path,
    new_dir: &Path,
) -> Vec<(String, String)> {
    let mut seen = HashSet::new();
    let mut repoints = Vec::new();
    for path in stored {
        if !seen.insert(path.clone()) {
            continue;
        }
        let Some(relative) = relative_to(Path::new(path), old_dir) else {
            continue;
        };
        let candidate = new_dir.join(&relative);
        if files_identical(Path::new(path), &candidate) {
            repoints.push((path.clone(), candidate.to_string_lossy().into_owned()));
        }
    }
    repoints
}

/// True when any stored path still lives inside `dir`.
pub fn any_inside(stored: &[String], dir: &Path) -> bool {
    stored
        .iter()
        .any(|path| relative_to(Path::new(path), dir).is_some())
}

/// What the rebrand repair reports in the log.
enum RepairLine<'a> {
    Repointed(usize),
    Kept,
    Removed,
    NotRemoved(&'a std::io::Error),
}

/// A line of the rebrand repair's, naming the folders as `log_paths` says:
/// with [`LogPaths::Full`] the lines the Tauri shell has always written.
fn repair_line(
    line: RepairLine<'_>,
    log_paths: LogPaths,
    old_dir: &Path,
    new_dir: &Path,
) -> String {
    let full = log_paths == LogPaths::Full;
    match line {
        RepairLine::Repointed(changed) if full => format!(
            "Repointed {} references from {} to the copies in {}",
            changed,
            old_dir.display(),
            new_dir.display()
        ),
        RepairLine::Repointed(changed) => format!(
            "Repointed {changed} references from the old data folder to the copies in the data folder"
        ),
        RepairLine::Kept if full => format!(
            "Keeping the old data folder {}: Scribe still uses files in it",
            old_dir.display()
        ),
        RepairLine::Kept => {
            "Keeping the old data folder: Scribe still uses files in it".to_string()
        }
        RepairLine::Removed if full => format!(
            "Removed the old data folder {}; its contents were copied to {}",
            old_dir.display(),
            new_dir.display()
        ),
        RepairLine::Removed => {
            "Removed the old data folder; its contents were copied to the data folder".to_string()
        }
        RepairLine::NotRemoved(error) if full => format!(
            "Could not remove the old data folder {}: {}",
            old_dir.display(),
            error
        ),
        RepairLine::NotRemoved(error) => format!("Could not remove the old data folder: {error}"),
    }
}

/// Repoints the database's references from the pre-rename folder to the
/// copies in the current data folder, then deletes the old folder when the
/// copy step had finished (`migration_complete`) and nothing refers to it any
/// more. Safe to run on every launch. `log_paths` says how the log lines
/// name the two folders.
pub fn repair_rebrand_paths(
    state: &BackendState,
    old_dir: &Path,
    new_dir: &Path,
    migration_complete: bool,
    log_paths: LogPaths,
) -> Result<(), CommandError> {
    if !old_dir.is_dir() {
        return Ok(());
    }
    let line = |line| repair_line(line, log_paths, old_dir, new_dir);
    // Compare files without holding the database lock: model files are large.
    let stored = state.db()?.stored_file_paths()?;
    let repoints = plan_rebrand_repoints(&stored, old_dir, new_dir);
    if !repoints.is_empty() {
        let db = state.db()?;
        let changed = repoints
            .iter()
            .map(|(old, new)| db.replace_stored_path(old, new))
            .sum::<Result<usize, _>>()?;
        log::info!("{}", line(RepairLine::Repointed(changed)));
    }

    let stored = state.db()?.stored_file_paths()?;
    if any_inside(&stored, old_dir) {
        log::warn!("{}", line(RepairLine::Kept));
        return Ok(());
    }
    if !migration_complete {
        return Ok(());
    }
    match fs::remove_dir_all(old_dir) {
        Ok(()) => log::info!("{}", line(RepairLine::Removed)),
        Err(error) => log::warn!("{}", line(RepairLine::NotRemoved(&error))),
    }
    Ok(())
}

/// The WAV files of `clips_dir` whose file name no stored clip path uses,
/// with their modified time and size, skipping files modified after
/// `older_than` (a clip being saved right now is not an orphan yet).
fn orphan_clips(
    clips_dir: &Path,
    referenced: &[String],
    older_than: SystemTime,
) -> Vec<(PathBuf, SystemTime, u64)> {
    let names: HashSet<String> = referenced
        .iter()
        .filter_map(|path| file_name(path))
        .collect();
    let Ok(entries) = fs::read_dir(clips_dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let metadata = entry.metadata().ok().filter(|meta| meta.is_file())?;
            let modified = metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            (name.ends_with(".wav") && !names.contains(&name) && modified < older_than)
                .then(|| (entry.path(), modified, metadata.len()))
        })
        .collect()
}

/// Moves the clips no stored clip path uses (`referenced`) out of the clips
/// folder into the set-aside folder of `today`, skipping files modified after
/// `older_than`, and files from before the database was made (`database_made`,
/// when it is known), which it never knew: these stay where they are. A clip
/// that cannot be moved stays too. Returns what was moved.
pub fn set_orphan_clips_aside(
    dirs: &DataDirs,
    referenced: &[String],
    database_made: Option<SystemTime>,
    older_than: SystemTime,
    today: chrono::NaiveDate,
) -> SweepReport {
    let (orphans, unknown): (Vec<_>, Vec<_>) = orphan_clips(&dirs.clips(), referenced, older_than)
        .into_iter()
        .partition(|(_, modified, _)| database_made.is_none_or(|made| *modified >= made));
    if !unknown.is_empty() {
        log::info!(
            "Left {} clips from before this database was made where they are",
            unknown.len()
        );
    }
    let mut report = SweepReport::default();
    let folder = dirs.clips_set_aside().join(today.to_string());
    for (path, _, bytes) in orphans {
        let target = folder.join(path.file_name().unwrap_or_default());
        let moved = match target.try_exists() {
            Ok(false) => fs::create_dir_all(&folder).and_then(|()| fs::rename(&path, &target)),
            Ok(true) => Err(std::io::ErrorKind::AlreadyExists.into()),
            Err(error) => Err(error),
        };
        match moved {
            Ok(()) => report.add(SweepReport { files: 1, bytes }),
            Err(error) => log::warn!("Could not set {} aside: {}", path.display(), error),
        }
    }
    report
}

/// Deletes the set-aside clips moved [`SET_ASIDE_FOR`] days ago or earlier,
/// by the day in their folder's name (moving a clip keeps its own dates).
fn remove_old_set_aside(dirs: &DataDirs, today: chrono::NaiveDate) -> SweepReport {
    let mut report = SweepReport::default();
    let Ok(entries) = fs::read_dir(dirs.clips_set_aside()) else {
        return report;
    };
    for entry in entries.flatten() {
        let day = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<chrono::NaiveDate>().ok());
        if day.is_some_and(|day| (today - day).num_days() >= SET_ASIDE_FOR) {
            report.add(clear_files(&entry.path()));
            // Only when that left it empty.
            let _ = fs::remove_dir(entry.path());
        }
    }
    report
}

/// Deletes every clip no transcript points at, set aside or not: with "Clear
/// history", which is to leave no dictation's audio on this computer. A clip
/// that may be being saved right now stays.
fn remove_unknown_clips(dirs: &DataDirs, referenced: &[String], older_than: SystemTime) {
    for (path, _, _) in orphan_clips(&dirs.clips(), referenced, older_than) {
        if let Err(error) = fs::remove_file(&path) {
            log::warn!("Could not remove {}: {}", path.display(), error);
        }
    }
    let Ok(entries) = fs::read_dir(dirs.clips_set_aside()) else {
        return;
    };
    for entry in entries.flatten() {
        clear_files(&entry.path());
        let _ = fs::remove_dir(entry.path());
    }
    let _ = fs::remove_dir(dirs.clips_set_aside());
}

/// What the settings `after` would delete of the dictations, or of the notes:
/// entries past their window, and every recording past that of the audio. For
/// dictations these include the failed ones ([`expire_failed_recordings`]).
///
/// It takes the whole settings as they will be, not one timer, because one
/// change can store more than one ([`AppSettings::keep_audio_windows`]).
pub fn past_retention(
    state: &BackendState,
    notes: bool,
    after: &AppSettings,
) -> Result<crate::db::PastWindow, CommandError> {
    let windows = after.retention_windows();
    let mut past = state.db()?.past(notes, &windows)?;
    if !notes {
        past.recordings += failed_past(state.dirs(), windows.dictation_audio);
    }
    Ok(past)
}

/// How many failed recordings are older than `window`.
fn failed_past(dirs: &DataDirs, window: Option<u16>) -> u32 {
    let Some(cutoff) = failed_cutoff(window) else {
        return 0;
    };
    let failed = fs::read_dir(dirs.failed_recordings())
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|entry| entry.metadata().ok())
                .filter(|meta| meta.is_file() && meta.modified().is_ok_and(|at| at < cutoff))
                .count()
        })
        .unwrap_or(0);
    u32::try_from(failed).unwrap_or(u32::MAX)
}

/// When a failed recording past `window` was last written at the latest; none
/// goes while the audio is kept forever.
fn failed_cutoff(window: Option<u16>) -> Option<SystemTime> {
    let days = u64::from(window?);
    Some(SystemTime::now() - Duration::from_secs(days * 24 * 60 * 60))
}

/// Deletes the failed recordings older than `window`, the time dictations'
/// audio is kept: at each start, and at once when the person makes it
/// shorter.
pub(crate) fn expire_failed_recordings(dirs: &DataDirs, window: Option<u16>) -> SweepReport {
    failed_cutoff(window)
        .map(|cutoff| remove_files_older_than(&dirs.failed_recordings(), cutoff))
        .unwrap_or_default()
}

/// Deletes every file under `dir` (recursively) last modified before
/// `older_than`.
pub fn remove_files_older_than(dir: &Path, older_than: SystemTime) -> SweepReport {
    remove_files_where(dir, true, |_, modified| modified < older_than)
}

/// Deletes every file directly inside `dir`.
pub fn clear_files(dir: &Path) -> SweepReport {
    remove_files_where(dir, false, |_, _| true)
}

/// The startup sweep of the last "Nothing heard" recording: one kept for the
/// last run only goes at once, a saved one past the History window or once
/// the settings no longer allow saving it, and half-kept leftovers go. Every
/// shell calls this in its setup, before any command or dictation can read
/// or keep a recording (it must not run later on the clean-up thread, where
/// it could remove a recording this run just kept).
pub fn sweep_nothing_heard(state: &BackendState) {
    let dirs = state.dirs();
    match state.db().and_then(|db| db.get_settings()) {
        Ok(settings) => crate::nothing_heard::sweep(dirs, &settings),
        Err(error) => {
            log::warn!(
                "Settings unreadable for the \"Nothing heard\" sweep ({}); removing any kept recording",
                error.message
            );
            crate::nothing_heard::forget(dirs);
        }
    }
}

/// Runs once per launch on a background thread: rebrand repair, the
/// assistants' activity of more than 30 days ago, failed recordings past the
/// retention window, orphaned clips, stale temp recordings and leftover
/// editor copies.
pub fn run_startup_maintenance(
    state: &BackendState,
    pre_rebrand_dir: Option<PathBuf>,
    migration_complete: bool,
) {
    run_startup_maintenance_logged(state, pre_rebrand_dir, migration_complete, LogPaths::Full);
}

/// The line saying recordings interrupted by a crash were kept, naming the
/// folder as `log_paths` says.
fn interrupted_line(count: usize, log_paths: LogPaths, failed_dir: &Path) -> String {
    match log_paths {
        LogPaths::Full => format!(
            "Kept {count} recording(s) interrupted by a crash in {}",
            failed_dir.display()
        ),
        LogPaths::ByKind => {
            format!(
                "Kept {count} recording(s) interrupted by a crash in the failed recordings folder"
            )
        }
    }
}

/// [`run_startup_maintenance`], with the rebrand repair's log lines and the
/// line about recordings interrupted by a crash naming the folders as
/// `log_paths` says.
pub fn run_startup_maintenance_logged(
    state: &BackendState,
    pre_rebrand_dir: Option<PathBuf>,
    migration_complete: bool,
    log_paths: LogPaths,
) {
    let dirs = state.dirs().clone();

    if let Some(old_dir) = pre_rebrand_dir {
        if let Err(error) = repair_rebrand_paths(
            state,
            &old_dir,
            &dirs.data_dir,
            migration_complete,
            log_paths,
        ) {
            log::warn!("Could not repair pre-rename paths: {}", error.message);
        }
    }

    let old_assistants = state
        .db()
        .and_then(|db| db.forget_old_assistants(Utc::now()));
    if let Err(error) = old_assistants {
        log::warn!(
            "Could not remove the assistants' old activity: {}",
            error.message
        );
    }

    let now = SystemTime::now();
    let mut removed = SweepReport::default();

    match state.db().and_then(|db| db.get_settings()) {
        Ok(settings) => {
            let window = settings.retention_windows().dictation_audio;
            removed.add(expire_failed_recordings(&dirs, window));
        }
        Err(error) => log::warn!("Skipping failed-recording retention: {}", error.message),
    }

    let today = chrono::Local::now().date_naive();
    let known = state
        .db()
        .and_then(|db| Ok((db.referenced_clip_paths()?, db.created_at()?)));
    match known {
        Ok((referenced, made)) => {
            let aside = set_orphan_clips_aside(
                &dirs,
                &referenced,
                made.map(SystemTime::from),
                now - ORPHAN_GRACE,
                today,
            );
            if aside.files > 0 {
                log::info!(
                    "Set {} clips no transcript points at aside ({} MB); they are deleted in {SET_ASIDE_FOR} days",
                    aside.files,
                    aside.bytes / 1_000_000
                );
            }
        }
        Err(error) => log::warn!("Skipping the orphaned-clip sweep: {}", error.message),
    }
    removed.add(remove_old_set_aside(&dirs, today));

    // A recording that was being made when Scribe crashed or was killed:
    // kept with the failed recordings (and pruned with them), before the
    // stale temp files go.
    let active = state
        .audio()
        .ok()
        .and_then(|audio| audio.active_session_id().map(str::to_owned));
    let interrupted = crate::recording_file::keep_interrupted_recordings(
        &dirs.temp_recordings(),
        &dirs.data_dir,
        active.as_deref(),
        state.started(),
    );
    if interrupted > 0 {
        log::warn!(
            "{}",
            interrupted_line(interrupted, log_paths, &dirs.failed_recordings())
        );
        crate::dictation::forget_clips_never_moved(state);
    }
    // Never a recording still marked as waiting for its result, nor its
    // marker: it is the only copy of what was said, and one that could not
    // join the failed recordings just now is kept by a later start.
    removed.add(remove_files_where(
        &dirs.temp_recordings(),
        true,
        |path, modified| {
            modified < now - STALE_TEMP_AGE && !crate::recording_file::is_waiting(path)
        },
    ));
    removed.add(clear_files(&dirs.editor_copies()));
    sweep_voice_files(state);

    if removed.files > 0 {
        log::info!(
            "Startup cleanup removed {} files ({} MB)",
            removed.files,
            removed.bytes / 1_000_000
        );
    }
}

// Deleting an entry, "Clear history", "Clear notes", clearing the Last
// Transcript Buffer and saving a combined transcript, shared by both shells.
// Each lets go of the database before it touches the kept "Nothing heard"
// recording or the voice files (the lock order rule at `nothing_heard::LOCK`).

/// The voice files' clean-up (`crate::voice_files`): at startup, after every
/// save (which may have deleted recordings past their window, or with History
/// off the last one) and before a new copy.
pub(crate) fn sweep_voice_files(state: &BackendState) {
    if !crate::voice_files::any(state.dirs()) {
        return;
    }
    // Read, and the database let go of, before the voice files' lock.
    let with_recordings = state.db().and_then(|db| db.ids_with_recordings());
    if let Err(error) = &with_recordings {
        log::warn!(
            "Keeping the audio copies whose recording may be gone: {}",
            error.message
        );
    }
    let removed = crate::voice_files::sweep(state.dirs(), with_recordings.ok().as_deref());
    if removed > 0 {
        log::info!("Removed the audio copies of {removed} entries");
    }
}

/// Changes one entry's text, and has the old words leave the GitHub backup. A
/// voice file named after the old text goes, at once or when it is no longer
/// just copied.
pub fn update_transcript(
    core: &Core,
    id: &str,
    text: &str,
) -> Result<crate::transcript::Transcript, CommandError> {
    let updated = change_entry(core.backend(), id, text)?;
    core.note_sync().notify();
    Ok(updated)
}

fn change_entry(
    state: &BackendState,
    id: &str,
    text: &str,
) -> Result<crate::transcript::Transcript, CommandError> {
    let updated = state.db()?.update_transcript(id, text)?;
    crate::voice_files::text_changed(state.dirs(), &updated);
    Ok(updated)
}

/// What would come of making a dictation a note, or a note a dictation
/// ([`set_kind`]), that the user is to know before. All empty when nothing
/// would be lost by it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KindChange {
    /// When the other kind's timer deletes the entry, if it would now stay
    /// longer or for good. In the past when that is with the next dictation.
    pub deleted: Option<DateTime<Utc>>,
    /// The same for its audio alone, when that goes before the entry.
    pub audio_deleted: Option<DateTime<Utc>>,
    /// It is in the GitHub backup, which does not have the other kind.
    pub leaves_backup: bool,
}

impl KindChange {
    /// For `entry`, with these settings.
    pub fn of(entry: &crate::transcript::Transcript, settings: &AppSettings) -> Self {
        let windows = settings.retention_windows();
        let end = |days: Option<u16>| {
            let days = chrono::Duration::days(days?.into());
            entry.created_at.checked_add_signed(days)
        };
        // When the text goes, and the audio, which is never after it.
        let ends = |note: bool| {
            if note {
                (end(windows.notes), end(windows.note_audio))
            } else {
                (end(windows.dictations), end(windows.dictation_audio))
            }
        };
        let sooner = |then: Option<DateTime<Utc>>, now: Option<DateTime<Utc>>| {
            then.filter(|then| now.is_none_or(|now| *then < now))
        };
        let (text_now, audio_now) = ends(entry.is_note);
        let (text_then, audio_then) = ends(!entry.is_note);
        let backed_up = |note: bool| {
            let is_on = if note {
                settings.github_sync_enabled
            } else {
                settings.github_sync_all_transcripts
            };
            is_on && !settings.github_repo.trim().is_empty()
        };
        Self {
            deleted: sooner(text_then, text_now),
            audio_deleted: sooner(audio_then, audio_now)
                .filter(|_| entry.audio_path.is_some() && audio_then != text_then),
            leaves_backup: backed_up(entry.is_note) && !backed_up(!entry.is_note),
        }
    }

    pub fn is_nothing(&self) -> bool {
        *self == Self::default()
    }
}

/// Makes one entry a note, or a dictation, and answers it as it is then: with
/// a new id when it needs one ([`crate::db::Database::set_kind`]). It moves to
/// the other files of the GitHub backup.
pub fn set_kind(
    core: &Core,
    id: &str,
    note: bool,
) -> Result<crate::transcript::Transcript, CommandError> {
    let updated = change_kind(core.backend(), id, note)?;
    core.note_sync().notify();
    Ok(updated)
}

fn change_kind(
    state: &BackendState,
    id: &str,
    note: bool,
) -> Result<crate::transcript::Transcript, CommandError> {
    let updated = state.db()?.set_kind(id, note)?;
    let dirs = state.dirs();
    crate::voice_files::kind_changed(dirs, id, !note);
    if updated.id != id {
        // So that it still goes with the entry. Mostly there is none.
        let _ = fs::rename(dirs.editor_copy(id), dirs.editor_copy(&updated.id));
    }
    Ok(updated)
}

/// Deletes one entry with its recording, and what other apps were given of
/// it: the plain-text copy "Open in editor" made, and its voice files. It
/// leaves the GitHub backup too.
pub fn delete_transcript(core: &Core, id: &str) -> Result<(), CommandError> {
    delete_entry(core.backend(), id)?;
    core.note_sync().notify();
    Ok(())
}

fn delete_entry(state: &BackendState, id: &str) -> Result<(), CommandError> {
    state.db()?.delete_transcript(id)?;
    let _ = fs::remove_file(state.dirs().editor_copy(id));
    crate::voice_files::forget(state.dirs(), id);
    Ok(())
}

/// Deletes several entries as [`delete_transcript`] deletes one, and has them
/// leave the GitHub backup in one go. One that is already gone is no error.
/// Stops at the first that fails; those before it are deleted. Blocks; call
/// it off the main thread.
pub fn delete_transcripts(core: &Core, ids: &[String]) -> Result<(), CommandError> {
    let deleted = ids
        .iter()
        .try_for_each(|id| delete_entry(core.backend(), id));
    core.note_sync().notify();
    deleted
}

/// Deletes the recordings of these entries (dictations or notes) and keeps
/// their text: as after the audio's timer, but on the user's word, so their
/// voice files go at once too. Answers how many had a recording; an entry
/// without one, or that is gone, is no error.
///
/// The backup from before the native switch holds no audio, so it stays.
pub fn delete_audio(state: &BackendState, ids: &[String]) -> Result<usize, CommandError> {
    let mut deleted = state.db()?.delete_audio(ids)?;
    if let Some(path) = state.take_unsaved_audio(|unsaved| ids.contains(&unsaved.id)) {
        let _ = fs::remove_file(path);
        deleted += 1;
    }
    for id in ids {
        crate::voice_files::forget(state.dirs(), id);
    }
    Ok(deleted)
}

/// Deletes the audio of every dictation, as the user agreed to it at
/// `confirmed` ([`clear_history_confirmed`]: what was made meanwhile stays),
/// and keeps every text. Notes keep their audio.
///
/// It takes the recordings "Clear history" takes: also those that belong to
/// no entry, which are the failed ones, a kept "Nothing heard" one that is
/// not a note's, and clips no entry points at. Nothing says whether a failed
/// recording was meant as a note, so all of those go.
pub fn delete_dictation_audio_confirmed(
    state: &BackendState,
    confirmed: DateTime<Utc>,
) -> Result<(), CommandError> {
    state.db()?.delete_all_audio_confirmed(false, confirmed)?;
    if let Some(path) =
        state.take_unsaved_audio(|unsaved| !made_since(unsaved.created_at, confirmed))
    {
        let _ = fs::remove_file(path);
    }
    let dirs = state.dirs();
    remove_files_where(&dirs.failed_recordings(), false, |_, modified| {
        !made_since(modified.into(), confirmed)
    });
    crate::nothing_heard::forget_confirmed(dirs, Cleared::Dictation, confirmed);
    clear_voice_files(state, false);
    let kept = state.db()?.referenced_clip_paths()?;
    remove_unknown_clips(dirs, &kept, SystemTime::now() - ORPHAN_GRACE);
    Ok(())
}

/// Deletes the audio of every note, as the user agreed to it at `confirmed`,
/// and keeps every text: the recordings "Clear notes" takes. Dictations keep
/// their audio, and so do recordings that belong to no entry.
pub fn delete_notes_audio_confirmed(
    state: &BackendState,
    confirmed: DateTime<Utc>,
) -> Result<(), CommandError> {
    state.db()?.delete_all_audio_confirmed(true, confirmed)?;
    crate::nothing_heard::forget_confirmed(state.dirs(), Cleared::Note, confirmed);
    clear_voice_files(state, true);
    Ok(())
}

/// Clears the Last Transcript Buffer: a dictation that could not be saved
/// and the saved one (`clear_last_transcript`, the native Home page's Clear).
/// History keeps its rows; the voice files of a dictation that is in no
/// History go, as its recording does.
pub fn clear_last_transcript(state: &BackendState) -> Result<(), CommandError> {
    let unsaved = state.last_transcript().ok().flatten();
    state.set_unsaved_last_transcript(None);
    let gone = {
        let db = state.db()?;
        let saved = db.get_last_transcript().ok().flatten();
        db.clear_last_transcript()?;
        let mut gone = Vec::new();
        for last in unsaved.into_iter().chain(saved) {
            if db.get_transcript_by_id(&last.id)?.is_none() {
                gone.push(last.id);
            }
        }
        gone
    };
    for id in gone {
        crate::voice_files::forget(state.dirs(), &id);
    }
    Ok(())
}

/// "Clear history": the History rows and everything that still holds a copy
/// of them: the Last Transcript Buffer, failed recordings, the last "Nothing
/// heard" recording, editor copies and the dictations' voice files; then
/// compacts the database. Notes are kept.
pub fn clear_history(state: &BackendState) -> Result<(), CommandError> {
    clear_history_confirmed(state, Utc::now())
}

/// [`clear_history`] as the user agreed to it at `confirmed`. A clear can
/// wait (for its thread, for the database); what was made meanwhile stays.
pub fn clear_history_confirmed(
    state: &BackendState,
    confirmed: DateTime<Utc>,
) -> Result<(), CommandError> {
    state.forget_unsaved_confirmed(confirmed);
    {
        let db = state.db()?;
        db.clear_confirmed(false, confirmed)?;
        db.clear_last_transcript_confirmed(confirmed)?;
    }
    clear_history_files(state.dirs(), confirmed);
    clear_voice_files(state, false);
    let notes_clips = state.db()?.referenced_clip_paths()?;
    remove_unknown_clips(state.dirs(), &notes_clips, SystemTime::now() - ORPHAN_GRACE);
    state.db()?.vacuum()
}

/// The files "Clear history" removes, but for the voice files.
fn clear_history_files(dirs: &DataDirs, confirmed: DateTime<Utc>) {
    let cleared = |_: &Path, modified: SystemTime| !made_since(modified.into(), confirmed);
    remove_files_where(&dirs.failed_recordings(), false, cleared);
    crate::nothing_heard::forget_confirmed(dirs, Cleared::Any, confirmed);
    remove_files_where(&dirs.editor_copies(), false, cleared);
}

/// The dictations' or the notes' voice files, after a clear removed the
/// entries: all but those of entries the clear left. The copy of an entry it
/// took goes even when that copy was made while the clear waited.
fn clear_voice_files(state: &BackendState, notes: bool) {
    // From here on only an entry that stays can be copied; one copied after
    // the look below is spared by its time.
    let cleared = SystemTime::now();
    let unsaved = state
        .last_transcript()
        .ok()
        .flatten()
        .filter(|last| last.audio_path.is_some())
        .map(|last| last.id);
    let with_recordings = state.db().and_then(|db| db.ids_with_recordings());
    let mut stay = with_recordings.unwrap_or_else(|error| {
        // The user asked to delete them, so they go. A recording that stays
        // can be copied again.
        log::warn!("Clearing every audio copy: {}", error.message);
        Vec::new()
    });
    stay.extend(unsaved);
    crate::voice_files::forget_kind(state.dirs(), notes, &stay, cleared);
}

/// "Clear notes": the notes with their voice files, and a kept "Nothing
/// heard" recording that was a note; then compacts the database.
pub fn clear_notes(state: &BackendState) -> Result<(), CommandError> {
    clear_notes_confirmed(state, Utc::now())
}

/// [`clear_notes`] as the user agreed to it at `confirmed`
/// ([`clear_history_confirmed`]).
pub fn clear_notes_confirmed(
    state: &BackendState,
    confirmed: DateTime<Utc>,
) -> Result<(), CommandError> {
    state.db()?.clear_confirmed(true, confirmed)?;
    crate::nothing_heard::forget_confirmed(state.dirs(), Cleared::Note, confirmed);
    clear_voice_files(state, true);
    state.db()?.vacuum()
}

/// Restores a backup's entries, doing with those older than their window as
/// `older` says, and tells every window when a window became Forever for it.
/// The words they replaced leave the GitHub backup, and they go there.
/// Blocks; call it off the main thread.
pub fn restore_backup(
    core: &Core,
    transcripts: &[crate::transcript::Transcript],
    replace_existing: bool,
    older: crate::db::OlderEntries,
) -> Result<crate::import::ImportReport, CommandError> {
    let state = core.backend();
    // The restore may store a setting.
    let _guard = crate::settings_store::lock(state.settings_writes());
    let (report, before, after) = {
        let mut db = state.db()?;
        let before = db.get_settings()?;
        let report = db.restore_transcripts_with(transcripts, replace_existing, older)?;
        (report, before, db.get_settings()?)
    };
    if before != after {
        crate::settings_store::emit_changed(core.host().as_ref(), &after);
    }
    if report.imported + report.replaced > 0 {
        core.note_sync().notify();
    }
    Ok(report)
}

/// Saves `text` as a new History entry and the Last Transcript Buffer, as a
/// dictation is saved; the save trims History to its windows, and a saved
/// "Nothing heard" recording follows that of the dictations' audio.
pub fn save_combined_transcript(
    state: &BackendState,
    text: impl Into<String>,
) -> Result<crate::transcript::Transcript, CommandError> {
    let mut transcript = crate::transcript::Transcript::new_last_buffer(text, None, None, None)
        .ok_or_else(|| {
            CommandError::new(
                "empty_transcript",
                "Cannot save an empty combined transcript.",
            )
        })?;
    transcript.origin = Some(crate::transcript::TranscriptOrigin::Combined);
    let settings = {
        let db = state.db()?;
        let settings = db.get_settings()?;
        db.save_last_transcript_with_history(&transcript, settings.history_enabled)?;
        settings
    };
    crate::nothing_heard::expire(state.dirs(), settings.retention_windows().dictation_audio);
    sweep_voice_files(state);
    Ok(transcript)
}

fn remove_files_where(
    dir: &Path,
    recursive: bool,
    mut matches: impl FnMut(&Path, SystemTime) -> bool,
) -> SweepReport {
    remove_files_matching(dir, recursive, &mut matches)
}

fn remove_files_matching(
    dir: &Path,
    recursive: bool,
    matches: &mut dyn FnMut(&Path, SystemTime) -> bool,
) -> SweepReport {
    let mut report = SweepReport::default();
    let Ok(entries) = fs::read_dir(dir) else {
        return report;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if metadata.is_dir() {
            if recursive {
                report.add(remove_files_matching(&path, true, matches));
            }
            continue;
        }
        let modified = metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        if !matches(&path, modified) {
            continue;
        }
        match fs::remove_file(&path) {
            Ok(()) => {
                report.files += 1;
                report.bytes += metadata.len();
            }
            Err(error) => log::warn!("Could not remove {}: {}", path.display(), error),
        }
    }
    report
}

/// `path` relative to `dir`, compared case-insensitively because Windows
/// paths are, and stored paths may differ from the current folder in case.
pub(crate) fn relative_to(path: &Path, dir: &Path) -> Option<PathBuf> {
    if let Ok(relative) = path.strip_prefix(dir) {
        return (!relative.as_os_str().is_empty()).then(|| relative.to_path_buf());
    }
    let path_text = path.to_string_lossy().replace('/', "\\").to_lowercase();
    let dir_text = dir.to_string_lossy().replace('/', "\\").to_lowercase();
    let dir_text = dir_text.trim_end_matches('\\');
    let rest = path_text.strip_prefix(dir_text)?.strip_prefix('\\')?;
    if rest.is_empty() {
        return None;
    }
    // Take the relative part from the original string to keep its case.
    let original = path.to_string_lossy();
    let start = original.len() - rest.len();
    Some(PathBuf::from_iter(original[start..].split(['\\', '/'])))
}

fn file_name(path: &str) -> Option<String> {
    path.rsplit(['\\', '/'])
        .next()
        .filter(|name| !name.is_empty())
        .map(str::to_string)
}

/// Same size and same bytes. Streams in chunks so large model files never
/// load into memory at once.
pub(crate) fn files_identical(a: &Path, b: &Path) -> bool {
    let (Ok(meta_a), Ok(meta_b)) = (fs::metadata(a), fs::metadata(b)) else {
        return false;
    };
    if !meta_a.is_file() || !meta_b.is_file() || meta_a.len() != meta_b.len() {
        return false;
    }
    let (Ok(mut file_a), Ok(mut file_b)) = (fs::File::open(a), fs::File::open(b)) else {
        return false;
    };
    let mut buffer_a = vec![0_u8; 1 << 20];
    let mut buffer_b = vec![0_u8; 1 << 20];
    loop {
        let Ok(read) = file_a.read(&mut buffer_a) else {
            return false;
        };
        if read == 0 {
            return true;
        }
        if file_b.read_exact(&mut buffer_b[..read]).is_err() || buffer_a[..read] != buffer_b[..read]
        {
            return false;
        }
    }
}

/// The directory Scribe treats as its data root: the user-chosen `data_dir`
/// when set, otherwise the OS app-data directory. Existing data is never moved
/// when this changes; only future data lands in the new location.
pub fn effective_data_dir(core: &Core) -> PathBuf {
    effective_data_dir_from(core.backend())
}

/// The user-chosen data folder stored in `state`'s settings when set (and
/// not blank), otherwise the app data folder `state` writes into
/// (`DataDirs::data_dir`, the folder Tauri resolved at startup).
fn effective_data_dir_from(state: &BackendState) -> PathBuf {
    if let Some(custom) = state
        .db()
        .ok()
        .and_then(|db| db.get_settings().ok())
        .and_then(|settings| settings.data_dir)
    {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    state.dirs().data_dir.clone()
}

/// The directory the shell's logger writes rotating log files to
/// (`scribe_desktop::logging`, in Tauri's `app_log_dir()` as
/// tauri-plugin-log did). Unlike the data/models folders this is
/// always the OS log dir and is not affected by the custom data_dir setting.
/// `DataDirs` has no log folder, so this is the host's (`Paths::log_dir`).
pub fn logs_dir(host: &dyn Host) -> PathBuf {
    host.paths().log_dir().to_path_buf()
}

/// The folder where audio from a dictation whose transcription failed is
/// quarantined so it isn't lost. This deliberately mirrors the location used by
/// dictation::quarantine_failed_recording — the OS app-data dir's `failed/`
/// subfolder, *not* the custom data_dir — so "Open" always lands on the real
/// quarantine folder rather than an empty one. It is the folder the backend's
/// `DataDirs` name, which "Clear history" and retention delete from.
pub fn failed_recordings_dir(core: &Core) -> PathBuf {
    core.backend().dirs().failed_recordings()
}

/// Creates `dir` when missing and opens it in the system file manager.
pub fn open_folder(host: &dyn Host, dir: PathBuf) -> Result<(), CommandError> {
    std::fs::create_dir_all(&dir).map_err(|error| {
        CommandError::new(
            "open_folder_failed",
            format!("Could not create folder {}. {}", dir.display(), error),
        )
    })?;

    host.open_path(&dir).map_err(|error| {
        CommandError::new(
            "open_folder_failed",
            format!("Could not open folder {}. {}", dir.display(), error),
        )
    })
}

/// Writes transcript `id`'s text to its "open in editor" copy (in the
/// backend's `DataDirs`, which "Clear history" and the startup clean-up
/// delete from) and opens it with the system's default text app (the
/// `open_transcript_externally` command).
pub fn open_transcript_externally(core: &Core, id: &str) -> Result<(), CommandError> {
    open_editor_copy(core.backend(), core.host().as_ref(), id)
}

/// The body of [`open_transcript_externally`], over the parts it uses.
fn open_editor_copy(state: &BackendState, host: &dyn Host, id: &str) -> Result<(), CommandError> {
    let transcript = state
        .db()?
        .get_transcript_by_id(id)?
        .ok_or_else(|| CommandError::new("transcript_not_found", "Transcript was not found."))?;

    let export_dir = state.dirs().editor_copies();
    fs::create_dir_all(&export_dir).map_err(|error| {
        CommandError::new(
            "transcript_export_failed",
            format!(
                "Could not create export folder {}. {}",
                export_dir.display(),
                error
            ),
        )
    })?;

    let path = state.dirs().editor_copy(id);
    fs::write(&path, transcript.text.as_bytes()).map_err(|error| {
        CommandError::new(
            "transcript_export_failed",
            format!(
                "Could not write transcript file {}. {}",
                path.display(),
                error
            ),
        )
    })?;

    host.open_path(&path).map_err(|error| {
        CommandError::new(
            "transcript_open_failed",
            format!(
                "Could not open transcript file {}. {}",
                path.display(),
                error
            ),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Database;
    use crate::settings::AudioRetention;
    use crate::transcript::Transcript;

    fn write(path: &Path, bytes: &[u8]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    fn state_with(db: Database, root: &Path) -> BackendState {
        BackendState::new(
            db,
            root.join("cache").join("recordings"),
            DataDirs {
                data_dir: root.join("data"),
                cache_dir: root.join("cache"),
            },
        )
    }

    fn insert_with_audio(db: &Database, text: &str, audio: &str) -> Transcript {
        let mut transcript = Transcript::new_last_buffer(text, None, None, None).unwrap();
        transcript.audio_path = Some(audio.to_string());
        db.save_last_transcript(&transcript).unwrap();
        transcript
    }

    #[test]
    fn plan_only_repoints_identical_copies() {
        let root = tempfile::tempdir().unwrap();
        let old = root.path().join("com.natkins.localdictate");
        let new = root.path().join("com.natkins.scribe");
        write(&old.join("clips/a.wav"), b"same");
        write(&new.join("clips/a.wav"), b"same");
        write(&old.join("clips/b.wav"), b"old");
        write(&new.join("clips/b.wav"), b"new");
        write(&old.join("clips/c.wav"), b"only old");
        let stored = vec![
            old.join("clips/a.wav").to_string_lossy().into_owned(),
            old.join("clips/b.wav").to_string_lossy().into_owned(),
            old.join("clips/c.wav").to_string_lossy().into_owned(),
            new.join("clips/a.wav").to_string_lossy().into_owned(),
        ];

        let plan = plan_rebrand_repoints(&stored, &old, &new);

        assert_eq!(
            plan,
            vec![(
                old.join("clips/a.wav").to_string_lossy().into_owned(),
                new.join("clips/a.wav").to_string_lossy().into_owned()
            )]
        );
    }

    #[test]
    fn relative_to_matches_windows_paths_case_insensitively() {
        let dir = Path::new(r"C:\Users\you\AppData\Roaming\com.natkins.localdictate");
        let path =
            Path::new(r"c:\users\you\appdata\roaming\COM.NATKINS.LOCALDICTATE\clips\Tx_1.wav");
        assert_eq!(
            relative_to(path, dir),
            Some(PathBuf::from_iter(["clips", "Tx_1.wav"]))
        );
        assert_eq!(relative_to(dir, dir), None);
        assert_eq!(
            relative_to(
                Path::new(r"C:\Users\you\AppData\Roaming\com.natkins.localdictate2\x.wav"),
                dir
            ),
            None
        );
    }

    #[test]
    fn repair_repoints_models_clips_and_buffer_then_removes_the_old_folder() {
        let root = tempfile::tempdir().unwrap();
        let old = root.path().join("com.natkins.localdictate");
        let new = root.path().join("data");
        let old_model = old.join("models/ggml-base.en.bin");
        let old_clip = old.join("clips/tx_1.wav");
        write(&old_model, b"model bytes");
        write(&new.join("models/ggml-base.en.bin"), b"model bytes");
        write(&old_clip, b"clip bytes");
        write(&new.join("clips/tx_1.wav"), b"clip bytes");
        write(&old.join("localdictate.sqlite3"), b"old db");

        let db = Database::in_memory().unwrap();
        db.upsert_model_record(&crate::models::ModelRecord {
            id: "base.en".to_string(),
            name: "Base English".to_string(),
            filename: "ggml-base.en.bin".to_string(),
            local_path: Some(old_model.to_string_lossy().into_owned()),
            size_bytes: Some(11),
            status: crate::models::ModelStatus::Selected,
            checksum: None,
            selected: true,
            downloaded_at: None,
        })
        .unwrap();
        insert_with_audio(&db, "a dictation", &old_clip.to_string_lossy());
        let state = state_with(db, root.path());

        repair_rebrand_paths(&state, &old, &new, true, LogPaths::Full).unwrap();

        let stored = state.db().unwrap().stored_file_paths().unwrap();
        assert!(!any_inside(&stored, &old));
        assert!(stored
            .iter()
            .any(|path| path == &new.join("models/ggml-base.en.bin").to_string_lossy()));
        let buffer = state.db().unwrap().get_last_transcript().unwrap().unwrap();
        assert_eq!(
            buffer.audio_path.as_deref(),
            Some(new.join("clips/tx_1.wav").to_string_lossy().as_ref())
        );
        assert!(!old.exists(), "old folder is removed once unreferenced");

        // A second run is a no-op.
        repair_rebrand_paths(&state, &old, &new, true, LogPaths::ByKind).unwrap();
    }

    #[test]
    fn repair_keeps_the_old_folder_while_anything_still_points_into_it() {
        let root = tempfile::tempdir().unwrap();
        let old = root.path().join("com.natkins.localdictate");
        let new = root.path().join("data");
        let old_clip = old.join("clips/tx_1.wav");
        write(&old_clip, b"only here");
        let db = Database::in_memory().unwrap();
        insert_with_audio(&db, "a dictation", &old_clip.to_string_lossy());
        let state = state_with(db, root.path());

        repair_rebrand_paths(&state, &old, &new, true, LogPaths::ByKind).unwrap();

        assert!(old_clip.exists());
    }

    #[test]
    fn repair_lines_name_folders_by_kind_or_keep_the_full_paths() {
        let old = Path::new("/home/someone/appdata/com.natkins.localdictate");
        let new = Path::new("/home/someone/appdata/com.natkins.scribe");
        let error = std::io::Error::other("denied");
        let lines = |log_paths| {
            [
                repair_line(RepairLine::Repointed(2), log_paths, old, new),
                repair_line(RepairLine::Kept, log_paths, old, new),
                repair_line(RepairLine::Removed, log_paths, old, new),
                repair_line(RepairLine::NotRemoved(&error), log_paths, old, new),
            ]
        };
        // By kind: no part of either path, so no user name, is in the log.
        let by_kind = lines(LogPaths::ByKind);
        for line in &by_kind {
            for part in ["/", "\\", "someone", "appdata", "com.natkins"] {
                assert!(!line.contains(part), "{part:?} is in {line:?}");
            }
            assert!(line.contains("old data folder"), "{line:?}");
        }
        // In full: the old folder in each line, the new one where it matters.
        let full = lines(LogPaths::Full);
        let (old, new) = (old.display().to_string(), new.display().to_string());
        assert!(full.iter().all(|line| line.contains(&old)), "{full:?}");
        assert!(full[0].contains(&new) && full[2].contains(&new), "{full:?}");
        // Both say how many references moved and why a removal failed.
        for lines in [&by_kind, &full] {
            assert!(lines[0].contains('2'), "{lines:?}");
            assert!(lines[3].contains("denied"), "{lines:?}");
        }
    }

    #[test]
    fn repair_waits_for_the_copy_step_to_finish_before_deleting() {
        let root = tempfile::tempdir().unwrap();
        let old = root.path().join("com.natkins.localdictate");
        write(&old.join("localdictate.sqlite3"), b"old db");
        let state = state_with(Database::in_memory().unwrap(), root.path());

        repair_rebrand_paths(
            &state,
            &old,
            &root.path().join("data"),
            false,
            LogPaths::Full,
        )
        .unwrap();

        assert!(old.exists());
    }

    #[test]
    fn orphan_sweep_keeps_referenced_and_recent_clips() {
        let root = tempfile::tempdir().unwrap();
        let clips = root.path().join("clips");
        write(&clips.join("kept.wav"), b"1");
        write(&clips.join("orphan.wav"), b"22");
        write(&clips.join("notes.txt"), b"not a clip");
        let referenced = vec![r"C:\elsewhere\clips\kept.wav".to_string()];

        let dirs = DataDirs {
            data_dir: root.path().to_path_buf(),
            cache_dir: root.path().join("cache"),
        };
        let day = |day| chrono::NaiveDate::from_ymd_opt(2026, 12, day).unwrap();

        // Everything is newer than the cutoff: nothing goes.
        let none = set_orphan_clips_aside(&dirs, &referenced, None, SystemTime::UNIX_EPOCH, day(1));
        assert_eq!(none, SweepReport::default());

        // From before the database was made: not its to judge.
        let future = SystemTime::now() + Duration::from_secs(60);
        let none = set_orphan_clips_aside(&dirs, &referenced, Some(future), future, day(1));
        assert_eq!(none, SweepReport::default());

        let made = Some(SystemTime::UNIX_EPOCH);
        let report = set_orphan_clips_aside(&dirs, &referenced, made, future, day(1));
        assert_eq!(report, SweepReport { files: 1, bytes: 2 });
        assert!(clips.join("kept.wav").exists());
        assert!(!clips.join("orphan.wav").exists());
        assert!(clips.join("notes.txt").exists());
        let aside = dirs.clips_set_aside().join("2026-12-01");
        assert_eq!(fs::read(aside.join("orphan.wav")).unwrap(), b"22");

        // One of the same name the same day is not written over.
        write(&clips.join("orphan.wav"), b"other");
        let none = set_orphan_clips_aside(&dirs, &referenced, made, future, day(1));
        assert_eq!(none, SweepReport::default());
        assert_eq!(fs::read(aside.join("orphan.wav")).unwrap(), b"22");
        assert!(clips.join("orphan.wav").exists());

        // Kept for 30 days from the day it was moved.
        write(&dirs.clips_set_aside().join("mine/a.wav"), b"mine");
        assert_eq!(remove_old_set_aside(&dirs, day(30)).files, 0);
        assert!(aside.exists());
        assert_eq!(remove_old_set_aside(&dirs, day(31)).files, 1);
        assert!(!aside.exists());
        assert!(dirs.clips_set_aside().join("mine/a.wav").exists());
    }

    /// "Clear history" leaves no dictation's audio behind, also not a clip
    /// set aside or one an earlier database knew; the notes' clips stay.
    #[test]
    fn clearing_the_history_removes_the_clips_nothing_points_at() {
        let root = tempfile::tempdir().unwrap();
        let state = state_with(Database::in_memory().unwrap(), root.path());
        let dirs = state.dirs().clone();
        let unknown = dirs.clips().join("unknown.wav");
        write_aged(&unknown, DAY * 2);
        let aside = dirs.clips_set_aside().join("2026-12-01/a.wav");
        write_aged(&aside, DAY * 2);
        let saving = dirs.clips().join("saving.wav");
        write(&saving, b"x");
        let note_clip = dirs.clips().join("note.wav");
        write_aged(&note_clip, DAY * 2);
        let mut note =
            crate::transcript::Transcript::new_last_buffer("note", None, None, None).unwrap();
        note.is_note = true;
        note.audio_path = Some(note_clip.to_string_lossy().into_owned());
        state.db().unwrap().save_note_transcript(&note).unwrap();

        clear_history(&state).unwrap();

        assert!(!unknown.exists() && !dirs.clips_set_aside().exists());
        assert!(note_clip.exists());
        assert!(saving.exists(), "inside the grace period");
    }

    /// The number asked about before a shorter window: dictations, and every
    /// recording it would take.
    #[test]
    fn what_a_shorter_window_deletes_is_counted() {
        let root = tempfile::tempdir().unwrap();
        let state = state_with(Database::in_memory().unwrap(), root.path());
        write_aged(&state.dirs().failed_recordings().join("f.wav"), DAY * 10);
        write_aged(&state.dirs().failed_recordings().join("g.wav"), DAY * 2);
        for (age, note, clip) in [
            (10, false, true),
            (10, false, false),
            (10, true, true),
            (2, false, true),
        ] {
            let mut entry =
                crate::transcript::Transcript::new_last_buffer("x", None, None, None).unwrap();
            entry.created_at -= chrono::Duration::days(age);
            entry.is_note = note;
            entry.audio_path = clip.then(|| "clip.wav".to_string());
            state.db().unwrap().save_note_transcript(&entry).unwrap();
        }
        let past = |entries, recordings| crate::db::PastWindow {
            entries,
            recordings,
        };
        let after = |text: Option<u16>, audio: AudioRetention| AppSettings {
            history_retention_days: text,
            notes_retention_days: text,
            history_audio_retention_days: audio,
            notes_audio_retention_days: audio,
            ..AppSettings::default()
        };
        let forever = AudioRetention::Forever;
        for (settings, dictations, notes) in [
            // Audio never outlives its text, so both go.
            (after(Some(7), forever), past(2, 2), past(1, 1)),
            (after(Some(30), forever), past(0, 0), past(0, 0)),
            // The audio alone.
            (after(None, AudioRetention::Days(7)), past(0, 2), past(0, 1)),
            (
                after(None, AudioRetention::Days(30)),
                past(0, 0),
                past(0, 0),
            ),
            (after(None, forever), past(0, 0), past(0, 0)),
            (
                after(Some(7), AudioRetention::WithHistory),
                past(2, 2),
                past(1, 1),
            ),
        ] {
            let windows = settings.retention_windows();
            for (is_note, expected) in [(false, dictations), (true, notes)] {
                assert_eq!(
                    past_retention(&state, is_note, &settings).unwrap(),
                    expected,
                    "notes: {is_note}, {windows:?}"
                );
            }
        }
    }

    /// The number asked about is what the change then deletes, for each of
    /// the four timers, and what is not in the number stays.
    #[test]
    fn what_was_counted_is_what_the_change_deletes() {
        use serde_json::json;
        for (key, old) in [
            ("historyRetentionDays", true),
            ("historyRetentionDays", false),
            ("historyAudioRetentionDays", true),
            ("historyAudioRetentionDays", false),
            ("notesRetentionDays", true),
            ("notesRetentionDays", false),
            ("notesAudioRetentionDays", true),
            ("notesAudioRetentionDays", false),
        ] {
            let root = tempfile::tempdir().unwrap();
            let state = state_with(Database::in_memory().unwrap(), root.path());
            let audio = if old {
                AudioRetention::WithHistory
            } else {
                AudioRetention::Forever
            };
            let before = AppSettings {
                history_audio_retention_days: audio,
                notes_audio_retention_days: audio,
                ..AppSettings::default()
            };
            state.db().unwrap().save_settings(&before).unwrap();
            for (age, is_note) in [(10, false), (2, false), (10, true), (2, true)] {
                let mut entry = Transcript::new_last_buffer("words", None, None, None).unwrap();
                let clip = state.dirs().clips().join(format!("{}.wav", entry.id));
                write(&clip, b"RIFF");
                entry.created_at -= chrono::Duration::days(age);
                entry.is_note = is_note;
                entry.audio_path = Some(clip.to_string_lossy().into_owned());
                state.db().unwrap().save_note_transcript(&entry).unwrap();
            }
            let counts = || {
                let db = state.db().unwrap();
                let entries = db.list_recent_transcripts(100).unwrap().len();
                let clips = fs::read_dir(state.dirs().clips()).unwrap().count();
                assert_eq!(db.ids_with_recordings().unwrap().len(), clips);
                (entries, clips)
            };
            assert_eq!(counts(), (4, 4));
            // As the native Your data page changes one.
            let mut kept = before.clone();
            kept.keep_audio_windows();
            let patch = serde_json::Map::from_iter([(key.to_string(), json!(7))]);
            let after = crate::settings_store::merge_patch(&kept, &patch).unwrap();
            let past = past_retention(&state, key.starts_with("notes"), &after).unwrap();
            assert_eq!(past.recordings, 1, "{key}");
            assert_eq!(past.entries, u32::from(!key.contains("Audio")), "{key}");

            let windows = after.retention_windows();
            state.db().unwrap().enforce_retention(&windows).unwrap();
            assert_eq!(
                counts(),
                (4 - past.entries as usize, 4 - past.recordings as usize),
                "{key}, old: {old}"
            );
        }
    }

    /// Failed recordings are audio: they go by the timer of the dictations'
    /// audio while the text is kept forever.
    #[test]
    fn failed_recordings_follow_the_audio_timer() {
        for (audio, left) in [
            (AudioRetention::Days(7), false),
            (AudioRetention::Forever, true),
            (AudioRetention::WithHistory, true),
        ] {
            let root = tempfile::tempdir().unwrap();
            let state = state_with(Database::in_memory().unwrap(), root.path());
            let settings = AppSettings {
                history_audio_retention_days: audio,
                ..AppSettings::default()
            };
            state.db().unwrap().save_settings(&settings).unwrap();
            let failed = state.dirs().failed_recordings();
            write_aged(&failed.join("old.wav"), DAY * 8);
            write_aged(&failed.join("new.wav"), DAY * 6);
            run_startup_maintenance(&state, None, false);
            assert_eq!(failed.join("old.wav").exists(), left, "{audio:?}");
            assert!(failed.join("new.wav").exists());
        }
    }

    #[test]
    fn age_sweep_recurses_and_respects_the_cutoff() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("recordings");
        write(&dir.join("a.wav"), b"a");
        write(&dir.join("session/seg-1.wav"), b"b");

        assert_eq!(
            remove_files_older_than(&dir, SystemTime::UNIX_EPOCH),
            SweepReport::default()
        );
        let report = remove_files_older_than(&dir, SystemTime::now() + Duration::from_secs(60));
        assert_eq!(report.files, 2);
        assert!(!dir.join("session/seg-1.wav").exists());
        // A missing folder is fine.
        assert_eq!(
            remove_files_older_than(&root.path().join("missing"), SystemTime::now()),
            SweepReport::default()
        );
    }

    #[test]
    fn clearing_the_last_transcript_forgets_unsaved_and_saved_and_keeps_history() {
        let root = tempfile::tempdir().unwrap();
        let db = Database::in_memory().unwrap();
        let saved = Transcript::new_last_buffer("saved", None, None, None).unwrap();
        db.save_last_transcript_with_history(&saved, true).unwrap();
        let state = state_with(db, root.path());
        state.set_unsaved_last_transcript(Some(
            Transcript::new_last_buffer("unsaved", None, None, None).unwrap(),
        ));

        clear_last_transcript(&state).unwrap();

        assert!(state.last_transcript().unwrap().is_none());
        let db = state.db().unwrap();
        assert!(db.get_last_transcript().unwrap().is_none());
        assert!(db.get_transcript_by_id(&saved.id).unwrap().is_some());
    }

    /// An entry with a recording, and its voice file.
    fn copied(state: &BackendState, is_note: bool) -> (Transcript, PathBuf) {
        let mut entry = Transcript::new_last_buffer("some words", None, None, None).unwrap();
        let clip = state.dirs().clips().join(format!("{}.wav", entry.id));
        write(&clip, b"RIFF");
        entry.is_note = is_note;
        entry.audio_path = Some(clip.to_string_lossy().into_owned());
        let file = crate::voice_files::make(state.dirs(), &entry).unwrap();
        (entry, file)
    }

    /// Every way a user deletes a recording takes its voice files.
    #[test]
    fn voice_files_go_with_what_the_user_deletes() {
        let root = tempfile::tempdir().unwrap();
        let state = state_with(Database::in_memory().unwrap(), root.path());
        let saved = |is_note: bool| {
            let (entry, file) = copied(&state, is_note);
            state.db().unwrap().save_note_transcript(&entry).unwrap();
            (entry, file)
        };

        let (one, one_file) = saved(false);
        let (_, other_file) = saved(false);
        let (note, note_file) = saved(true);
        write(&state.dirs().editor_copy(&one.id), b"text");
        delete_entry(&state, &one.id).unwrap();
        assert!(!one_file.exists() && !state.dirs().editor_copy(&one.id).exists());
        assert!(other_file.exists() && note_file.exists());

        clear_history(&state).unwrap();
        assert!(!other_file.exists() && note_file.exists());

        let (_, second_note) = saved(true);
        delete_entry(&state, &note.id).unwrap();
        assert!(!note_file.exists() && second_note.exists());
        let (_, dictation) = saved(false);
        clear_notes(&state).unwrap();
        assert!(!second_note.exists() && dictation.exists());
    }

    #[test]
    fn a_change_of_kind_keeps_the_recording_and_the_editor_copy() {
        let root = tempfile::tempdir().unwrap();
        let state = state_with(Database::in_memory().unwrap(), root.path());
        let (said, file) = copied(&state, false);
        state.db().unwrap().save_last_transcript(&said).unwrap();
        write(&state.dirs().editor_copy(&said.id), b"text");
        let clip = PathBuf::from(said.audio_path.clone().unwrap());

        let note = change_kind(&state, &said.id, true).unwrap();
        assert!(note.is_note && note.id == said.id);
        assert!(clip.exists() && state.dirs().editor_copy(&said.id).exists());
        // Another program may be about to read the file just copied.
        assert!(file.exists());

        // The user's other devices have the note, then hear that it is gone.
        state
            .db()
            .unwrap()
            .notes_to_send(Utc::now())
            .expect("the note is sent");
        change_kind(&state, &said.id, false).unwrap();
        let again = change_kind(&state, &said.id, true).unwrap();
        assert_ne!(again.id, said.id);
        assert_eq!(again.audio_path, said.audio_path);
        assert!(clip.exists());
        assert!(!state.dirs().editor_copy(&said.id).exists());
        assert!(state.dirs().editor_copy(&again.id).exists());
    }

    /// What the question before a change of kind tells, and only when the
    /// change makes it so.
    #[test]
    fn a_shorter_timer_and_a_backup_that_ends_are_told_before() {
        let mut said = Transcript::new_last_buffer("a thought", None, None, None).unwrap();
        said.audio_path = Some("a.wav".into());
        let after = |days: i64| Some(said.created_at + chrono::Duration::days(days));
        let mut settings = AppSettings {
            history_retention_days: Some(30),
            notes_retention_days: None,
            history_audio_retention_days: AudioRetention::Days(7),
            notes_audio_retention_days: AudioRetention::Days(7),
            ..AppSettings::default()
        };
        let of = |is_note: bool, settings: &AppSettings| {
            let entry = Transcript {
                is_note,
                ..said.clone()
            };
            KindChange::of(&entry, settings)
        };

        // A note is kept longer: nothing to say. The other way it is.
        assert!(of(false, &settings).is_nothing());
        let back = of(true, &settings);
        assert_eq!((back.deleted, back.audio_deleted), (after(30), None));

        // Audio that goes sooner, and with the text only once.
        settings.notes_audio_retention_days = AudioRetention::Days(1);
        let note = of(false, &settings);
        assert_eq!((note.deleted, note.audio_deleted), (None, after(1)));
        settings.notes_retention_days = Some(1);
        let note = of(false, &settings);
        assert_eq!((note.deleted, note.audio_deleted), (after(1), None));
        let silent = Transcript {
            audio_path: None,
            ..said.clone()
        };
        settings.notes_retention_days = None;
        assert!(KindChange::of(&silent, &settings).is_nothing());

        // The backup: connected, with this kind and without the other.
        settings.notes_audio_retention_days = AudioRetention::Days(7);
        settings.github_sync_all_transcripts = true;
        settings.github_sync_enabled = false;
        assert!(of(false, &settings).is_nothing());
        settings.github_repo = "alice/notes".into();
        assert!(of(false, &settings).leaves_backup && !of(true, &settings).leaves_backup);
        settings.github_sync_enabled = true;
        assert!(of(false, &settings).is_nothing());
    }

    /// Clearing the last transcript takes the voice file of a dictation no
    /// History holds, saved to the buffer or not; one in History keeps it.
    #[test]
    fn clearing_the_last_transcript_takes_a_voice_file_only_it_had() {
        let root = tempfile::tempdir().unwrap();
        let state = state_with(Database::in_memory().unwrap(), root.path());
        let last = |history: bool| {
            let (entry, file) = copied(&state, false);
            let db = state.db().unwrap();
            db.save_last_transcript_with_history(&entry, history)
                .unwrap();
            file
        };
        let in_history = last(true);
        clear_last_transcript(&state).unwrap();
        assert!(in_history.exists());

        let buffer_only = last(false);
        let (unsaved, unsaved_file) = copied(&state, false);
        state.set_unsaved_last_transcript(Some(unsaved));
        clear_last_transcript(&state).unwrap();
        assert!(!buffer_only.exists() && !unsaved_file.exists());
        assert!(in_history.exists());
    }

    /// Dates a voice file as last copied `hours` ago.
    fn date_back(file: &Path, hours: u64) {
        let open = fs::File::options().write(true).open(file).unwrap();
        open.set_modified(SystemTime::now() - Duration::from_secs(hours * 60 * 60))
            .unwrap();
    }

    /// Retention deletes the recording on its own: a voice file copied in
    /// the last hour stays for the app that has yet to read it, and goes at
    /// the first clean-up after that, however few there are. One whose entry
    /// still has its recording stays.
    #[test]
    fn a_voice_file_outlives_its_recording_by_an_hour() {
        let root = tempfile::tempdir().unwrap();
        let state = state_with(Database::in_memory().unwrap(), root.path());
        let (mut entry, file) = copied(&state, false);
        entry.created_at -= chrono::Duration::days(40);
        let clip = PathBuf::from(entry.audio_path.clone().unwrap());
        {
            let db = state.db().unwrap();
            db.save_note_transcript(&entry).unwrap();
            db.enforce_history_retention(Some(30)).unwrap();
        }
        assert!(!clip.exists());
        // History off: the next dictation replaces the last one's recording.
        let (buffered, buffered_file) = copied(&state, false);
        let next = Transcript::new_last_buffer("next", None, None, None).unwrap();
        for transcript in [&buffered, &next] {
            let db = state.db().unwrap();
            db.save_last_transcript_with_history(transcript, false)
                .unwrap();
        }
        assert!(!Path::new(buffered.audio_path.as_ref().unwrap()).exists());

        // Two that still have their recordings: a note, and with History off
        // the last dictation.
        let (note, note_file) = copied(&state, true);
        let (last, last_file) = copied(&state, false);
        {
            let db = state.db().unwrap();
            db.save_note_transcript(&note).unwrap();
            db.save_last_transcript_with_history(&last, false).unwrap();
        }
        date_back(&note_file, 24 * 400);
        date_back(&last_file, 2);

        run_startup_maintenance(&state, None, false);
        assert_eq!(fs::read(&file).unwrap(), b"RIFF");
        assert!(buffered_file.exists());

        date_back(&file, 24 * 400);
        date_back(&buffered_file, 2);
        run_startup_maintenance(&state, None, false);
        assert!(!file.exists() && !buffered_file.exists());
        assert!(note_file.exists() && last_file.exists());
    }

    /// An edit takes the voice file with the old words in its name; an edit
    /// that fails takes nothing. Saving a combined transcript cleans up too.
    #[test]
    fn an_edited_text_takes_its_voice_file() {
        let root = tempfile::tempdir().unwrap();
        let state = state_with(Database::in_memory().unwrap(), root.path());
        let (entry, file) = copied(&state, true);
        state.db().unwrap().save_note_transcript(&entry).unwrap();
        date_back(&file, 2);
        change_entry(&state, &entry.id, "  ").unwrap_err();
        assert!(file.exists());
        let updated = change_entry(&state, &entry.id, "other words").unwrap();
        assert_eq!(updated.text, "other words");
        assert!(!file.exists());

        let (_, no_recording) = copied(&state, false);
        date_back(&no_recording, 2);
        save_combined_transcript(&state, "joined").unwrap();
        assert!(!no_recording.exists());
    }

    #[test]
    fn clear_history_empties_rows_buffer_failed_and_editor_copies_and_keeps_notes() {
        let root = tempfile::tempdir().unwrap();
        let db = Database::in_memory().unwrap();
        db.save_last_transcript_with_history(
            &Transcript::new_last_buffer("buffered", None, None, None).unwrap(),
            true,
        )
        .unwrap();
        let mut note = Transcript::new_last_buffer("a note", None, None, None).unwrap();
        note.is_note = true;
        db.save_note_transcript(&note).unwrap();
        let state = state_with(db, root.path());
        let dirs = state.dirs().clone();
        write(&dirs.failed_recordings().join("s1.wav"), b"x");
        write(&dirs.editor_copy("t1"), b"text");

        clear_history(&state).unwrap();

        let db = state.db().unwrap();
        assert!(db.get_last_transcript().unwrap().is_none());
        assert!(db.get_transcript_by_id(&note.id).unwrap().is_some());
        assert!(!dirs.failed_recordings().join("s1.wav").exists());
        assert!(!dirs.editor_copy("t1").exists());
    }

    /// A clear that had to wait takes what was there when the user agreed to
    /// it, and nothing made while it waited: not a dictation, a note, the
    /// last transcript, a failed or "Nothing heard" recording, or a copy
    /// opened in an editor. An entry dated in the future goes too.
    #[test]
    fn a_late_clear_leaves_what_was_made_after_the_confirm() {
        use crate::nothing_heard::{last, Keeping};
        let root = tempfile::tempdir().unwrap();
        let state = state_with(Database::in_memory().unwrap(), root.path());
        let dirs = state.dirs().clone();
        let save = |text: &str, is_note: bool| {
            let mut made = Transcript::new_last_buffer(text, None, None, None).unwrap();
            made.is_note = is_note;
            let db = state.db().unwrap();
            if is_note {
                db.save_note_transcript(&made).unwrap();
            } else {
                db.save_last_transcript_with_history(&made, true).unwrap();
            }
            made.id
        };
        let has = |id: &str| {
            let db = state.db().unwrap();
            db.get_transcript_by_id(id).unwrap().is_some()
        };
        let old = [save("old", false), save("old note", true)];
        let mut ahead = Transcript::new_last_buffer("ahead", None, None, None).unwrap();
        ahead.created_at += chrono::Duration::days(400);
        state.db().unwrap().save_note_transcript(&ahead).unwrap();
        write_aged(&dirs.failed_recordings().join("old.wav"), DAY);
        write_aged(&dirs.editor_copy("old"), DAY);
        // A file dated in the future (a mistaken clock) goes too.
        let ahead_file = dirs.failed_recordings().join("ahead.wav");
        write(&ahead_file, b"x");
        let file = fs::File::options().write(true).open(&ahead_file).unwrap();
        file.set_modified(SystemTime::now() + DAY).unwrap();

        let confirmed = Utc::now();
        // Past a file system's coarse clock.
        std::thread::sleep(Duration::from_millis(50));
        let new = [save("new", false), save("new note", true)];
        state.set_unsaved_last_transcript(Transcript::new_last_buffer("lost", None, None, None));
        write(&dirs.failed_recordings().join("new.wav"), b"x");
        write(&dirs.editor_copy("new"), b"text");
        keep_nothing_heard(&dirs, Keeping::Saved, Duration::from_secs(30));

        clear_history_confirmed(&state, confirmed).unwrap();
        assert!(!has(&old[0]) && !has(&ahead.id));
        assert!(has(&old[1]), "notes are kept");
        clear_notes_confirmed(&state, confirmed).unwrap();
        assert!(!has(&old[1]));
        assert!(new.iter().all(|id| has(id)));
        assert_eq!(state.last_transcript().unwrap().unwrap().text, "lost");
        let saved = state.db().unwrap().get_last_transcript().unwrap();
        assert_eq!(saved.unwrap().id, new[0]);
        assert!(!dirs.failed_recordings().join("old.wav").exists());
        assert!(!ahead_file.exists());
        assert!(dirs.failed_recordings().join("new.wav").exists());
        assert!(!dirs.editor_copy("old").exists() && dirs.editor_copy("new").exists());
        assert!(last(&dirs).is_some());

        // Agreed to now, they all go.
        clear_history(&state).unwrap();
        clear_notes(&state).unwrap();
        assert!(!new.iter().any(|id| has(id)));
        assert!(state.last_transcript().unwrap().is_none());
        assert!(!dirs.failed_recordings().join("new.wav").exists());
        assert!(!dirs.editor_copy("new").exists() && last(&dirs).is_none());
    }

    /// A clear that had to wait spares the voice files of the entries it
    /// leaves, and takes those of the entries it clears, even one copied
    /// while it waited.
    #[test]
    fn a_late_clear_leaves_the_voice_files_of_what_stays() {
        let root = tempfile::tempdir().unwrap();
        let state = state_with(Database::in_memory().unwrap(), root.path());
        for (is_note, clear) in [
            (false, clear_history_confirmed as fn(&_, _) -> _),
            (true, clear_notes_confirmed),
        ] {
            let save = || {
                let (entry, file) = copied(&state, is_note);
                state.db().unwrap().save_note_transcript(&entry).unwrap();
                (entry, file)
            };
            let (waiting, _) = save();
            std::thread::sleep(Duration::from_millis(5));
            let confirmed = Utc::now();
            std::thread::sleep(Duration::from_millis(5));
            let copied_late = crate::voice_files::make(state.dirs(), &waiting).unwrap();
            let (_, stays) = save();
            // Only the Last Transcript Buffer has this one.
            let (unsaved, unsaved_file) = copied(&state, false);
            state.set_unsaved_last_transcript(Some(unsaved));

            clear(&state, confirmed).unwrap();
            assert!(!copied_late.exists() && stays.exists() && unsaved_file.exists());
            clear(&state, Utc::now()).unwrap();
            assert!(!stays.exists());
            assert_eq!(unsaved_file.exists(), is_note);
        }
    }

    /// Deleting only the audio of a few entries: recording and voice file go,
    /// also those of a dictation that is only the last transcript, saved or
    /// not. The text, the copy in the editor and every other entry stay.
    #[test]
    fn deleting_audio_of_some_entries_keeps_their_text_and_the_others() {
        let root = tempfile::tempdir().unwrap();
        let state = state_with(Database::in_memory().unwrap(), root.path());
        let saved = |is_note: bool| {
            let (entry, copy) = copied(&state, is_note);
            state.db().unwrap().save_note_transcript(&entry).unwrap();
            (entry, copy)
        };
        let gone = |(entry, copy): &(Transcript, PathBuf)| {
            let clip = Path::new(entry.audio_path.as_ref().unwrap());
            assert_eq!(clip.exists(), copy.exists(), "the two go together");
            !clip.exists()
        };
        let (dictation, note) = (saved(false), saved(true));
        let (other, other_note) = (saved(false), saved(true));
        let buffered = copied(&state, false);
        state
            .db()
            .unwrap()
            .save_last_transcript_with_history(&buffered.0, false)
            .unwrap();
        let unsaved = copied(&state, false);
        state.set_unsaved_last_transcript(Some(unsaved.0.clone()));
        let editor = state.dirs().editor_copy(&dictation.0.id);
        write(&editor, b"some words");

        let one = [dictation.0.id.clone()];
        assert_eq!(delete_audio(&state, &one).unwrap(), 1);
        assert!(gone(&dictation) && !gone(&note));
        assert!(editor.exists());

        let ids = [&dictation, &note, &buffered, &unsaved].map(|(entry, _)| entry.id.clone());
        assert_eq!(delete_audio(&state, &ids).unwrap(), 3);
        assert!(gone(&note) && gone(&buffered) && gone(&unsaved));
        assert!(!gone(&other) && !gone(&other_note));
        let last = state.last_transcript().unwrap().unwrap();
        assert_eq!((last.id, last.audio_path), (unsaved.0.id.clone(), None));
        let db = state.db().unwrap();
        for (entry, _) in [&dictation, &note, &other, &other_note] {
            let there = db.get_transcript_by_id(&entry.id).unwrap().unwrap();
            assert_eq!(there.text, "some words");
        }
        assert_eq!(
            db.get_last_transcript().unwrap().unwrap().id,
            buffered.0.id,
            "the last transcript can still be pasted"
        );
        drop(db);
        assert_eq!(delete_audio(&state, &["unknown".to_string()]).unwrap(), 0);
    }

    /// Deleting the audio of all dictations takes every recording that is not
    /// a note's, with or without an entry; every text stays, and so does what
    /// was made after the confirm.
    #[test]
    fn deleting_all_dictation_audio_keeps_every_text_and_the_notes_audio() {
        use crate::nothing_heard::{keep, last, Keeping, KeptRecording};
        let root = tempfile::tempdir().unwrap();
        let state = state_with(Database::in_memory().unwrap(), root.path());
        let dirs = state.dirs().clone();
        let saved = |is_note: bool| {
            let (entry, copy) = copied(&state, is_note);
            state.db().unwrap().save_note_transcript(&entry).unwrap();
            (PathBuf::from(entry.audio_path.unwrap()), copy)
        };
        let (dictation, note) = (saved(false), saved(true));
        let old_failed = dirs.failed_recordings().join("old.wav");
        write_aged(&old_failed, DAY);
        let unknown = dirs.clips().join("unknown.wav");
        write_aged(&unknown, DAY);
        let aside = dirs.clips_set_aside().join("2026-12-01/a.wav");
        write_aged(&aside, DAY);
        let editor = dirs.editor_copy("old");
        write_aged(&editor, DAY);
        let (unsaved, unsaved_copy) = copied(&state, false);
        let unsaved_clip = PathBuf::from(unsaved.audio_path.clone().unwrap());
        state.set_unsaved_last_transcript(Some(unsaved));
        keep_nothing_heard(&dirs, Keeping::Saved, Duration::ZERO);

        // Past a file system's coarse clock, on both sides.
        std::thread::sleep(Duration::from_millis(50));
        let confirmed = Utc::now();
        std::thread::sleep(Duration::from_millis(50));
        let since = saved(false);
        let new_failed = dirs.failed_recordings().join("new.wav");
        write(&new_failed, b"x");

        delete_dictation_audio_confirmed(&state, confirmed).unwrap();
        for path in [
            &dictation.0,
            &dictation.1,
            &unsaved_clip,
            &unsaved_copy,
            &old_failed,
            &unknown,
            &aside,
        ] {
            assert!(!path.exists(), "{} stayed", path.display());
        }
        assert!(last(&dirs).is_none());
        for path in [&note.0, &note.1, &since.0, &since.1, &new_failed, &editor] {
            assert!(path.exists(), "{} went", path.display());
        }
        assert_eq!(
            state
                .db()
                .unwrap()
                .list_recent_transcripts(9)
                .unwrap()
                .len(),
            3
        );
        assert_eq!(state.last_transcript().unwrap().unwrap().text, "some words");

        // A note's "Nothing heard" recording is a note's audio.
        let wav = dirs.data_dir.join("note.wav");
        write(&wav, b"RIFF");
        let about = KeptRecording {
            recorded_at: Utc::now(),
            duration_ms: 900,
            is_note: true,
            times: None,
        };
        assert!(keep(&dirs, Keeping::Saved, &wav, &about));
        delete_dictation_audio_confirmed(&state, Utc::now()).unwrap();
        assert!(last(&dirs).is_some() && note.0.exists());
        assert!(!since.0.exists() && !new_failed.exists());
    }

    /// Deleting the audio of all notes takes theirs only: every text, the
    /// dictations' audio, failed recordings, clips no entry points at and
    /// what was made after the confirm stay.
    #[test]
    fn deleting_all_notes_audio_leaves_the_dictations_audio() {
        use crate::nothing_heard::{keep, last, Keeping, KeptRecording};
        let root = tempfile::tempdir().unwrap();
        let state = state_with(Database::in_memory().unwrap(), root.path());
        let dirs = state.dirs().clone();
        let saved = |is_note: bool| {
            let (entry, copy) = copied(&state, is_note);
            state.db().unwrap().save_note_transcript(&entry).unwrap();
            (PathBuf::from(entry.audio_path.unwrap()), copy)
        };
        let (dictation, note) = (saved(false), saved(true));
        let failed = dirs.failed_recordings().join("old.wav");
        write_aged(&failed, DAY);
        let unknown = dirs.clips().join("unknown.wav");
        write_aged(&unknown, DAY);
        let kept_nothing = |is_note: bool| {
            let wav = dirs.data_dir.join("heard.wav");
            write(&wav, b"RIFF");
            let about = KeptRecording {
                recorded_at: Utc::now(),
                duration_ms: 900,
                is_note,
                times: None,
            };
            assert!(keep(&dirs, Keeping::Saved, &wav, &about));
        };
        kept_nothing(true);

        // Past a file system's coarse clock, on both sides.
        std::thread::sleep(Duration::from_millis(50));
        let confirmed = Utc::now();
        std::thread::sleep(Duration::from_millis(50));
        let since = saved(true);

        delete_notes_audio_confirmed(&state, confirmed).unwrap();
        assert!(!note.0.exists() && !note.1.exists());
        assert!(last(&dirs).is_none());
        for path in [
            &dictation.0,
            &dictation.1,
            &since.0,
            &since.1,
            &failed,
            &unknown,
        ] {
            assert!(path.exists(), "{} went", path.display());
        }
        let entries = state.db().unwrap().list_recent_transcripts(9).unwrap();
        assert_eq!(entries.len(), 3);

        // A dictation's "Nothing heard" recording is not a note's audio.
        kept_nothing(false);
        delete_notes_audio_confirmed(&state, Utc::now()).unwrap();
        assert!(last(&dirs).is_some() && dictation.0.exists());
        assert!(!since.0.exists() && !since.1.exists());
    }

    /// Several entries deleted in one call go as one deleted alone does, and
    /// one that is already gone does not stop the rest.
    #[test]
    fn deleting_several_entries_takes_each_whole_and_only_those() {
        let test = crate::core::test_core::TestCore::new();
        let state = test.core.backend();
        let saved = |is_note: bool| {
            let (entry, copy) = copied(state, is_note);
            state.db().unwrap().save_note_transcript(&entry).unwrap();
            let editor = state.dirs().editor_copy(&entry.id);
            write(&editor, b"some words");
            let clip = PathBuf::from(entry.audio_path.unwrap());
            (entry.id, [clip, copy, editor])
        };
        let (one, note, kept) = (saved(false), saved(true), saved(false));
        let ids = [one.0.clone(), "unknown".to_string(), note.0.clone()];
        delete_transcripts(&test.core, &ids).unwrap();
        for (id, files) in [&one, &note] {
            assert!(state
                .db()
                .unwrap()
                .get_transcript_by_id(id)
                .unwrap()
                .is_none());
            assert!(files.iter().all(|file| !file.exists()));
        }
        assert!(state
            .db()
            .unwrap()
            .get_transcript_by_id(&kept.0)
            .unwrap()
            .is_some());
        assert!(kept.1.iter().all(|file| file.exists()));
        test.core.shutdown();
    }

    fn keep_nothing_heard(dirs: &DataDirs, keeping: crate::nothing_heard::Keeping, age: Duration) {
        let wav = dirs.data_dir.join("incoming.wav");
        write(&wav, b"RIFF");
        assert!(crate::nothing_heard::keep(
            dirs,
            keeping,
            &wav,
            &crate::nothing_heard::KeptRecording {
                recorded_at: chrono::Utc::now() - chrono::Duration::from_std(age).unwrap(),
                duration_ms: 900,
                is_note: false,
                times: None,
            },
        ));
    }

    /// Clear history: the last "Nothing heard" recording goes, saved or kept
    /// for this run only.
    #[test]
    fn clear_history_forgets_the_nothing_heard_recording() {
        use crate::nothing_heard::{last, Keeping};
        for keeping in [Keeping::Saved, Keeping::ThisRunOnly] {
            let root = tempfile::tempdir().unwrap();
            let state = state_with(Database::in_memory().unwrap(), root.path());
            let dirs = state.dirs().clone();
            keep_nothing_heard(&dirs, keeping, Duration::ZERO);
            assert!(last(&dirs).is_some());

            clear_history(&state).unwrap();

            assert!(last(&dirs).is_none(), "{keeping:?}");
        }
    }

    /// A keep (which reads the settings from the database) and a History
    /// action (which writes the database, then touches the kept recording)
    /// start together, many times over. Before the lock order rule a keep
    /// held the "Nothing heard" lock while waiting for the database, and the
    /// action held the database while waiting for that lock: both hung for
    /// good. The rounds run on a worker with a time limit, so a deadlock
    /// fails the test instead of hanging it.
    fn races_with_a_keep(name: &str, action: fn(&BackendState)) {
        use std::sync::{mpsc, Arc, Barrier};
        let root = tempfile::tempdir().unwrap();
        let state = Arc::new(state_with(Database::in_memory().unwrap(), root.path()));
        {
            let db = state.db().unwrap();
            let mut settings = db.get_settings().unwrap();
            settings.history_enabled = true;
            settings.save_audio_clips = true;
            settings.history_retention_days = Some(7);
            db.save_settings(&settings).unwrap();
        }
        let incoming = root.path().join("incoming");
        fs::create_dir_all(&incoming).unwrap();
        let (done_tx, done_rx) = mpsc::channel();
        {
            let state = state.clone();
            std::thread::spawn(move || {
                for round in 0..300 {
                    let start = Arc::new(Barrier::new(2));
                    let wav = incoming.join(format!("{round}.wav"));
                    fs::write(&wav, b"RIFF").unwrap();
                    let keeper = {
                        let (state, start) = (state.clone(), start.clone());
                        std::thread::spawn(move || {
                            start.wait();
                            crate::dictation::keep_with_settings(
                                &state,
                                &wav,
                                &crate::nothing_heard::KeptRecording {
                                    recorded_at: chrono::Utc::now(),
                                    duration_ms: 900,
                                    is_note: round % 2 == 0,
                                    times: None,
                                },
                            )
                        })
                    };
                    start.wait();
                    action(&state);
                    assert!(keeper.join().unwrap(), "round {round}");
                }
                let _ = done_tx.send(());
            });
        }
        done_rx
            .recv_timeout(Duration::from_secs(60))
            .unwrap_or_else(|_| panic!("{name} and a keep deadlocked (or a round failed)"));
    }

    #[test]
    fn clear_history_never_deadlocks_with_a_keep() {
        races_with_a_keep("Clear history", |state| clear_history(state).unwrap());
    }

    #[test]
    fn deleting_all_dictation_audio_never_deadlocks_with_a_keep() {
        races_with_a_keep("Deleting the dictations' audio", |state| {
            delete_dictation_audio_confirmed(state, Utc::now()).unwrap();
        });
    }

    #[test]
    fn clear_notes_never_deadlocks_with_a_keep() {
        races_with_a_keep("Clear notes", |state| clear_notes(state).unwrap());
    }

    #[test]
    fn saving_a_combined_transcript_never_deadlocks_with_a_keep() {
        races_with_a_keep("Saving a combined transcript", |state| {
            save_combined_transcript(state, "combined").unwrap();
        });
    }

    #[test]
    fn clear_notes_forgets_only_a_note_recording() {
        use crate::nothing_heard::{keep, last, Keeping, KeptRecording};
        let root = tempfile::tempdir().unwrap();
        let state = state_with(Database::in_memory().unwrap(), root.path());
        let dirs = state.dirs().clone();
        keep_nothing_heard(&dirs, Keeping::Saved, Duration::ZERO);
        clear_notes(&state).unwrap();
        assert!(last(&dirs).is_some(), "not a note");

        let wav = dirs.data_dir.join("note.wav");
        write(&wav, b"RIFF");
        let note = KeptRecording {
            recorded_at: chrono::Utc::now(),
            duration_ms: 900,
            is_note: true,
            times: None,
        };
        assert!(keep(&dirs, Keeping::Saved, &wav, &note));
        clear_notes(&state).unwrap();
        assert!(last(&dirs).is_none());
    }

    #[test]
    fn saving_a_combined_transcript_saves_it_and_expires_an_old_recording() {
        use crate::nothing_heard::{last, Keeping};
        let root = tempfile::tempdir().unwrap();
        let state = state_with(Database::in_memory().unwrap(), root.path());
        let dirs = state.dirs().clone();
        {
            let db = state.db().unwrap();
            let mut settings = db.get_settings().unwrap();
            settings.history_retention_days = Some(7);
            db.save_settings(&settings).unwrap();
        }
        assert!(save_combined_transcript(&state, "  ").is_err());

        keep_nothing_heard(&dirs, Keeping::Saved, DAY * 8);
        let saved = save_combined_transcript(&state, "one\n\ntwo").unwrap();
        assert_eq!(
            saved.origin,
            Some(crate::transcript::TranscriptOrigin::Combined)
        );
        assert_eq!(saved.started_at, None);
        assert_eq!(
            state
                .db()
                .unwrap()
                .get_last_transcript()
                .unwrap()
                .unwrap()
                .id,
            saved.id
        );
        assert!(last(&dirs).is_none(), "past the window");
    }

    /// Restart and retention: the setup-time sweep removes a recording kept
    /// for the last run at once and a saved one past the History window.
    #[test]
    fn the_startup_sweep_handles_the_nothing_heard_recording() {
        use crate::nothing_heard::{last, Keeping};
        let root = tempfile::tempdir().unwrap();
        let state = state_with(Database::in_memory().unwrap(), root.path());
        let dirs = state.dirs().clone();
        let mut settings = state.db().unwrap().get_settings().unwrap();
        settings.history_enabled = true;
        settings.save_audio_clips = true;
        settings.history_retention_days = Some(7);
        state.db().unwrap().save_settings(&settings).unwrap();

        keep_nothing_heard(&dirs, Keeping::ThisRunOnly, Duration::ZERO);
        sweep_nothing_heard(&state);
        assert!(last(&dirs).is_none(), "kept for the last run only");

        keep_nothing_heard(&dirs, Keeping::Saved, DAY * 6);
        sweep_nothing_heard(&state);
        assert!(last(&dirs).is_some(), "saved, inside the window");

        keep_nothing_heard(&dirs, Keeping::Saved, DAY * 8);
        sweep_nothing_heard(&state);
        assert!(last(&dirs).is_none(), "saved, past the window");

        // Saved, then History turned off before the restart.
        keep_nothing_heard(&dirs, Keeping::Saved, Duration::ZERO);
        settings.history_enabled = false;
        state.db().unwrap().save_settings(&settings).unwrap();
        sweep_nothing_heard(&state);
        assert!(last(&dirs).is_none(), "History is off");
    }

    /// The clean-up thread runs after setup, while dictations may already
    /// have kept a recording: it must leave that recording alone.
    #[test]
    fn the_clean_up_thread_leaves_a_recording_this_run_kept() {
        use crate::nothing_heard::{last, Keeping};
        let root = tempfile::tempdir().unwrap();
        let state = state_with(Database::in_memory().unwrap(), root.path());
        let dirs = state.dirs().clone();
        keep_nothing_heard(&dirs, Keeping::ThisRunOnly, Duration::ZERO);
        run_startup_maintenance(&state, None, false);
        assert!(last(&dirs).is_some());
    }

    #[test]
    fn files_identical_compares_content() {
        let root = tempfile::tempdir().unwrap();
        let a = root.path().join("a");
        let b = root.path().join("b");
        let c = root.path().join("c");
        write(&a, &vec![7_u8; 3 << 20]);
        write(&b, &vec![7_u8; 3 << 20]);
        let mut different = vec![7_u8; 3 << 20];
        *different.last_mut().unwrap() = 8;
        write(&c, &different);
        assert!(files_identical(&a, &b));
        assert!(!files_identical(&a, &c));
        assert!(!files_identical(&a, &root.path().join("missing")));
    }

    fn host_in(root: &Path) -> crate::host::RecordingHost {
        crate::host::RecordingHost::new(
            crate::paths::Paths::from_parts(
                root.join("app-data"),
                root.join("app-cache"),
                root.join("app-logs"),
                None,
                None,
            ),
            crate::host::Flavor::Stable,
        )
    }

    fn choose_data_dir(state: &BackendState, dir: &str) {
        let mut settings = state.db().unwrap().get_settings().unwrap();
        settings.data_dir = Some(dir.into());
        state.db().unwrap().save_settings(&settings).unwrap();
    }

    /// Writes `path` and dates it `age` ago.
    fn write_aged(path: &Path, age: Duration) {
        write(path, b"x");
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(SystemTime::now() - age)
            .unwrap();
    }

    const DAY: Duration = Duration::from_secs(24 * 60 * 60);

    #[test]
    fn the_data_folder_is_the_chosen_one_when_set_else_the_backends_data_folder() {
        let root = tempfile::tempdir().unwrap();
        let state = state_with(Database::in_memory().unwrap(), root.path());
        let app_data = root.path().join("data");
        assert_eq!(state.dirs().data_dir, app_data);
        assert_eq!(effective_data_dir_from(&state), app_data);

        for blank in ["", "   "] {
            choose_data_dir(&state, blank);
            assert_eq!(effective_data_dir_from(&state), app_data);
        }

        let chosen = root.path().join("chosen");
        choose_data_dir(&state, &format!(" {} ", chosen.display()));
        assert_eq!(effective_data_dir_from(&state), chosen);
    }

    /// The logs folder is the host's, and the failed-recordings folder is the
    /// backend's (where dictation writes and Clear history deletes); neither
    /// follows the data folder the user chose.
    #[test]
    fn logs_and_failed_recordings_ignore_the_chosen_data_folder() {
        let root = tempfile::tempdir().unwrap();
        let host = host_in(root.path());
        let state = state_with(Database::in_memory().unwrap(), root.path());
        let chosen = root.path().join("chosen");
        choose_data_dir(&state, &chosen.to_string_lossy());
        assert_eq!(effective_data_dir_from(&state), chosen);

        assert_eq!(logs_dir(&host), root.path().join("app-logs"));
        // What failed_recordings_dir(core) answers.
        let failed = state.dirs().failed_recordings();
        assert_eq!(failed, root.path().join("data").join("failed"));
        assert!(!failed.starts_with(&chosen));
    }

    #[test]
    fn startup_maintenance_clears_editor_copies_and_stale_temp_recordings() {
        let root = tempfile::tempdir().unwrap();
        let state = state_with(Database::in_memory().unwrap(), root.path());
        let dirs = state.dirs().clone();
        write(&dirs.editor_copy("t1"), b"text");
        let stale = dirs.temp_recordings().join("old.wav");
        write_aged(&stale, STALE_TEMP_AGE + Duration::from_secs(60));
        let fresh = dirs.temp_recordings().join("new.wav");
        write(&fresh, b"x");

        run_startup_maintenance(&state, None, false);

        assert!(!dirs.editor_copy("t1").exists());
        assert!(!stale.exists());
        assert!(fresh.exists());
    }

    /// A recording Scribe was making when it was killed joins the failed
    /// recordings, readable; its spool file goes.
    #[test]
    fn startup_maintenance_keeps_a_recording_interrupted_by_a_crash() {
        let root = tempfile::tempdir().unwrap();
        let state = state_with(Database::in_memory().unwrap(), root.path());
        let dirs = state.dirs().clone();
        let temp = dirs.temp_recordings();
        std::fs::create_dir_all(&temp).unwrap();
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 16_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let partial = temp.join("s1.partial.wav");
        let mut writer = hound::WavWriter::create(&partial, spec).unwrap();
        for index in 0..8_000 {
            writer.write_sample((index % 100) as i16).unwrap();
        }
        // Closed, as a crash closes it: a handle left open would mean a
        // running Scribe still owns the file, and the start leaves those.
        writer.finalize().unwrap();
        // Killed: the header was never updated for these.
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&partial)
            .unwrap();
        std::io::Write::write_all(&mut file, &[1, 0, 2, 0]).unwrap();
        drop(file);
        write(&temp.join("s1.partial.spool"), b"held back");

        run_startup_maintenance(&state, None, false);

        let kept = dirs.failed_recordings().join("s1.wav");
        let reader = hound::WavReader::open(&kept).unwrap();
        assert_eq!(reader.duration(), 8_002, "every written sample is kept");
        assert!(!partial.exists());
        assert!(!temp.join("s1.partial.spool").exists());
    }

    /// The native shell's log names folders only by kind.
    #[test]
    fn the_interrupted_recordings_line_names_the_folder_as_asked() {
        let folder = Path::new("/home/someone/.local/share/Scribe/failed");
        let by_kind = interrupted_line(2, LogPaths::ByKind, folder);
        assert!(!by_kind.contains("someone"), "{by_kind}");
        assert!(by_kind.contains("failed recordings folder"), "{by_kind}");
        assert!(interrupted_line(2, LogPaths::Full, folder).contains("someone"));
    }

    /// Failed recordings past the history retention window and clips no
    /// transcript points at go; recent ones and referenced clips stay.
    #[test]
    fn startup_maintenance_applies_retention_and_sweeps_orphaned_clips() {
        let root = tempfile::tempdir().unwrap();
        let state = state_with(Database::in_memory().unwrap(), root.path());
        let dirs = state.dirs().clone();
        let mut settings = state.db().unwrap().get_settings().unwrap();
        settings.history_retention_days = Some(7);
        state.db().unwrap().save_settings(&settings).unwrap();

        let old_failed = dirs.failed_recordings().join("old.wav");
        write_aged(&old_failed, DAY * 8);
        let new_failed = dirs.failed_recordings().join("new.wav");
        write_aged(&new_failed, DAY * 6);

        let referenced = dirs.clips().join("kept.wav");
        write_aged(&referenced, DAY * 2);
        insert_with_audio(&state.db().unwrap(), "kept", &referenced.to_string_lossy());
        let orphan = dirs.clips().join("orphan.wav");
        write_aged(&orphan, DAY * 2);
        let recent_orphan = dirs.clips().join("saving.wav");
        write(&recent_orphan, b"x");

        run_startup_maintenance(&state, None, false);

        assert!(!old_failed.exists());
        assert!(new_failed.exists());
        assert!(referenced.exists());
        assert!(!orphan.exists());
        let aside = fs::read_dir(dirs.clips_set_aside()).unwrap().flatten();
        let aside: Vec<_> = aside.map(|day| day.path().join("orphan.wav")).collect();
        assert!(
            aside.len() == 1 && aside[0].exists(),
            "set aside: {aside:?}"
        );
        assert!(recent_orphan.exists(), "inside the grace period");
    }

    /// A new database (a damaged one was moved away) knows none of the clips
    /// already there: they are not orphans, at this start or any later one,
    /// while a clip lost since the database was made is.
    #[test]
    fn a_new_database_leaves_the_clips_it_never_knew() {
        let root = tempfile::tempdir().unwrap();
        let clips = root.path().join("data").join("clips");
        for name in ["a.wav", "b.wav"] {
            write_aged(&clips.join(name), DAY * 2);
        }
        let path = root.path().join("data").join("scribe.sqlite3");
        for start in 1..=2 {
            let state = state_with(Database::open(&path).unwrap(), root.path());
            run_startup_maintenance(&state, None, false);
            assert!(clips.join("a.wav").exists(), "start {start}");
            assert!(clips.join("b.wav").exists(), "start {start}");
            let new = clips.join("new.wav");
            write_aged(&new, Duration::ZERO);
            insert_with_audio(&state.db().unwrap(), "new", &new.to_string_lossy());
        }
    }

    /// A data folder the user chose is theirs: the startup pass never
    /// touches it, however old or unreferenced its files are.
    #[test]
    fn startup_maintenance_leaves_a_chosen_data_folder_alone() {
        let root = tempfile::tempdir().unwrap();
        let state = state_with(Database::in_memory().unwrap(), root.path());
        let chosen = root.path().join("chosen");
        let mut settings = state.db().unwrap().get_settings().unwrap();
        settings.data_dir = Some(chosen.to_string_lossy().into_owned());
        settings.history_retention_days = Some(7);
        state.db().unwrap().save_settings(&settings).unwrap();
        let files = [
            chosen.join("clips").join("orphan.wav"),
            chosen.join("failed").join("old.wav"),
            chosen.join("recordings").join("old.wav"),
            chosen.join("scribe-export").join("t1.txt"),
            chosen.join("notes.txt"),
        ];
        for file in &files {
            write_aged(file, DAY * 30);
        }

        run_startup_maintenance(&state, None, false);

        for file in &files {
            assert!(file.exists(), "{} was removed", file.display());
        }
    }

    #[test]
    fn open_folder_creates_the_folder_then_opens_it_through_the_host() {
        use crate::host::{Failing, HostCall};

        let root = tempfile::tempdir().unwrap();
        let host = host_in(root.path());
        let dir = root.path().join("logs").join("nested");
        open_folder(&host, dir.clone()).unwrap();
        assert!(dir.is_dir());
        assert_eq!(host.calls(), [HostCall::OpenPath(dir.clone())]);
        assert!(host.events().is_empty());

        host.fail(Failing::OpenPath);
        let error = open_folder(&host, dir.clone()).unwrap_err();
        assert_eq!(error.code, "open_folder_failed");
        assert_eq!(
            error.message,
            format!(
                "Could not open folder {}. {}",
                dir.display(),
                Failing::OpenPath.message()
            )
        );

        // A folder that cannot be created is never handed to the host.
        let blocker = root.path().join("a-file");
        fs::write(&blocker, b"x").unwrap();
        let error = open_folder(&host, blocker.join("below")).unwrap_err();
        assert_eq!(error.code, "open_folder_failed");
        assert!(error.message.starts_with("Could not create folder"));
        assert_eq!(host.calls().len(), 2);
    }

    /// "Open in editor" writes the copy into the backend's editor copies
    /// (never the chosen data folder), then opens it through the host once.
    #[test]
    fn opening_a_transcript_writes_its_editor_copy_then_opens_it_through_the_host() {
        use crate::host::{Failing, HostCall};

        let root = tempfile::tempdir().unwrap();
        let host = host_in(root.path());
        let state = state_with(Database::in_memory().unwrap(), root.path());
        choose_data_dir(&state, &root.path().join("chosen").to_string_lossy());
        let transcript = insert_with_audio(&state.db().unwrap(), "hello there", "clip.wav");
        let copy = state.dirs().editor_copy(&transcript.id);
        assert!(copy.starts_with(root.path().join("cache")));

        open_editor_copy(&state, &host, &transcript.id).unwrap();
        assert_eq!(fs::read_to_string(&copy).unwrap(), "hello there");
        assert_eq!(host.calls(), [HostCall::OpenPath(copy.clone())]);
        assert!(host.events().is_empty());

        host.fail(Failing::OpenPath);
        let error = open_editor_copy(&state, &host, &transcript.id).unwrap_err();
        assert_eq!(error.code, "transcript_open_failed");
        assert_eq!(
            error.message,
            format!(
                "Could not open transcript file {}. {}",
                copy.display(),
                Failing::OpenPath.message()
            )
        );
        assert_eq!(host.calls().len(), 2);
        assert!(host.events().is_empty());
    }

    #[test]
    fn a_start_forgets_assistants_of_more_than_30_days_ago() {
        use crate::assistants::Action;
        let root = tempfile::tempdir().unwrap();
        let state = state_with(Database::in_memory().unwrap(), root.path());
        let ago = |days| Utc::now() - chrono::Duration::days(days);
        {
            let db = state.db().unwrap();
            for (name, days) in [("gone", 31), ("kept", 29)] {
                let (assistant, _) = db.add_assistant(name, ago(90)).unwrap();
                let read = Action::ReadNotes;
                db.add_assistant_activity(&assistant.id, ago(days), read, 1, None, None)
                    .unwrap();
                db.disconnect_assistant(&assistant.id, ago(days)).unwrap();
            }
        }
        run_startup_maintenance(&state, None, false);
        let db = state.db().unwrap();
        let assistants = db.assistants().unwrap();
        assert_eq!(assistants.len(), 1);
        assert_eq!(assistants[0].name, "kept");
        assert_eq!(db.assistant_activity(10).unwrap().len(), 1);
    }

    /// A transcript that is missing, or whose copy cannot be written, is
    /// never handed to the host.
    #[test]
    fn a_transcript_that_cannot_be_copied_is_never_opened() {
        let root = tempfile::tempdir().unwrap();
        let host = host_in(root.path());
        let state = state_with(Database::in_memory().unwrap(), root.path());

        let error = open_editor_copy(&state, &host, "no-such-id").unwrap_err();
        assert_eq!(error.code, "transcript_not_found");
        assert_eq!(error.message, "Transcript was not found.");

        let transcript = insert_with_audio(&state.db().unwrap(), "hello", "clip.wav");
        let copy = state.dirs().editor_copy(&transcript.id);
        fs::create_dir_all(&copy).unwrap();
        let error = open_editor_copy(&state, &host, &transcript.id).unwrap_err();
        assert_eq!(error.code, "transcript_export_failed");
        assert!(error.message.starts_with(&format!(
            "Could not write transcript file {}.",
            copy.display()
        )));
        fs::remove_dir(&copy).unwrap();

        let copies = state.dirs().editor_copies();
        fs::remove_dir(&copies).unwrap();
        write(&copies, b"a file where the folder goes");
        let error = open_editor_copy(&state, &host, &transcript.id).unwrap_err();
        assert_eq!(error.code, "transcript_export_failed");
        assert!(error.message.starts_with(&format!(
            "Could not create export folder {}.",
            copies.display()
        )));

        let poisoner = state.clone();
        let _ = std::thread::spawn(move || {
            let _db = poisoner.db().unwrap();
            panic!("poison the database lock");
        })
        .join();
        let error = open_editor_copy(&state, &host, &transcript.id).unwrap_err();
        assert_eq!(error.code, "database_lock_poisoned");

        assert!(host.calls().is_empty());
        assert!(host.events().is_empty());
    }
}
