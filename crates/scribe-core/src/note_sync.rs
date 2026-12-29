//! Auto-sync: when a note is saved and GitHub sync is enabled, push the day's
//! notes to a private GitHub repo off the dictation thread. A background worker
//! debounces a burst of saves into a single sync, and runs one that failed
//! again later by itself, unless it failed for something only the person can
//! put right.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};

use crate::backend::BackendState;
use crate::core::{Core, CoreCell, CoreLookup};
use crate::day_file::Removed;
use crate::error::CommandError;
use crate::github_backup::{DaysSeen, GitHubBackup, Rest, Retry, SyncError, SyncReport};
use crate::replacements_file::{self, ReplacementStore};
use crate::settings::AppSettings;
use crate::sync_history::{GitHubSyncActivity, SyncSource};
use crate::text_replace::TextReplacement;
use crate::transcript::Transcript;

/// Quiet period after the last note save before a sync fires, so rapid notes
/// collapse into one upload.
const DEBOUNCE: Duration = Duration::from_secs(3);

/// When a sync that failed runs again: after `first`, then twice as long
/// each time it fails again, up to `longest`. When GitHub says how long to
/// stay away, that long, but never less than `first`.
#[derive(Debug, Clone, Copy)]
struct Waits {
    first: Duration,
    longest: Duration,
}

/// GitHub asks for at least a minute when it does not say how long.
const WAITS: Waits = Waits {
    first: Duration::from_secs(60),
    longest: Duration::from_secs(30 * 60),
};

impl Waits {
    /// The wait after the sync failed `failures` times in a row.
    fn after(&self, retry: Retry, failures: u32) -> Duration {
        match retry {
            Retry::Refused(Some(wait)) => wait.max(self.first),
            Retry::Refused(None) | Retry::Failed => self
                .first
                .saturating_mul(2_u32.saturating_pow(failures.saturating_sub(1)))
                .min(self.longest),
        }
    }
}

/// Gathers the notes from the DB and syncs them to GitHub. Shared by the manual
/// `github_sync_now` command and the auto-sync worker. Blocking (DB + network),
/// so callers run it off the main thread. The DB lock is dropped before any
/// network call.
///
/// The sign-in is looked up under the shell's credential service
/// ([`Core::credential_service`]).
///
/// One that `was_on` when the attempt began and is off by now was stopped.
fn collect_and_sync(
    core: &Core,
    was_on: bool,
    seen: &mut DaysSeen,
) -> Result<SyncReport, SyncError> {
    collect_notes(
        core.backend(),
        core.replacements(),
        &core.credential_service(),
        was_on,
        seen,
    )
}

/// Runs one backup to `repo` for as long as its `switch` is on in the settings
/// and they name that repository; "Disconnect" clears both. Once they do not,
/// nothing more is asked of GitHub, and however the backup then ends it was
/// stopped: what the last request answered is no failure.
fn while_on<'a>(
    state: &BackendState,
    repo: &str,
    switch: impl Fn(&AppSettings) -> bool,
    connect: impl FnOnce() -> Result<GitHubBackup<'a>, SyncError>,
    send: impl FnOnce(&GitHubBackup) -> Result<SyncReport, SyncError>,
) -> Result<SyncReport, SyncError> {
    let wanted = || match state.db().and_then(|db| db.get_settings()) {
        Ok(settings) => switch(&settings) && settings.github_repo == repo,
        // Not turned off, as far as can be told; the backup itself needs the
        // database too and says what is wrong with it.
        Err(_) => true,
    };
    let result = connect().and_then(|backup| send(&backup.while_wanted(&wanted)));
    match result {
        Err(_) if !wanted() => Err(SyncError::stopped()),
        result => result,
    }
}

/// The backup to `repo` with what `access_token` answers. Offline when the
/// token has to be renewed is no sign-in error, so that is tried again.
fn connect<'a>(
    repo: &str,
    access_token: impl FnOnce() -> Result<String, CommandError>,
) -> Result<GitHubBackup<'a>, SyncError> {
    let token = access_token().map_err(|error| SyncError {
        retry: (error.code == "github_unreachable").then_some(Retry::Failed),
        ..SyncError::from(error)
    })?;
    Ok(GitHubBackup::new(token, repo)?)
}

/// What the notes' backup sends, as it is on this computer.
struct NotesHere {
    repo: String,
    notes: Vec<Transcript>,
    removed: Vec<Removed>,
    /// The replacements this computer last uploaded.
    uploaded: Vec<TextReplacement>,
}

impl NotesHere {
    fn read(db: &crate::db::Database, repo: String) -> Result<Self, CommandError> {
        Ok(Self {
            // The daily GitHub file is a clean notes-only log.
            notes: db.notes_for_backup(Utc::now())?,
            removed: removed_of(db, &repo, true)?,
            uploaded: db.github_replacements(&repo)?,
            repo,
        })
    }
}

/// What the dictations' backup sends, as it is on this computer.
struct DictationsHere {
    repo: String,
    dictations: Vec<Transcript>,
    removed: Vec<Removed>,
}

impl DictationsHere {
    fn read(db: &crate::db::Database, repo: String) -> Result<Self, CommandError> {
        Ok(Self {
            dictations: db.search_dictation_transcripts(100_000, 0)?.transcripts,
            removed: removed_of(db, &repo, false)?,
            repo,
        })
    }
}

fn collect_notes(
    state: &BackendState,
    replacements_store: &ReplacementStore,
    service: &str,
    was_on: bool,
    seen: &mut DaysSeen,
) -> Result<SyncReport, SyncError> {
    let here = {
        let db = state.db()?;
        let settings = db.get_settings()?;
        // Gate on the notes-sync setting, mirroring the all-transcripts gate in
        // collect_and_sync_all_transcripts: the worker (and Sync now) must not
        // push notes when only "Back up all transcripts" is on.
        if !settings.github_sync_enabled {
            if was_on {
                return Err(SyncError::stopped());
            }
            return Ok(SyncReport::default());
        }
        if !crate::github_oauth::has_stored_token(service) {
            return Err(CommandError::new(
                "github_not_signed_in",
                "Connect GitHub on the GitHub backup page first.",
            )
            .into());
        }
        if settings.github_repo.trim().is_empty() {
            return Err(CommandError::new(
                "github_repo_unset",
                "Set a GitHub repository (owner/name) on the GitHub backup page first.",
            )
            .into());
        }
        NotesHere::read(&db, settings.github_repo)?
    };

    // replacements.txt goes along with the notes, when it changed since the
    // last upload in this session.
    let replacements = pending_replacements(replacements_store);
    if here.notes.is_empty() && here.removed.is_empty() && replacements.is_none() {
        return Ok(SyncReport::default());
    }

    let result = while_on(
        state,
        &here.repo,
        |settings| settings.github_sync_enabled,
        || connect(&here.repo, || crate::github_oauth::access_token(service)),
        |backup| send_notes(state, backup, &here, replacements, seen),
    );
    clear_token_if_unauthorized(service, result)
}

/// Sends the notes, then replacements.txt when it is given with its hash. A
/// file GitHub does not take keeps nothing else back.
fn send_notes(
    state: &BackendState,
    backup: &GitHubBackup,
    here: &NotesHere,
    replacements: Option<(String, u64)>,
    seen: &mut DaysSeen,
) -> Result<SyncReport, SyncError> {
    let (mut report, mut failed) = if here.notes.is_empty() && here.removed.is_empty() {
        (SyncReport::default(), None)
    } else {
        let result = backup.sync_notes(&here.notes, &here.removed, seen);
        settle(state, &here.repo, &here.removed, result)?
    };
    if let Some((text, hash)) = replacements {
        match sync_replacements(backup, &text, &here.uploaded, seen) {
            Ok(written) => {
                let (rows, _) = replacements_file::parse(&text);
                state.db()?.save_github_replacements(&here.repo, &rows)?;
                *lock_uploaded() = Some(hash);
                report.files_written += u32::from(written);
            }
            Err(error) if error.rest.is_some() => {
                let retry = error.retry;
                let first = failed.get_or_insert(error);
                first.retry = first.retry.or(retry);
            }
            Err(error) => return Err(error),
        }
    }
    finish(report, failed)
}

/// Sends the dictations.
fn send_transcripts(
    state: &BackendState,
    backup: &GitHubBackup,
    here: &DictationsHere,
    seen: &mut DaysSeen,
) -> Result<SyncReport, SyncError> {
    let result = backup.sync_all_transcripts(&here.dictations, &here.removed, seen);
    let (report, failed) = settle(state, &here.repo, &here.removed, result)?;
    finish(report, failed)
}

/// After the daily files were sent to `repo`: what was `removed` here is gone
/// there too and needs no keeping, but for the days whose file was not backed
/// up. Answers what was done, and the error that names those.
fn settle(
    state: &BackendState,
    repo: &str,
    removed: &[Removed],
    result: Result<SyncReport, SyncError>,
) -> Result<(SyncReport, Option<SyncError>), SyncError> {
    let (rest, failed) = match result {
        Ok(report) => (
            Rest {
                report,
                ..Rest::default()
            },
            None,
        ),
        Err(mut error) => match error.rest.take() {
            Some(rest) => (rest, Some(error)),
            None => return Err(error),
        },
    };
    state
        .db()?
        .forget_github_removed(repo, removed, &rest.days_left)?;
    Ok((rest.report, failed))
}

/// The end of one backup: `failed` names files that were left out.
fn finish(report: SyncReport, failed: Option<SyncError>) -> Result<SyncReport, SyncError> {
    match failed {
        None => Ok(report),
        Some(error) => Err(SyncError {
            rest: Some(Rest {
                report,
                ..Rest::default()
            }),
            ..error
        }),
    }
}

/// What was deleted or edited here among the notes, or the dictations, and is
/// to leave `repo` with the backup that begins. Where and in which time zone
/// it backs up is remembered first, for what is deleted later.
fn removed_of(
    db: &crate::db::Database,
    repo: &str,
    note: bool,
) -> Result<Vec<Removed>, CommandError> {
    db.remember_github_repo(repo)?;
    db.remember_github_zone()?;
    let mut removed = db.github_removed_from(repo)?;
    removed.retain(|entry| entry.note == note);
    Ok(removed)
}

/// Writes `text`, this computer's replacements.txt, to the backup together
/// with the replacements only the backup has, so a new computer adds to the
/// saved list and never replaces it. One that is in the backup but not here
/// was deleted here when this computer `uploaded` it before; then it goes.
fn sync_replacements(
    backup: &GitHubBackup,
    text: &str,
    uploaded: &[TextReplacement],
    seen: &mut DaysSeen,
) -> Result<bool, SyncError> {
    let heard = |row: &TextReplacement| row.from.trim().to_lowercase();
    backup.sync_file(REPLACEMENTS_PATH, seen, |there| {
        let (mut only_there, _) = replacements_file::parse(there.unwrap_or_default());
        only_there.retain(|row| !uploaded.iter().any(|known| heard(known) == heard(row)));
        let (merged, _, _) = replacements_file::append_rows(text, &only_there);
        Some(merged)
    })
}

/// Where replacements.txt is kept in the backup repository.
const REPLACEMENTS_PATH: &str = "scribe/replacements.txt";

fn lock_uploaded() -> std::sync::MutexGuard<'static, Option<u64>> {
    static UPLOADED: std::sync::Mutex<Option<u64>> = std::sync::Mutex::new(None);
    UPLOADED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// replacements.txt and its hash, when it holds replacements that this
/// session hasn't uploaded yet. A list with none (a new install's, a file
/// that was lost) is never uploaded: it would take the saved one's place.
fn pending_replacements(store: &ReplacementStore) -> Option<(String, u64)> {
    use std::hash::{Hash, Hasher};
    let text = std::fs::read_to_string(store.path()).ok()?;
    if replacements_file::parse(&text).0.is_empty() {
        return None;
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    let hash = hasher.finish();
    (*lock_uploaded() != Some(hash)).then_some((text, hash))
}

/// When a GitHub call comes back `github_unauthorized` (HTTP 401 — the token was
/// revoked or expired), drop the dead token from the keyring so `github_status`
/// immediately flips to not-connected and the UI prompts a reconnect. The Err is
/// still returned for the caller to log. Sign-out is best-effort; its own failure
/// never masks the original error.
fn clear_token_if_unauthorized(
    service: &str,
    result: Result<SyncReport, SyncError>,
) -> Result<SyncReport, SyncError> {
    if let Err(SyncError { error, .. }) = &result {
        if error.code == "github_unauthorized" {
            let _ = crate::github_oauth::sign_out(service);
        }
    }
    result
}

/// Backs up every DICTATION transcript to the repo's distinct `transcripts/`
/// folder when `github_sync_all_transcripts` is on. Notes are deliberately
/// excluded here: they already sync as the curated daily log via
/// `collect_and_sync`/`sync_notes`, so this covers only the ordinary dictation
/// transcripts that the notes path skips — together the two give a full backup
/// without writing any transcript into both folders. Blocking (DB + network),
/// so callers run it off the main thread; the DB lock is dropped before the
/// network call. A no-op (empty report) when the setting is off or there are no
/// dictation transcripts.
///
/// One that `was_on` when the attempt began and was turned off while the
/// notes were sent was stopped.
fn collect_and_sync_all_transcripts(
    core: &Core,
    was_on: bool,
    seen: &mut DaysSeen,
) -> Result<SyncReport, SyncError> {
    collect_transcripts(core.backend(), &core.credential_service(), was_on, seen)
}

fn collect_transcripts(
    state: &BackendState,
    service: &str,
    was_on: bool,
    seen: &mut DaysSeen,
) -> Result<SyncReport, SyncError> {
    let here = {
        let db = state.db()?;
        let settings = db.get_settings()?;
        if !settings.github_sync_all_transcripts {
            if was_on {
                return Err(SyncError::stopped());
            }
            return Ok(SyncReport::default());
        }
        if !crate::github_oauth::has_stored_token(service) {
            return Err(CommandError::new(
                "github_not_signed_in",
                "Connect GitHub on the GitHub backup page first.",
            )
            .into());
        }
        if settings.github_repo.trim().is_empty() {
            return Err(CommandError::new(
                "github_repo_unset",
                "Set a GitHub repository (owner/name) on the GitHub backup page first.",
            )
            .into());
        }
        DictationsHere::read(&db, settings.github_repo)?
    };

    if here.dictations.is_empty() && here.removed.is_empty() {
        return Ok(SyncReport::default());
    }

    let result = while_on(
        state,
        &here.repo,
        |settings| settings.github_sync_all_transcripts,
        || connect(&here.repo, || crate::github_oauth::access_token(service)),
        |backup| send_transcripts(state, backup, &here, seen),
    );
    clear_token_if_unauthorized(service, result)
}

#[derive(Debug)]
pub struct SyncAttempt {
    pub repo: String,
    pub report: SyncReport,
    pub error: Option<CommandError>,
    /// Whether the backup tries again by itself, and when.
    pub retry: Option<Retry>,
    /// The backups that were turned off before they were done.
    stopped: Backups,
}

/// Some of the two backups, each with its switch in the settings.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Backups {
    notes: bool,
    all_transcripts: bool,
}

impl Backups {
    /// Those that are on and have a repository to go to.
    fn on(settings: &AppSettings) -> Self {
        let repo = !settings.github_repo.trim().is_empty();
        Self {
            notes: repo && settings.github_sync_enabled,
            all_transcripts: repo && settings.github_sync_all_transcripts,
        }
    }
}

impl SyncAttempt {
    pub fn into_result(self) -> Result<SyncReport, CommandError> {
        match self.error {
            Some(error) => Err(error),
            None => Ok(self.report),
        }
    }
}

/// Runs both configured backup paths so one destination can still succeed when
/// the other fails. The first failure is returned while successful progress is
/// retained for persisted health reporting. Once GitHub refuses requests the
/// second path is left for the next attempt.
fn collect_sync_attempt(core: &Core, seen: &mut DaysSeen) -> SyncAttempt {
    let settings = match core.backend().db().and_then(|db| db.get_settings()) {
        Ok(settings) => settings,
        Err(error) => {
            return SyncAttempt {
                repo: String::new(),
                report: SyncReport::default(),
                error: Some(error),
                retry: Some(Retry::Failed),
                stopped: Backups::default(),
            }
        }
    };
    let on = Backups::on(&settings);
    core.note_sync().begins(on);
    let notes = collect_and_sync(core, on.notes, seen);
    combine_sync_results(settings.github_repo, notes, || {
        collect_and_sync_all_transcripts(core, on.all_transcripts, seen)
    })
}

/// "Sync now" (`github_sync_now`, and the native GitHub backup page): pushes
/// the notes and, when "Back up all transcripts" is on, every dictation, so a
/// user who enabled only that backup is not met with a no-op. Serialized
/// against the debounce worker (the same daily file is never written twice
/// at once) and recorded as a manual attempt whatever its outcome. The worker
/// tries again later when it failed, as after its own. A file GitHub did not
/// take before is tried again at once. Blocking.
pub fn sync_now(core: &Core) -> Result<SyncReport, CommandError> {
    sync_now_with(core, collect_sync_attempt)
}

/// [`sync_now`] over any way of syncing, so tests need no GitHub sign-in.
fn sync_now_with(
    core: &Core,
    sync: impl FnOnce(&Core, &mut DaysSeen) -> SyncAttempt,
) -> Result<SyncReport, CommandError> {
    // Held for the whole sync.
    let mut seen = core.backend().github_sync_lock();
    let began = Instant::now();
    seen.try_rejected_again();
    let attempt = conclude(core, SyncSource::Manual, sync(core, &mut seen));
    core.note_sync().synced(Ended {
        began,
        ..Ended::now(attempt.retry)
    });
    attempt.into_result()
}

/// Ends an attempt: saves its outcome, but for one that was stopped. When the
/// settings no longer name its repository (disconnected, or another one),
/// how it went there no longer matters: it was stopped, and while a backup is
/// on the new repository is next. A backup that was stopped and is on again
/// goes on by itself, and one that is still off once it is on.
fn conclude(core: &Core, source: SyncSource, mut attempt: SyncAttempt) -> SyncAttempt {
    // "Disconnect" holds this lock from the token to the settings, so an
    // attempt that found the token gone sees the settings cleared too.
    let _writes = crate::settings_store::lock(core.backend().settings_writes());
    let settings = core.backend().db().and_then(|db| db.get_settings());
    if let Ok(settings) = settings {
        if attempt.repo.is_empty() {
            // Not known: the settings could not be read as it began.
            attempt.repo = settings.github_repo.clone();
        } else if settings.github_repo != attempt.repo {
            if attempt.error.take().is_some() {
                attempt.stopped = Backups {
                    notes: true,
                    all_transcripts: true,
                };
            }
            attempt.report.stopped = true;
            if backup_on(core.backend()) {
                attempt.retry = attempt.retry.or(Some(Retry::Failed));
            }
        }
        core.note_sync().was_stopped(attempt.stopped);
        core.note_sync().finish_stopped(&settings);
    }
    if attempt.error.is_some() || !attempt.report.stopped {
        record_sync_attempt(core, source, &attempt);
    }
    attempt
}

/// Saves the outcome of a sync attempt as the GitHub backup activity.
pub fn record_sync_attempt(core: &Core, source: SyncSource, attempt: &SyncAttempt) {
    record_attempt(core.backend(), source, attempt);
}

fn record_attempt(state: &BackendState, source: SyncSource, attempt: &SyncAttempt) {
    let save = (|| -> Result<(), CommandError> {
        let db = state.db()?;
        let activity = GitHubSyncActivity::from_attempt(
            source,
            attempt.repo.clone(),
            &attempt.report,
            attempt.error.as_ref(),
        );
        db.save_github_sync_activity(&activity)
    })();
    if let Err(error) = save {
        log::warn!("Could not save GitHub backup status: {}", error.message);
    }
}

fn combine_sync_results(
    repo: String,
    notes: Result<SyncReport, SyncError>,
    transcripts: impl FnOnce() -> Result<SyncReport, SyncError>,
) -> SyncAttempt {
    let refused = matches!(
        notes,
        Err(SyncError {
            retry: Some(Retry::Refused(_)),
            ..
        })
    );
    let transcripts = (!refused).then(transcripts);
    let mut report = SyncReport::default();
    let mut first_error: Option<SyncError> = None;
    let mut retry = None;
    let was_stopped =
        |result: &Result<_, SyncError>| result.as_ref().is_err_and(SyncError::is_stopped);
    let stopped = Backups {
        notes: was_stopped(&notes),
        all_transcripts: transcripts.as_ref().is_some_and(was_stopped),
    };
    for result in std::iter::once(notes).chain(transcripts) {
        match result {
            Err(next) if next.is_stopped() => {}
            Ok(next) => {
                report.synced_notes += next.synced_notes;
                report.files_written += next.files_written;
            }
            Err(next) => {
                if let Some(rest) = &next.rest {
                    report.synced_notes += rest.report.synced_notes;
                    report.files_written += rest.report.files_written;
                }
                // The later one counts: only it can be a refusal.
                retry = next.retry.or(retry);
                // What ended a backup matters more than a file it left out.
                let matters_more = |first: &SyncError| first.rest.is_some() && next.rest.is_none();
                if first_error.as_ref().is_none_or(matters_more) {
                    first_error = Some(next);
                }
            }
        }
    }
    report.stopped = stopped != Backups::default() && report.files_written == 0;
    SyncAttempt {
        repo,
        report,
        error: first_error.map(|first| first.error),
        retry,
        stopped,
    }
}

/// Owns the channel that note-save events are pushed onto. Clones share the
/// channel; the `Core` holds one. The thread ends once every clone is dropped,
/// or at the next signal after the `Core` is gone, but nothing may rely on
/// drop to finish a sync: the app ends the thread with the process.
#[derive(Clone)]
pub struct NoteSyncWorker {
    tx: Sender<Signal>,
    /// The backups that were stopped and have not begun again since.
    stopped: Arc<Mutex<Backups>>,
}

/// What the worker is told.
enum Signal {
    /// Something was saved that the backup does not have yet, or deleted that
    /// it still has.
    Saved,
    /// "Sync now" ran.
    Synced(Ended),
    /// Another account or repository is backed up to since then.
    Switched(Instant),
    /// A saved note may go to the backup from this time on.
    HeldUntil(DateTime<Utc>),
}

/// How a sync ended.
struct Ended {
    /// Taken before the account and the repository were looked up.
    began: Instant,
    /// Taken before the next sync could start, so of two that ran one after
    /// the other the later one counts, however late the worker hears of it.
    at: Instant,
    /// Whether it is to be tried again.
    retry: Option<Retry>,
}

impl Ended {
    /// One nothing can have changed under: the worker, which hears of a
    /// switch only after its own sync, needs no more.
    fn now(retry: Option<Retry>) -> Self {
        let at = Instant::now();
        Self {
            began: at,
            at,
            retry,
        }
    }
}

impl NoteSyncWorker {
    /// Spawns the background debounce-and-sync thread. The worker starts
    /// before the `Core` exists (the `Core` holds the worker): it finds the `Core`
    /// through `cell` once per sync and drops it when the sync ends. It never
    /// stores a strong `Core`, so dropping the last `Core` closes the channel
    /// and ends the thread, when the `Core` holds the last sender. If another
    /// sender outlives the `Core`, the thread ends at its next note-saved
    /// signal, which finds the `Core` gone. Until the cell is filled it polls
    /// every 50 ms and drops no note-saved signal.
    pub fn spawn(cell: CoreCell) -> Self {
        Self::start(move || cell.lookup(), sync_if_on, DEBOUNCE, WAITS).0
    }

    /// Starts the thread over any way of finding the engine, so tests can run
    /// the whole worker on a stand-in engine. Returns the thread's handle too
    /// (`None` when the thread could not start).
    fn start<C: Send + 'static>(
        find_core: impl Fn() -> CoreLookup<C> + Send + 'static,
        sync: impl Fn(&C) -> Ended + Send + 'static,
        debounce: Duration,
        waits: Waits,
    ) -> (Self, Option<thread::JoinHandle<()>>) {
        let (tx, rx) = crossbeam_channel::unbounded();
        let handle = thread::Builder::new()
            .name("scribe-note-sync".into())
            .spawn(move || worker_loop(find_core, sync, debounce, waits, rx))
            .ok();
        let stopped = Arc::default();
        (Self { tx, stopped }, handle)
    }

    fn lock_stopped(&self) -> std::sync::MutexGuard<'_, Backups> {
        self.stopped
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// An attempt begins with these backups `on`: none of them is left over
    /// any more.
    fn begins(&self, on: Backups) {
        let mut left = self.lock_stopped();
        left.notes &= !on.notes;
        left.all_transcripts &= !on.all_transcripts;
    }

    /// An attempt ended with these backups `stopped` before they were done.
    fn was_stopped(&self, stopped: Backups) {
        let mut left = self.lock_stopped();
        left.notes |= stopped.notes;
        left.all_transcripts |= stopped.all_transcripts;
    }

    /// Runs a sync when a backup that was stopped is on in `settings`. Asked
    /// under the settings write lock when an attempt ends and when a setting
    /// changes, so whichever comes later sees both.
    pub(crate) fn finish_stopped(&self, settings: &AppSettings) {
        let on = Backups::on(settings);
        let left = *self.lock_stopped();
        if (left.notes && on.notes) || (left.all_transcripts && on.all_transcripts) {
            self.notify();
        }
    }

    /// Signals that something was saved, changed or deleted that the backup
    /// holds another way. The worker debounces, then syncs, when a backup is
    /// on. Cheap and non-blocking; safe to call from the dictation path.
    pub fn notify(&self) {
        let _ = self.tx.send(Signal::Saved);
    }

    /// Signals that a note was saved that is held from the backup until `time`
    /// (`Database::notes_for_backup`): the worker syncs then. Each held note
    /// needs its own call; [`Core::new`] makes it for those held since before
    /// this start.
    pub fn notify_at(&self, time: DateTime<Utc>) {
        let _ = self.tx.send(Signal::HeldUntil(time));
    }

    /// [`Self::notify_at`] for every note still held when Scribe starts, so a
    /// restart doesn't lose the wait. One whose time came while Scribe was
    /// closed goes at once, when notes are backed up. So does what was deleted
    /// or corrected while GitHub could not be reached.
    pub(crate) fn wait_for_held_notes(&self, state: &BackendState) {
        match state.db().and_then(|db| removals_wait(&db)) {
            Ok(true) => self.notify(),
            Ok(false) => {}
            Err(error) => log::warn!(
                "Deleted entries leave the GitHub backup with the next one: {}",
                error.message
            ),
        }
        let held = state.db().and_then(|db| {
            let on = db.get_settings()?.github_sync_enabled;
            let mut times = db.held_backup_times()?;
            let now = Utc::now();
            times.retain(|time| on || *time > now);
            Ok(times)
        });
        match held {
            Ok(times) => times.into_iter().for_each(|time| self.notify_at(time)),
            Err(error) => log::warn!(
                "Notes held from the GitHub backup go with the next one: {}",
                error.message
            ),
        }
    }

    /// Says how a sync the worker did not run itself ended: one to try again
    /// is tried by the worker later, and any other ends its wait to do so.
    fn synced(&self, ended: Ended) {
        let _ = self.tx.send(Signal::Synced(ended));
    }

    /// The backup goes to another account or repository from now on: how long
    /// the one before asked to wait no longer counts, and what was waiting
    /// for that goes at once.
    pub fn switched(&self) {
        let _ = self.tx.send(Signal::Switched(Instant::now()));
    }
}

/// Whether a backup that is on has something to take out of its repository.
/// Remembers that one: it can be from before this version kept a list.
fn removals_wait(db: &crate::db::Database) -> Result<bool, CommandError> {
    let settings = db.get_settings()?;
    db.remember_github_repo(&settings.github_repo)?;
    let on = Backups::on(&settings);
    if on == Backups::default() {
        return Ok(false);
    }
    let removed = db.github_removed_from(&settings.github_repo)?;
    Ok(removed.iter().any(|gone| {
        if gone.note {
            on.notes
        } else {
            on.all_transcripts
        }
    }))
}

/// How often the worker looks for the engine while it is not managed yet.
const CORE_POLL: Duration = Duration::from_millis(50);

/// Waits for the engine, which the shell builds after it starts this worker.
/// Returns `None`, and the thread ends, when the engine is gone for good or
/// the channel disconnects (the app is shutting down); otherwise a
/// note-saved signal is never dropped whatever the startup timing.
fn wait_for_core<C>(
    find_core: &impl Fn() -> CoreLookup<C>,
    rx: &Receiver<Signal>,
    held: &mut Held,
) -> Option<C> {
    loop {
        match find_core() {
            CoreLookup::Ready(core) => return Some(core),
            CoreLookup::Gone => {
                log::info!("The engine is gone; automatic GitHub backup stops");
                return None;
            }
            CoreLookup::NotFilled => {}
        }
        match rx.recv_timeout(CORE_POLL) {
            // The sync that follows may be too early for this one.
            Ok(Signal::HeldUntil(time)) => held.add(time),
            // More saves while waiting: the sync that follows covers them.
            Ok(_) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return None,
        }
    }
}

/// A sync to run again.
struct Pending {
    at: Instant,
    /// GitHub refused: a new save waits for `at` too.
    refused: bool,
}

/// When the notes held from the backup may go there. Kept as clock times, as
/// the database has them: the clock can be set while the worker waits.
#[derive(Default)]
struct Held(BTreeSet<DateTime<Utc>>);

impl Held {
    fn add(&mut self, time: DateTime<Utc>) {
        self.0.insert(time);
    }

    /// When the first of them is due, as far as the clock says now.
    fn due(&self) -> Option<Instant> {
        let wait = *self.0.first()? - Utc::now();
        // One already due has a wait below zero.
        Some(Instant::now() + wait.to_std().unwrap_or_default())
    }

    /// Drops those whose time has come, and says whether there was one.
    fn take_due(&mut self) -> bool {
        let now = Utc::now();
        let before = self.0.len();
        self.0.retain(|time| *time > now);
        self.0.len() < before
    }
}

/// Syncs once saves have been quiet for `debounce`, when a held note's time
/// has come, and again after a sync that failed, when it is worth it. It only
/// ever waits on the channel, so it ends as soon as that closes.
fn worker_loop<C>(
    find_core: impl Fn() -> CoreLookup<C>,
    sync: impl Fn(&C) -> Ended,
    debounce: Duration,
    waits: Waits,
    rx: Receiver<Signal>,
) {
    // When the saves so far have been quiet for long enough.
    let mut saved: Option<Instant> = None;
    let mut again: Option<Pending> = None;
    let mut held = Held::default();
    let mut failures = 0;
    // How things stood then; what is heard of from before it is old news.
    let mut known_at: Option<Instant> = None;
    let mut switched_at: Option<Instant> = None;
    loop {
        let due = match (saved, &again) {
            (Some(saved), Some(again)) if again.refused => Some(saved.max(again.at)),
            (Some(saved), _) => Some(saved),
            (None, again) => again.as_ref().map(|again| again.at),
        };
        let next = [due, held.due()].into_iter().flatten().min();
        let signal = match next {
            Some(due) => rx.recv_deadline(due),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let Ended { began, at, retry } = match signal {
            Ok(Signal::Saved) => {
                saved = Some(Instant::now() + debounce);
                continue;
            }
            Ok(Signal::HeldUntil(time)) => {
                held.add(time);
                continue;
            }
            Ok(Signal::Synced(ended)) => ended,
            Ok(Signal::Switched(at)) => {
                known_at = known_at.max(Some(at));
                switched_at = Some(at);
                failures = 0;
                if again.take().is_some() && saved.is_none() {
                    saved = Some(Instant::now() + debounce);
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return, // the app is shutting down
            Err(RecvTimeoutError::Timeout) => {
                // A held note whose time has come is like one just saved: it
                // waits when GitHub refuses. When the clock was set back, its
                // time has not come and it is waited for again.
                if held.take_due() && saved.is_none() {
                    saved = Some(Instant::now());
                }
                if due.is_none_or(|due| Instant::now() < due) {
                    continue;
                }
                let Some(core) = wait_for_core(&find_core, &rx, &mut held) else {
                    return;
                };
                saved = None;
                sync(&core)
            }
        };
        // It may have gone to the account or repository from before: what it
        // could not send goes to the new one, which asked for no wait.
        if switched_at.is_some_and(|switched_at| began < switched_at) {
            if retry.is_some() && saved.is_none() {
                saved = Some(Instant::now() + debounce);
            }
            continue;
        }
        if known_at.is_some_and(|known_at| at < known_at) {
            continue;
        }
        known_at = Some(at);
        failures = if retry.is_some() { failures + 1 } else { 0 };
        again = retry.map(|retry| {
            let wait = waits.after(retry, failures);
            log::info!("GitHub backup tries again in {} s", wait.as_secs());
            Pending {
                at: at + wait,
                refused: matches!(retry, Retry::Refused(_)),
            }
        });
    }
}

/// The worker's sync, while a backup is on: one that was turned off, or an
/// account that was disconnected, since the worker was told ends its tries.
fn sync_if_on(core: &Core) -> Ended {
    if !backup_on(core.backend()) {
        return Ended::now(None);
    }
    sync_automatically(core)
}

fn backup_on(state: &BackendState) -> bool {
    state
        .db()
        .and_then(|db| db.get_settings())
        .is_ok_and(|settings| settings.github_sync_enabled || settings.github_sync_all_transcripts)
}

fn sync_automatically(core: &Core) -> Ended {
    // Serialize this whole sync against a manual "Sync now" so the same
    // daily file is never PUT concurrently. Acquired once here (not inside
    // the collect_* helpers) to stay re-entrancy-/deadlock-free, and held
    // across both collect calls below. Dropped at the end of the sync.
    let mut seen = core.backend().github_sync_lock();

    // A github_unauthorized error has already cleared the dead token inside
    // collect_*, so by the time we record this attempt connection state is
    // clean. Both configured paths run even if one fails.
    let attempt = collect_sync_attempt(core, &mut seen);
    let attempt = conclude(core, SyncSource::Automatic, attempt);
    log_automatic_attempt(&attempt);
    Ended::now(attempt.retry)
}

/// The log's line for an automatic backup. A failure is named by its code
/// only: its message can name the GitHub account and the repository.
fn log_automatic_attempt(attempt: &SyncAttempt) {
    let SyncReport {
        synced_notes,
        files_written,
        stopped,
    } = attempt.report;
    if let Some(error) = &attempt.error {
        log::warn!(
            "Automatic GitHub backup failed ({}) after syncing {synced_notes} item(s) into {files_written} file(s)",
            error.code
        );
    } else if stopped {
        log::info!("Automatic GitHub backup stopped: it was turned off or goes elsewhere now");
    } else {
        log::info!(
            "Automatically backed up {synced_notes} item(s) into {files_written} GitHub file(s)"
        );
    }
}

#[cfg(test)]
mod deletion_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn report(items: u32, files: u32) -> Result<SyncReport, SyncError> {
        Ok(SyncReport {
            synced_notes: items,
            files_written: files,
            ..SyncReport::default()
        })
    }

    fn state(root: &std::path::Path) -> BackendState {
        BackendState::new(
            crate::db::Database::in_memory().unwrap(),
            root.join("cache").join("recordings"),
            crate::data_hygiene::DataDirs {
                data_dir: root.join("data"),
                cache_dir: root.join("cache"),
            },
        )
    }

    #[test]
    fn both_backups_are_no_ops_while_their_settings_are_off() {
        let dir = tempfile::tempdir().unwrap();
        let state = state(dir.path());
        let store = ReplacementStore::open(dir.path().join("replacements.txt"), &[]);
        // Both off explicitly, whatever the defaults are, so neither path can
        // reach the keychain or the network.
        let mut settings = state.db().unwrap().get_settings().unwrap();
        settings.github_sync_enabled = false;
        settings.github_sync_all_transcripts = false;
        state.db().unwrap().save_settings(&settings).unwrap();
        let notes = collect_notes(&state, &store, "test", false, &mut DaysSeen::default()).unwrap();
        assert_eq!((notes.synced_notes, notes.files_written), (0, 0));
        let all = collect_transcripts(&state, "test", false, &mut DaysSeen::default()).unwrap();
        assert_eq!((all.synced_notes, all.files_written), (0, 0));
        // Turned off since the attempt began: stopped.
        let stopped = collect_notes(&state, &store, "test", true, &mut DaysSeen::default());
        assert!(stopped.unwrap_err().is_stopped());
        let stopped = collect_transcripts(&state, "test", true, &mut DaysSeen::default());
        assert!(stopped.unwrap_err().is_stopped());
    }

    #[test]
    fn a_recorded_attempt_reads_back_as_the_sync_activity() {
        let dir = tempfile::tempdir().unwrap();
        let state = state(dir.path());
        let attempt = SyncAttempt {
            repo: "alice/notes".into(),
            report: SyncReport {
                synced_notes: 2,
                files_written: 1,
                ..SyncReport::default()
            },
            error: Some(CommandError::new("github_unauthorized", "revoked")),
            retry: None,
            stopped: Backups::default(),
        };
        record_attempt(&state, SyncSource::Manual, &attempt);
        let activity = state.db().unwrap().get_github_sync_activity().unwrap();
        let activity = activity.expect("the attempt was saved");
        assert_eq!(activity.repo, "alice/notes");
        assert_eq!(activity.source, SyncSource::Manual);
        assert_eq!(activity.synced_items, 2);
        assert_eq!(activity.error_code.as_deref(), Some("github_unauthorized"));
    }

    #[test]
    fn a_failed_backups_log_line_names_no_repository() {
        crate::test_log::start();
        let refused = Err(CommandError::new(
            "github_repo_public",
            "The repository heron/heron-diary is public.",
        )
        .into());
        let attempt = combine_sync_results("heron/heron-diary".into(), report(2, 1), || refused);
        log_automatic_attempt(&attempt);
        assert_eq!(crate::test_log::lines_with("heron"), Vec::<String>::new());
        assert_eq!(
            crate::test_log::lines_with("(github_repo_public)"),
            ["[WARN] Automatic GitHub backup failed (github_repo_public) after syncing 2 item(s) into 1 file(s)"]
        );
    }

    #[test]
    fn a_blank_replacements_file_is_not_pending() {
        let dir = tempfile::tempdir().unwrap();
        let empty = ReplacementStore::open(dir.path().join("replacements.txt"), &[]);
        // As a new install's file is: the header and nothing else.
        assert!(pending_replacements(&empty).is_none());
        std::fs::write(empty.path(), "  \n").unwrap();
        assert!(pending_replacements(&empty).is_none());
    }

    /// One upload of `text` over a backup that holds `there`: the file it
    /// writes.
    fn uploaded_file(text: &str, there: &str, uploaded: &[TextReplacement]) -> String {
        use base64::Engine as _;
        let base64 = base64::engine::general_purpose::STANDARD;
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let base = format!("http://{}", server.server_addr().to_ip().unwrap());
        let file = serde_json::json!({
            "sha": "s1", "encoding": "base64", "content": base64.encode(there),
        });
        let answers = [r#"{"private":true}"#.to_string(), file.to_string()];
        let github = thread::spawn(move || {
            for answer in answers {
                let request = server.recv().unwrap();
                request
                    .respond(tiny_http::Response::from_string(answer))
                    .unwrap();
            }
            let mut put = server.recv().unwrap();
            let body: serde_json::Value = serde_json::from_reader(put.as_reader()).unwrap();
            put.respond(tiny_http::Response::from_string("{}")).unwrap();
            body["content"].as_str().unwrap().to_string()
        });
        let backup = GitHubBackup::with_base("tok", "alice", "notes", &base);
        assert!(sync_replacements(&backup, text, uploaded, &mut DaysSeen::default()).unwrap());
        String::from_utf8(base64.decode(github.join().unwrap()).unwrap()).unwrap()
    }

    /// A new computer with one replacement of its own adds it to the saved
    /// list; one this computer uploaded and then deleted goes.
    #[test]
    fn a_new_computer_adds_to_the_saved_replacements() {
        let there = "# saved\nclawed -> Claude\nversal -> Vercel\n";
        let first = uploaded_file("teh -> the\n", there, &[]);
        assert_eq!(
            replacements_file::parse(&first)
                .0
                .iter()
                .map(|row| row.from.as_str())
                .collect::<Vec<_>>(),
            ["teh", "clawed", "versal"]
        );

        let (uploaded, _) = replacements_file::parse("teh -> the\nadn -> and\n");
        let there = "teh -> the\nadn -> and\nclawed -> Claude\n";
        assert_eq!(
            uploaded_file("adn -> And\n", there, &uploaded),
            "adn -> And\nclawed -> Claude\n"
        );
    }

    /// A list the backup already has as it is, is not written again.
    #[test]
    fn unchanged_replacements_are_not_written_again() {
        let github = crate::github_backup::fake_github::FakeGitHub::start();
        let backup = GitHubBackup::with_base("tok", "alice", "notes", &github.base);
        github.change(REPLACEMENTS_PATH, Some("clawed -> Claude\n"));
        let text = "teh -> the\n";
        let (uploaded, _) = replacements_file::parse(text);
        let seen = &mut DaysSeen::default();
        assert!(sync_replacements(&backup, text, &uploaded, seen).unwrap());
        let merged = github.text(REPLACEMENTS_PATH).unwrap();
        assert!(!sync_replacements(&backup, text, &uploaded, seen).unwrap());
        assert_eq!(github.text(REPLACEMENTS_PATH).unwrap(), merged);
        let asked = github.asked();
        let writes = asked.iter().filter(|line| line.starts_with("PUT"));
        assert_eq!(writes.count(), 1, "{asked:?}");
    }

    #[test]
    fn what_was_uploaded_is_remembered_for_its_repository() {
        let dir = tempfile::tempdir().unwrap();
        let state = state(dir.path());
        let db = state.db().unwrap();
        let (rows, _) = replacements_file::parse("teh -> the\n");
        assert!(db.github_replacements("a/b").unwrap().is_empty());
        db.save_github_replacements("a/b", &rows).unwrap();
        assert_eq!(db.github_replacements("a/b").unwrap(), rows);
        assert!(db.github_replacements("a/other").unwrap().is_empty());
    }

    #[test]
    fn replacements_are_pending_until_their_hash_is_uploaded() {
        let dir = tempfile::tempdir().unwrap();
        let store = ReplacementStore::open(dir.path().join("replacements.txt"), &[]);
        std::fs::write(store.path(), "teh => the\n").unwrap();
        // Only this test touches the uploaded hash.
        *lock_uploaded() = None;

        let (text, hash) = pending_replacements(&store).expect("new text is pending");
        assert_eq!(text, "teh => the\n");

        // Once that text is uploaded it is no longer pending ...
        *lock_uploaded() = Some(hash);
        assert!(pending_replacements(&store).is_none());

        // ... until the file changes.
        std::fs::write(store.path(), "teh => the\nadn => and\n").unwrap();
        assert!(pending_replacements(&store).is_some());
        *lock_uploaded() = None;
    }

    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A stand-in engine that is not built for the first `polls` lookups.
    fn ready_after(seen: &AtomicUsize, polls: usize, engine: u32) -> CoreLookup<u32> {
        if seen.fetch_add(1, Ordering::SeqCst) >= polls {
            CoreLookup::Ready(engine)
        } else {
            CoreLookup::NotFilled
        }
    }

    /// How long a test waits for the worker before it fails.
    const TEST_DEADLINE: Duration = Duration::from_secs(10);

    /// Joins `thread`, failing the test instead of hanging it when the
    /// thread does not end within [`TEST_DEADLINE`].
    fn join_within_deadline(thread: thread::JoinHandle<()>) {
        let (ended, has_ended) = crossbeam_channel::bounded(1);
        thread::spawn(move || {
            let _ = ended.send(thread.join());
        });
        has_ended
            .recv_timeout(TEST_DEADLINE)
            .expect("the worker thread never ended")
            .expect("the worker thread panicked");
    }

    fn wait_until(what: &str, done: impl Fn() -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(std::time::Instant::now() < deadline, "timed out: {what}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn the_worker_keeps_waiting_for_an_engine_that_never_comes() {
        let (tx, rx) = crossbeam_channel::unbounded();
        let polls = Arc::new(AtomicUsize::new(0));
        let syncs = Arc::new(AtomicUsize::new(0));
        let (seen_polls, seen_syncs) = (polls.clone(), syncs.clone());
        let worker = thread::spawn(move || {
            worker_loop(
                move || {
                    seen_polls.fetch_add(1, Ordering::SeqCst);
                    CoreLookup::<u32>::NotFilled
                },
                move |_| {
                    seen_syncs.fetch_add(1, Ordering::SeqCst);
                    Ended::now(None)
                },
                Duration::from_millis(5),
                WAITS,
                rx,
            )
        });
        tx.send(Signal::Saved).unwrap();
        // It polls past the debounce instead of giving up on the signal.
        wait_until("the worker polling for the engine", || {
            polls.load(Ordering::SeqCst) >= 3
        });
        assert!(!worker.is_finished());
        drop(tx);
        worker.join().unwrap();
        assert_eq!(syncs.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn the_worker_syncs_once_when_the_engine_appears_late() {
        let (tx, rx) = crossbeam_channel::unbounded();
        let polls = Arc::new(AtomicUsize::new(0));
        let synced = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (seen_polls, seen_synced) = (polls.clone(), synced.clone());
        let worker = thread::spawn(move || {
            worker_loop(
                move || ready_after(&seen_polls, 3, 7u32),
                move |core| {
                    seen_synced.lock().unwrap().push(*core);
                    Ended::now(None)
                },
                Duration::from_millis(5),
                WAITS,
                rx,
            )
        });
        tx.send(Signal::Saved).unwrap();
        wait_until("the sync", || !synced.lock().unwrap().is_empty());
        drop(tx);
        worker.join().unwrap();
        assert_eq!(*synced.lock().unwrap(), vec![7]);
    }

    #[test]
    fn a_started_worker_syncs_one_burst_once_and_ends_with_its_handle() {
        let polls = Arc::new(AtomicUsize::new(0));
        let synced = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (seen_polls, seen_synced) = (polls.clone(), synced.clone());
        let (worker, thread) = NoteSyncWorker::start(
            move || ready_after(&seen_polls, 2, 9u32),
            move |core| {
                seen_synced.lock().unwrap().push(*core);
                Ended::now(None)
            },
            Duration::from_millis(20),
            WAITS,
        );
        // A burst of saves collapses into one sync, on an engine that
        // appears late.
        worker.notify();
        worker.notify();
        worker.notify();
        wait_until("the sync", || !synced.lock().unwrap().is_empty());
        // Dropping the last handle closes the channel and ends the thread.
        drop(worker);
        thread.expect("the thread started").join().unwrap();
        assert_eq!(*synced.lock().unwrap(), vec![9]);
    }

    #[test]
    fn a_worker_on_a_never_filled_core_cell_syncs_nothing_and_ends_with_its_handle() {
        // A cell that is never filled is the shell before it has built the
        // engine: the worker waits for it, and ends once its handle drops.
        let cell = CoreCell::new();
        let synced = Arc::new(AtomicUsize::new(0));
        let seen_synced = synced.clone();
        let find = cell.clone();
        let (asked, was_asked) = crossbeam_channel::unbounded();
        let (worker, thread) = NoteSyncWorker::start(
            move || {
                let _ = asked.send(());
                find.lookup()
            },
            move |_core| {
                seen_synced.fetch_add(1, Ordering::SeqCst);
                Ended::now(None)
            },
            Duration::from_millis(5),
            WAITS,
        );
        worker.notify();
        // Past the debounce and waiting for the engine: asked, and asked
        // again.
        for _ in 0..2 {
            was_asked
                .recv_timeout(TEST_DEADLINE)
                .expect("the worker looks for the engine");
        }
        drop(worker);
        join_within_deadline(thread.expect("the thread started"));
        assert!(matches!(cell.lookup(), CoreLookup::NotFilled));
        assert_eq!(synced.load(Ordering::SeqCst), 0);
    }

    /// The regression step 3b fixes: with a sender that outlives the `Core`
    /// (here the test's handle), the thread used to wake every 50 ms for as
    /// long as that sender lived, since a dropped `Core` looked unfilled.
    #[test]
    fn a_signal_after_the_core_is_gone_ends_the_thread() {
        use crate::core::test_core::TestCore;

        let started = Arc::new(std::sync::Mutex::new(None));
        let synced = Arc::new(AtomicUsize::new(0));
        let (asked, was_asked) = crossbeam_channel::unbounded();
        let TestCore {
            core,
            cell,
            dir: _dir,
            ..
        } = {
            let (started, synced) = (started.clone(), synced.clone());
            TestCore::with_note_sync(move |cell| {
                let (worker, thread) = NoteSyncWorker::start(
                    move || {
                        let found = cell.lookup();
                        let _ = asked.send(matches!(found, CoreLookup::Gone));
                        found
                    },
                    move |_core: &Core| {
                        synced.fetch_add(1, Ordering::SeqCst);
                        Ended::now(None)
                    },
                    Duration::ZERO,
                    WAITS,
                );
                *started.lock().unwrap() = thread;
                worker
            })
        };
        let thread = started.lock().unwrap().take().expect("the thread started");

        // Kept past the `Core`, so the channel stays open.
        let worker = core.note_sync().clone();
        core.shutdown();
        drop(core);
        assert!(matches!(cell.lookup(), CoreLookup::Gone));

        worker.notify();
        // The one lookup this signal made found the engine gone ...
        let gone = was_asked
            .recv_timeout(TEST_DEADLINE)
            .expect("the worker looks for the engine");
        assert!(gone);
        // ... and the thread ended on it, with the sender still alive.
        join_within_deadline(thread);
        assert!(was_asked.try_recv().is_err(), "no lookup after Gone");
        assert_eq!(synced.load(Ordering::SeqCst), 0);
        worker.notify();
        drop(worker);
    }

    #[test]
    fn combines_successful_note_and_transcript_progress() {
        let attempt = combine_sync_results("alice/notes".into(), report(2, 1), || report(3, 2));
        assert_eq!(attempt.repo, "alice/notes");
        assert_eq!(attempt.report.synced_notes, 5);
        assert_eq!(attempt.report.files_written, 3);
        assert!(attempt.error.is_none());
    }

    #[test]
    fn keeps_partial_progress_and_first_error() {
        let attempt = combine_sync_results(
            "alice/notes".into(),
            Err(CommandError::new("notes_failed", "notes failed").into()),
            || report(3, 2),
        );
        assert_eq!(attempt.report.synced_notes, 3);
        assert_eq!(attempt.report.files_written, 2);
        assert_eq!(attempt.error.unwrap().code, "notes_failed");
        assert_eq!(attempt.retry, None);
    }

    fn failed(code: &str, retry: Option<Retry>) -> Result<SyncReport, SyncError> {
        Err(SyncError {
            error: CommandError::new(code, code),
            retry,
            rest: None,
        })
    }

    #[test]
    fn a_refused_notes_backup_leaves_the_dictations_for_later() {
        let refused = Some(Retry::Refused(Some(Duration::from_secs(90))));
        let attempt = combine_sync_results("alice/notes".into(), failed("no", refused), || {
            panic!("GitHub asked for no more requests")
        });
        assert_eq!(attempt.retry, refused);

        // A failure that is not one does not hold them back, and either of
        // the two is reason to try again.
        for (notes, dictations, retry) in [
            (Some(Retry::Failed), refused, refused),
            (None, Some(Retry::Failed), Some(Retry::Failed)),
            (Some(Retry::Failed), None, Some(Retry::Failed)),
        ] {
            let attempt = combine_sync_results("alice/notes".into(), failed("a", notes), || {
                failed("b", dictations)
            });
            assert_eq!(attempt.error.unwrap().code, "a");
            assert_eq!(attempt.retry, retry);
        }
    }

    #[test]
    fn the_wait_grows_to_its_cap_and_follows_github_when_it_says() {
        let minutes = |minutes: u64| Duration::from_secs(minutes * 60);
        let grown = [1, 2, 3, 4, 5, 6, 7, u32::MAX].map(|n| WAITS.after(Retry::Failed, n));
        assert_eq!(grown, [1, 2, 4, 8, 16, 30, 30, 30].map(minutes));
        assert_eq!(WAITS.after(Retry::Refused(None), 2), minutes(2));
        // What GitHub says counts, past the cap too, but never a fast loop.
        assert_eq!(
            WAITS.after(Retry::Refused(Some(minutes(50))), 1),
            minutes(50)
        );
        assert_eq!(
            WAITS.after(Retry::Refused(Some(Duration::ZERO)), 9),
            minutes(1)
        );
    }

    #[test]
    fn backup_is_on_while_either_of_its_switches_is() {
        let dir = tempfile::tempdir().unwrap();
        let state = state(dir.path());
        for (notes, all) in [(false, false), (true, false), (false, true)] {
            let mut settings = state.db().unwrap().get_settings().unwrap();
            settings.github_repo = "alice/notes".into();
            settings.github_sync_enabled = notes;
            settings.github_sync_all_transcripts = all;
            state.db().unwrap().save_settings(&settings).unwrap();
            assert_eq!(backup_on(&state), notes || all);
        }
    }

    /// A retry that finds the backup turned off sends nothing, plans nothing
    /// and leaves the page's "last backup" line alone.
    #[test]
    fn a_retry_after_backup_was_turned_off_does_nothing() {
        let core = crate::core::test_core::TestCore::new();
        assert_eq!(sync_if_on(&core.core).retry, None);
        let activity = core.core.backend().db().unwrap().get_github_sync_activity();
        assert_eq!(activity.unwrap(), None);
    }

    /// A worker whose syncs end as `outcomes` says, one after the other, then
    /// well; and when each ran.
    fn scripted_worker(
        outcomes: Vec<Option<Retry>>,
        waits: Waits,
    ) -> (
        NoteSyncWorker,
        thread::JoinHandle<()>,
        crossbeam_channel::Receiver<Instant>,
    ) {
        let (ran, runs) = crossbeam_channel::unbounded();
        let outcomes = std::sync::Mutex::new(outcomes.into_iter());
        let (worker, thread) = NoteSyncWorker::start(
            || CoreLookup::Ready(()),
            move |_| {
                // The time first, as the app takes it before it lets go of the
                // sync lock: what a test does once it hears of it is later.
                let ended = Ended::now(outcomes.lock().unwrap().next().flatten());
                let _ = ran.send(ended.at);
                ended
            },
            Duration::ZERO,
            waits,
        );
        (worker, thread.expect("the thread started"), runs)
    }

    const SHORT: Waits = Waits {
        first: Duration::from_millis(40),
        longest: Duration::from_millis(100),
    };
    /// Longer than a test runs.
    const NEVER: Waits = Waits {
        first: Duration::from_secs(3600),
        longest: Duration::from_secs(3600),
    };
    /// Long enough for a sync that should not come to show.
    const QUIET: Duration = Duration::from_millis(300);

    #[test]
    fn a_failed_sync_runs_again_without_a_new_dictation_and_waits_longer_each_time() {
        let failed = Some(Retry::Failed);
        let (worker, thread, runs) = scripted_worker(vec![failed, failed, failed], SHORT);
        worker.notify();
        let at: Vec<Instant> = (0..4)
            .map(|_| runs.recv_timeout(TEST_DEADLINE).expect("a sync"))
            .collect();
        for (pair, wait) in at.windows(2).zip([40, 80, 100]) {
            assert!(pair[1] - pair[0] >= Duration::from_millis(wait), "{at:?}");
        }
        // The fourth went well, so it was the last.
        assert!(runs.recv_timeout(QUIET).is_err());
        drop(worker);
        join_within_deadline(thread);
    }

    #[test]
    fn an_error_only_the_person_can_fix_is_not_tried_again() {
        let (worker, thread, runs) = scripted_worker(vec![None], SHORT);
        worker.notify();
        runs.recv_timeout(TEST_DEADLINE).expect("the sync");
        assert!(runs.recv_timeout(QUIET).is_err());
        drop(worker);
        join_within_deadline(thread);
    }

    /// While GitHub refuses, a new dictation waits with the rest; after a
    /// failure that was not a refusal it syncs at once, as ever. Waiting
    /// keeps the thread from ending in neither case.
    #[test]
    fn a_dictation_waits_out_a_refusal_only() {
        for (retry, syncs_at_once) in [(Retry::Refused(None), false), (Retry::Failed, true)] {
            let (worker, thread, runs) = scripted_worker(vec![Some(retry)], NEVER);
            worker.notify();
            runs.recv_timeout(TEST_DEADLINE).expect("the first sync");
            worker.notify();
            let next = if syncs_at_once { TEST_DEADLINE } else { QUIET };
            assert_eq!(runs.recv_timeout(next).is_ok(), syncs_at_once, "{retry:?}");
            drop(worker);
            join_within_deadline(thread);
        }
    }

    #[test]
    fn a_held_note_brings_a_sync_when_its_time_comes() {
        let (worker, thread, runs) = scripted_worker(Vec::new(), NEVER);
        let began = Instant::now();
        let from_now = |millis| Utc::now() + chrono::Duration::milliseconds(millis);
        // Said in any order, and each of them counts.
        worker.notify_at(from_now(700));
        worker.notify_at(from_now(200));
        worker.notify_at(from_now(3_600_000));
        for wait in [200, 700] {
            let at = runs.recv_timeout(TEST_DEADLINE).expect("a sync");
            assert!(at - began >= Duration::from_millis(wait - 1), "{wait}");
        }
        assert!(runs.recv_timeout(QUIET).is_err());
        // One whose time has passed goes at once.
        worker.notify_at(from_now(-60_000));
        runs.recv_timeout(TEST_DEADLINE).expect("a sync");
        assert!(runs.recv_timeout(QUIET).is_err());
        // Waiting for one doesn't keep the thread from ending.
        drop(worker);
        join_within_deadline(thread);
    }

    /// A held note is like any other to a GitHub that refuses, and one that
    /// is still held does not put off a sync that is due.
    #[test]
    fn a_held_note_waits_out_a_refusal_only() {
        let hour = chrono::Duration::hours(1);
        for (retry, syncs_at_once) in [(Retry::Refused(None), false), (Retry::Failed, true)] {
            let (worker, thread, runs) = scripted_worker(vec![Some(retry)], NEVER);
            worker.notify_at(Utc::now() + hour);
            worker.notify();
            runs.recv_timeout(TEST_DEADLINE).expect("the first sync");
            worker.notify_at(Utc::now() - hour);
            let next = if syncs_at_once { TEST_DEADLINE } else { QUIET };
            assert_eq!(runs.recv_timeout(next).is_ok(), syncs_at_once, "{retry:?}");
            drop(worker);
            join_within_deadline(thread);
        }
    }

    /// What a held note's signal says while the engine is still being built
    /// is kept, though a sync follows that is too early for it.
    #[test]
    fn a_held_note_said_before_the_engine_is_ready_is_not_forgotten() {
        let (ready, is_ready) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (ran, runs) = crossbeam_channel::unbounded();
        let (looked, built) = (ready.clone(), is_ready.clone());
        let (worker, thread) = NoteSyncWorker::start(
            move || {
                looked.fetch_add(1, Ordering::SeqCst);
                match built.load(Ordering::SeqCst) {
                    0 => CoreLookup::NotFilled,
                    _ => CoreLookup::Ready(()),
                }
            },
            move |_| {
                let _ = ran.send(Utc::now());
                Ended::now(None)
            },
            Duration::ZERO,
            NEVER,
        );
        worker.notify();
        wait_until("the worker looks for the engine", || {
            ready.load(Ordering::SeqCst) > 0
        });
        let time = Utc::now() + chrono::Duration::milliseconds(600);
        worker.notify_at(time);
        wait_until("it has heard of the note", || worker.tx.is_empty());
        is_ready.store(1, Ordering::SeqCst);
        runs.recv_timeout(TEST_DEADLINE).expect("the first sync");
        wait_until("the note's sync", || runs.try_iter().any(|at| at >= time));
        drop(worker);
        join_within_deadline(thread.expect("the thread started"));
    }

    /// "Sync now" that failed is tried again by the worker, and one that went
    /// well ends the wait, so what was saved meanwhile goes at once.
    #[test]
    fn the_worker_follows_up_on_sync_now() {
        let (worker, thread, runs) = scripted_worker(vec![], SHORT);
        worker.synced(Ended::now(Some(Retry::Failed)));
        runs.recv_timeout(TEST_DEADLINE).expect("the retry");
        assert!(runs.recv_timeout(QUIET).is_err());
        drop(worker);
        join_within_deadline(thread);

        let (worker, thread, runs) = scripted_worker(vec![Some(Retry::Refused(None))], NEVER);
        worker.notify();
        runs.recv_timeout(TEST_DEADLINE).expect("the first sync");
        worker.notify();
        worker.synced(Ended::now(None));
        runs.recv_timeout(TEST_DEADLINE).expect("the waiting save");
        drop(worker);
        join_within_deadline(thread);
    }

    /// "Sync now" runs while the worker's own sync waits for its turn: that
    /// it went well is old news once the worker's sync is refused after it.
    #[test]
    fn an_earlier_sync_now_does_not_cancel_a_later_retry() {
        let turn = Arc::new(std::sync::Mutex::new(()));
        let (ran, runs) = crossbeam_channel::unbounded();
        let (at_turn, waiting) = crossbeam_channel::unbounded();
        let workers_turn = turn.clone();
        let outcomes = std::sync::Mutex::new(vec![None, Some(Retry::Refused(None))]);
        let (worker, thread) = NoteSyncWorker::start(
            || CoreLookup::Ready(()),
            move |_| {
                let _ = at_turn.send(());
                let _held = workers_turn.lock().unwrap();
                let _ = ran.send(());
                Ended::now(outcomes.lock().unwrap().pop().flatten())
            },
            Duration::ZERO,
            SHORT,
        );
        let manual = turn.lock().unwrap();
        worker.notify();
        waiting.recv_timeout(TEST_DEADLINE).expect("the worker");
        worker.synced(Ended::now(None));
        drop(manual);
        runs.recv_timeout(TEST_DEADLINE).expect("the worker's sync");
        runs.recv_timeout(Duration::from_secs(2))
            .expect("the refused sync is tried again");
        drop(worker);
        join_within_deadline(thread.expect("the thread started"));
    }

    /// "Sync now" itself, on the engine: it ends the worker's wait, so what
    /// was saved meanwhile goes at once.
    #[test]
    fn sync_now_tells_the_worker() {
        let (worker, thread, runs) = scripted_worker(vec![Some(Retry::Refused(None))], NEVER);
        let core = crate::core::test_core::TestCore::with_note_sync(move |_| worker);
        core.core.note_sync().notify();
        runs.recv_timeout(TEST_DEADLINE).expect("the first sync");
        core.core.note_sync().notify();
        // Both backups are off here, so it goes well without GitHub.
        sync_now(&core.core).unwrap();
        runs.recv_timeout(TEST_DEADLINE).expect("the waiting save");
        drop(core);
        join_within_deadline(thread);
    }

    /// "Sync now" tries a file GitHub did not take again at once.
    #[test]
    fn sync_now_tries_a_rejected_file_again() {
        use crate::github_backup::fake_github::FakeGitHub;
        let core = crate::core::test_core::TestCore::new();
        let github = FakeGitHub::start();
        let backup = GitHubBackup::with_base("tok", "alice", "notes", &github.base);
        github.reject("PUT", "2026-06/2026-06-03.md", 422, "{}");
        let sync = |seen: &mut DaysSeen| backup.sync_notes(&[note_of(3)], &[], seen);
        sync(&mut core.core.backend().github_sync_lock()).unwrap_err();
        github.accept_files();
        sync(&mut core.core.backend().github_sync_lock()).unwrap_err();
        sync_now_with(&core.core, |_, seen| {
            combine_sync_results("alice/notes".into(), sync(seen), || report(0, 0))
        })
        .unwrap();
        assert_eq!(github.paths(), ["2026-06/2026-06-03.md"]);
    }

    /// The repository is switched while "Sync now" still sends to the old
    /// one: a refusal by that one is no wait for the new one, which gets a
    /// sync at once. When it went well there is nothing to follow up.
    #[test]
    fn a_refusal_by_the_old_repository_does_not_hold_up_the_new_one() {
        for (retry, syncs) in [(Some(Retry::Refused(None)), true), (None, false)] {
            let (worker, thread, runs) = scripted_worker(vec![], NEVER);
            let core = crate::core::test_core::TestCore::with_note_sync(move |_| worker);
            let _ = sync_now_with(&core.core, |core, _| {
                let repo = serde_json::Value::from("alice/other");
                let patch = serde_json::Map::from_iter([("githubRepo".to_string(), repo)]);
                crate::settings_store::patch_settings_now(core, &patch).unwrap();
                SyncAttempt {
                    repo: "alice/notes".into(),
                    report: SyncReport::default(),
                    error: retry.map(|_| CommandError::new("github_rate_limited", "wait")),
                    retry,
                    stopped: Backups::default(),
                }
            });
            let next = if syncs { TEST_DEADLINE } else { QUIET };
            assert_eq!(runs.recv_timeout(next).is_ok(), syncs, "{retry:?}");
            assert!(runs.recv_timeout(QUIET).is_err());
            drop(core);
            join_within_deadline(thread);
        }
    }

    /// Another repository in the settings: the wait the old one asked for is
    /// over. A setting that is not about it changes nothing.
    #[test]
    fn another_repository_does_not_wait_out_the_old_ones_refusal() {
        let (worker, thread, runs) = scripted_worker(vec![Some(Retry::Refused(None))], NEVER);
        let core = crate::core::test_core::TestCore::with_note_sync(move |_| worker);
        core.core.note_sync().notify();
        runs.recv_timeout(TEST_DEADLINE).expect("the first sync");
        let set = |name: &str, value: serde_json::Value| {
            let patch = serde_json::Map::from_iter([(name.to_string(), value)]);
            crate::settings_store::patch_settings_now(&core.core, &patch).unwrap();
        };
        set("historyRetentionDays", 90.into());
        assert!(runs.recv_timeout(QUIET).is_err());
        set("githubRepo", "alice/other".into());
        runs.recv_timeout(TEST_DEADLINE).expect("the waiting sync");
        drop(core);
        join_within_deadline(thread);
    }

    /// No network when the sign-in has to be renewed: tried again. A sign-in
    /// that no longer holds is not.
    #[test]
    fn a_sign_in_that_cannot_be_renewed_offline_is_tried_again() {
        let server = crate::note_analysis::test_unreachable::Unreachable::new();
        let failed = connect("alice/notes", || {
            crate::github_oauth::refresh_credential_at(&server.endpoint(), "Iv1", "ghr_old", 0)
                .map(|_| panic!("nobody answers there"))
        });
        assert_eq!(failed.err().unwrap().retry, Some(Retry::Failed));
        let failed = connect("alice/notes", || {
            Err(CommandError::new("github_unauthorized", "revoked"))
        });
        assert_eq!(failed.err().unwrap().retry, None);
    }

    /// A note of `day` in June 2026.
    fn note_of(day: u32) -> Transcript {
        use chrono::TimeZone;
        let mut row = Transcript::new_last_buffer("said", None, None, None).unwrap();
        row.id = format!("n{day}");
        row.is_note = true;
        row.created_at = chrono::Utc
            .with_ymd_and_hms(2026, 6, day, 12, 0, 0)
            .unwrap();
        row
    }

    /// One day GitHub does not take: the other deletions and replacements.txt
    /// go all the same, and that day's deletion is kept until it is through.
    #[test]
    fn a_rejected_day_keeps_only_its_own_deletion_waiting() {
        use crate::github_backup::fake_github::FakeGitHub;
        let dir = tempfile::tempdir().unwrap();
        let state = state(dir.path());
        let mut settings = state.db().unwrap().get_settings().unwrap();
        settings.github_repo = "alice/notes".into();
        settings.history_retention_days = None;
        state.db().unwrap().save_settings(&settings).unwrap();
        let github = FakeGitHub::start();
        let backup = GitHubBackup::with_base("tok", "alice", "notes", &github.base);
        let seen = &mut DaysSeen::default();
        for day in 1..=4 {
            state
                .db()
                .unwrap()
                .save_last_transcript(&note_of(day))
                .unwrap();
        }
        let here = |notes: Vec<u32>| NotesHere {
            repo: "alice/notes".into(),
            notes: notes.into_iter().map(note_of).collect(),
            removed: removed_of(&state.db().unwrap(), "alice/notes", true).unwrap(),
            uploaded: Vec::new(),
        };
        send_notes(&state, &backup, &here(vec![1, 2, 3, 4]), None, seen).unwrap();

        for id in ["n1", "n3"] {
            state.db().unwrap().delete_transcript(id).unwrap();
        }
        let rejected = "2026-06/2026-06-03.md";
        github.reject("PUT", rejected, 422, "{}");
        let replacements = Some(("teh -> the\n".to_string(), 0));
        let failed =
            send_notes(&state, &backup, &here(vec![2, 4]), replacements, seen).unwrap_err();
        *lock_uploaded() = None;
        assert_eq!(failed.error.code, "github_file_rejected");
        // The first day's file and the replacements.
        assert_eq!(failed.rest.unwrap().report.files_written, 2);
        assert!(github.text(REPLACEMENTS_PATH).is_some());
        assert!(!github
            .text("2026-06/2026-06-01.md")
            .unwrap()
            .contains("said"));
        let left = removed_of(&state.db().unwrap(), "alice/notes", true).unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].day, "2026-06-03");

        github.accept_files();
        seen.try_rejected_again();
        send_notes(&state, &backup, &here(vec![2, 4]), None, seen).unwrap();
        assert!(!github.text(rejected).unwrap().contains("said"));
        assert!(removed_of(&state.db().unwrap(), "alice/notes", true)
            .unwrap()
            .is_empty());

        // The same with replacements.txt as the one not taken.
        github.reject("PUT", REPLACEMENTS_PATH, 422, "{}");
        let changed = Some(("adn -> and\n".to_string(), 0));
        let mut more = here(vec![2, 4]);
        more.notes.push(note_of(5));
        let failed = send_notes(&state, &backup, &more, changed, seen).unwrap_err();
        assert!(failed.error.message.contains(REPLACEMENTS_PATH));
        assert_eq!(failed.rest.unwrap().report.files_written, 1);
    }

    /// The notes left a file out: the dictations go on, what was done counts,
    /// and an error that ended a backup is the one shown.
    #[test]
    fn a_file_left_out_gives_way_to_an_error_that_ended_a_backup() {
        let left_out = || {
            let mut error = failed("left_out", None).unwrap_err();
            error.rest = Some(Rest {
                report: report(2, 1).unwrap(),
                ..Rest::default()
            });
            Err(error)
        };
        let attempt = combine_sync_results("alice/notes".into(), left_out(), || report(3, 2));
        assert_eq!(attempt.report, report(5, 3).unwrap());
        assert_eq!(attempt.error.unwrap().code, "left_out");
        for (notes, dictations) in [
            (left_out(), failed("offline", Some(Retry::Failed))),
            (failed("offline", Some(Retry::Failed)), left_out()),
        ] {
            let attempt = combine_sync_results("alice/notes".into(), notes, || dictations);
            assert_eq!(attempt.error.unwrap().code, "offline");
            assert_eq!(attempt.retry, Some(Retry::Failed));
        }
    }

    /// The whole way: GitHub takes two of five days and refuses, today's is
    /// among the two, and the worker sends the other three by itself, each
    /// day written once.
    #[test]
    fn a_refused_backup_is_finished_without_another_dictation() {
        use crate::github_backup::fake_github::FakeGitHub;
        let github = Arc::new(FakeGitHub::start());
        github.refuse_after(2, 403, &[("Retry-After", "0")], "{}");
        let today = chrono::Utc::now();
        let rows: Vec<_> = (0..5)
            .map(|day| {
                let mut row =
                    crate::transcript::Transcript::new_last_buffer("said", None, None, None)
                        .unwrap();
                row.created_at = today - chrono::Duration::days(day);
                row
            })
            .collect();
        let (ran, runs) = crossbeam_channel::unbounded();
        let server = github.clone();
        let seen = std::sync::Mutex::new(DaysSeen::default());
        let (worker, thread) = NoteSyncWorker::start(
            || CoreLookup::Ready(()),
            move |_| {
                let backup = GitHubBackup::with_base("tok", "alice", "notes", &server.base);
                let result = backup.sync_all_transcripts(&rows, &[], &mut seen.lock().unwrap());
                let _ = ran.send((server.paths(), server.asked()));
                server.accept_again();
                Ended::now(result.err().and_then(|error| error.retry))
            },
            Duration::ZERO,
            SHORT,
        );
        worker.notify();
        let (first, _) = runs.recv_timeout(TEST_DEADLINE).expect("the first sync");
        let (all, asked) = runs.recv_timeout(TEST_DEADLINE).expect("the retry");
        assert_eq!((first.len(), all.len()), (2, 5));
        assert_eq!(first, all[3..], "the newest two went first");
        let writes = asked.iter().filter(|line| line.starts_with("PUT")).count();
        assert_eq!(writes, 3, "{asked:?}");
        assert!(runs.recv_timeout(QUIET).is_err());
        drop(worker);
        join_within_deadline(thread.expect("the thread started"));
    }

    /// A Core with both backups on, to `alice/notes`, whose worker is `worker`.
    fn core_with_backups_on(worker: NoteSyncWorker) -> crate::core::test_core::TestCore {
        let core = crate::core::test_core::TestCore::with_note_sync(move |_| worker);
        let db = core.core.backend().db().unwrap();
        let mut settings = db.get_settings().unwrap();
        settings.github_repo = "alice/notes".into();
        settings.github_sync_enabled = true;
        settings.github_sync_all_transcripts = true;
        db.save_settings(&settings).unwrap();
        drop(db);
        core
    }

    /// "Sync now" of five days of notes, then five of dictations, to `github`:
    /// the whole run but for the look at the keychain.
    fn back_up_five_days(
        core: &Core,
        github: &crate::github_backup::fake_github::FakeGitHub,
    ) -> Result<SyncReport, CommandError> {
        sync_now_with(core, |core, seen| five_days(core, github, seen))
    }

    fn five_days(
        core: &Core,
        github: &crate::github_backup::fake_github::FakeGitHub,
        seen: &mut DaysSeen,
    ) -> SyncAttempt {
        let connect = || {
            Ok(GitHubBackup::with_base(
                "tok",
                "alice",
                "notes",
                &github.base,
            ))
        };
        let state = core.backend();
        let notes: Vec<Transcript> = (1..=5).map(note_of).collect();
        let dictations: Vec<Transcript> = notes
            .iter()
            .map(|note| Transcript {
                is_note: false,
                ..note.clone()
            })
            .collect();
        let here = NotesHere {
            repo: "alice/notes".into(),
            notes,
            removed: Vec::new(),
            uploaded: Vec::new(),
        };
        let dictations = DictationsHere {
            repo: here.repo.clone(),
            dictations,
            removed: Vec::new(),
        };
        let sent = while_on(
            state,
            &here.repo,
            |settings| settings.github_sync_enabled,
            connect,
            |backup| send_notes(state, backup, &here, None, seen),
        );
        combine_sync_results(here.repo.clone(), sent, || {
            while_on(
                state,
                &here.repo,
                |settings| settings.github_sync_all_transcripts,
                connect,
                |backup| send_transcripts(state, backup, &dictations, seen),
            )
        })
    }

    /// A sync of the notes in the history to `github`: the whole run but for
    /// the look at the keychain.
    fn notes_only(
        core: &Core,
        github: &crate::github_backup::fake_github::FakeGitHub,
        seen: &mut DaysSeen,
    ) -> SyncAttempt {
        let state = core.backend();
        let here = NotesHere::read(&state.db().unwrap(), "alice/notes".into()).unwrap();
        let backup = GitHubBackup::with_base("tok", "alice", "notes", &github.base);
        let sent = send_notes(state, &backup, &here, None, seen);
        combine_sync_results(here.repo, sent, || Ok(SyncReport::default()))
    }

    /// The whole way of a note an assistant saved: "Sync now" leaves it, one
    /// undone meanwhile never gets to GitHub and nothing is kept to remove
    /// there, and after a restart each goes by itself once its time has come.
    #[test]
    fn a_held_note_reaches_github_only_when_its_time_has_come() {
        use crate::core::test_core::TestCore;
        use crate::github_backup::fake_github::FakeGitHub;
        let github = Arc::new(FakeGitHub::start());
        let on_github = |text: &str| {
            let mut files = github.paths().into_iter();
            files.any(|path| github.text(&path).unwrap().contains(text))
        };
        let from_now = |millis| Utc::now() + chrono::Duration::milliseconds(millis);
        let note = |text: &str| {
            let mut note = Transcript::new_last_buffer(text, None, None, None).unwrap();
            note.is_note = true;
            note
        };

        let (worker, _thread, _runs) = scripted_worker(Vec::new(), NEVER);
        let first = core_with_backups_on(worker);
        let state = first.core.backend();
        let (own, undone) = (note("my own"), note("undone"));
        let (soon, later) = (note("the first held"), note("the second held"));
        {
            let db = state.db().unwrap();
            db.save_note_transcript(&own).unwrap();
            for held in [&undone, &soon, &later] {
                db.save_held_note(held, from_now(3_600_000)).unwrap();
            }
        }
        sync_now_with(&first.core, |core, seen| notes_only(core, &github, seen)).unwrap();
        assert!(on_github("my own"));
        assert!(!on_github("held") && !on_github("undone"));
        {
            let db = state.db().unwrap();
            db.delete_transcript(&undone.id).unwrap();
            assert!(db.github_removed().unwrap().is_empty());
            // One that was on GitHub leaves a removal, as ever.
            db.delete_transcript(&own.id).unwrap();
            assert_eq!(db.github_removed().unwrap().len(), 1);
            for (held, wait) in [(&soon, 400), (&later, 1_000)] {
                db.conn
                    .execute(
                        "UPDATE transcripts SET backup_after = ?1 WHERE id = ?2",
                        [&from_now(wait).to_rfc3339(), &held.id],
                    )
                    .unwrap();
            }
        }
        let TestCore { core, dir, .. } = first;
        core.shutdown();
        drop(core);

        let server = github.clone();
        let second = TestCore::with_note_sync_in(dir, move |cell| {
            let sync = move |core: &Core| {
                let mut seen = core.backend().github_sync_lock();
                Ended::now(notes_only(core, &server, &mut seen).retry)
            };
            NoteSyncWorker::start(move || cell.lookup(), sync, Duration::ZERO, NEVER).0
        });
        wait_until("the first note is on GitHub", || {
            on_github("the first held")
        });
        wait_until("the second too", || on_github("the second held"));
        assert!(!on_github("undone"));
        let db = second.core.backend().db().unwrap();
        assert!(db.held_backup_times().unwrap().is_empty());
        // It is there now, so deleting it has to reach there.
        db.delete_transcript(&soon.id).unwrap();
        assert_eq!(db.github_removed().unwrap().len(), 1);
        drop(db);
        second.core.shutdown();
    }

    fn patch(core: &Core, changes: &[(&str, serde_json::Value)]) {
        let changes = changes.iter().map(|(k, v)| (k.to_string(), v.clone()));
        crate::settings_store::patch_settings_now(core, &changes.collect()).unwrap();
    }

    /// Everything off, as "Disconnect" leaves it once the token is gone (the
    /// keychain is not the tests' to touch).
    fn disconnect(core: &Core) {
        crate::github_oauth::reset_backup_settings(core.backend(), core.host().as_ref()).unwrap();
        core.note_sync().switched();
    }

    fn turn_off(core: &Core) {
        let off = serde_json::Value::from(false);
        patch(
            core,
            &[
                ("githubSyncEnabled", off.clone()),
                ("githubSyncAllTranscripts", off),
            ],
        );
    }

    /// Disconnected, or turned off, while the second file is on its way: that
    /// one arrives whole, no other follows, and it is no failure, also when
    /// GitHub turns that very file down. Nothing tries again.
    #[test]
    fn a_backup_stops_before_the_next_file_when_it_is_turned_off() {
        use crate::github_backup::fake_github::FakeGitHub;
        for (name, stop) in [
            ("disconnected", disconnect as fn(&Core)),
            ("turned off", turn_off),
        ] {
            for refused in [false, true] {
                let (worker, thread, runs) = scripted_worker(vec![], NEVER);
                let core = core_with_backups_on(worker);
                let github = FakeGitHub::start();
                let engine = core.core.clone();
                github.during_write(2, move || stop(&engine));
                if refused {
                    github.reject("PUT", "2026-06/2026-06-04.md", 401, "{}");
                }

                let report = back_up_five_days(&core.core, &github);

                let written = ["2026-06/2026-06-04.md", "2026-06/2026-06-05.md"];
                let written = &written[usize::from(refused)..];
                assert_eq!(github.paths(), written, "{name}, {refused}");
                let asked = github.asked();
                let last = asked.last().unwrap();
                assert_eq!(last, "PUT contents/2026-06/2026-06-04.md", "{name}");
                assert!(github.text(written[0]).unwrap().contains("said"));
                assert!(report.expect("not a failure").stopped, "{name}");
                let activity = core.core.backend().db().unwrap().get_github_sync_activity();
                assert_eq!(activity.unwrap(), None, "{name}");
                assert!(runs.recv_timeout(QUIET).is_err(), "{name}: tried again");
                drop(core);
                join_within_deadline(thread);
            }
        }
    }

    /// One of the two turned off: the other is backed up whole, and that is
    /// what the page says.
    #[test]
    fn turning_one_backup_off_leaves_the_other_running() {
        use crate::github_backup::fake_github::FakeGitHub;
        let (worker, thread, runs) = scripted_worker(vec![], NEVER);
        let core = core_with_backups_on(worker);
        let github = FakeGitHub::start();
        let engine = core.core.clone();
        github.during_write(2, move || {
            patch(&engine, &[("githubSyncEnabled", false.into())])
        });
        let report = back_up_five_days(&core.core, &github).unwrap();
        let paths = github.paths();
        let dictations = paths.iter().filter(|path| path.starts_with("transcripts/"));
        assert_eq!(dictations.count(), 5, "{paths:?}");
        assert_eq!(paths.len(), 5 + 2);
        assert_eq!((report.files_written, report.stopped), (5, false));
        let activity = core.core.backend().db().unwrap().get_github_sync_activity();
        assert_eq!(activity.unwrap().unwrap().files_written, 5);
        // Nothing runs while it is off, whatever else is set, and what was
        // left goes once it is on.
        patch(&core.core, &[("historyRetentionDays", 90.into())]);
        assert!(runs.recv_timeout(QUIET).is_err());
        patch(&core.core, &[("githubSyncEnabled", true.into())]);
        runs.recv_timeout(TEST_DEADLINE).expect("the notes' backup");
        drop(core);
        join_within_deadline(thread);
    }

    fn turn_on(core: &Core) {
        let on = serde_json::Value::from(true);
        patch(
            core,
            &[
                ("githubRepo", "alice/notes".into()),
                ("githubSyncEnabled", on.clone()),
                ("githubSyncAllTranscripts", on),
            ],
        );
    }

    /// Stopped, then on again for the same repository, before the attempt
    /// has ended or after it: the backup goes on by itself, once.
    #[test]
    fn a_stopped_backup_goes_on_once_it_is_on_again() {
        use crate::github_backup::fake_github::FakeGitHub;
        for (name, stop) in [
            ("disconnected", disconnect as fn(&Core)),
            ("turned off", turn_off),
        ] {
            for on_before_the_end in [true, false] {
                let (worker, thread, runs) = scripted_worker(vec![], NEVER);
                let core = core_with_backups_on(worker);
                let github = FakeGitHub::start();
                let engine = core.core.clone();
                github.during_write(2, move || stop(&engine));
                let report = sync_now_with(&core.core, |core, seen| {
                    let attempt = five_days(core, &github, seen);
                    if on_before_the_end {
                        turn_on(core);
                    }
                    attempt
                });
                assert!(report.unwrap().stopped, "{name}");
                if !on_before_the_end {
                    assert!(runs.recv_timeout(QUIET).is_err(), "{name}: ran while off");
                    turn_on(&core.core);
                }
                let ran = runs.recv_timeout(Duration::from_secs(2));
                assert!(ran.is_ok(), "{name}, {on_before_the_end}: left unfinished");
                assert!(runs.recv_timeout(QUIET).is_err(), "{name}: ran twice");
                drop(core);
                join_within_deadline(thread);
            }
        }
    }

    /// Once an attempt has begun with it on, a stopped backup is not left
    /// over: later settings changes run nothing. Begun with it off, it is.
    #[test]
    fn a_stopped_backup_that_began_again_is_not_run_for_every_setting() {
        let (worker, thread, runs) = scripted_worker(vec![], NEVER);
        let notes = Backups {
            notes: true,
            all_transcripts: false,
        };
        worker.was_stopped(notes);
        let mut settings = AppSettings {
            github_repo: "alice/notes".into(),
            ..AppSettings::default()
        };
        worker.begins(Backups::on(&settings));
        settings.github_sync_enabled = true;
        worker.finish_stopped(&settings);
        runs.recv_timeout(TEST_DEADLINE).expect("the notes' backup");
        worker.begins(Backups::on(&settings));
        worker.finish_stopped(&settings);
        assert!(runs.recv_timeout(QUIET).is_err());
        drop(worker);
        join_within_deadline(thread);
    }

    /// The settings could not be read as the attempt began, so its repository
    /// is not known: what went wrong is reported and saved, not taken for a
    /// change of repository.
    #[test]
    fn an_attempt_that_could_not_read_the_settings_is_a_failure() {
        let (worker, thread, _runs) = scripted_worker(vec![], NEVER);
        let core = core_with_backups_on(worker);
        let result = sync_now_with(&core.core, |_, _| SyncAttempt {
            error: Some(CommandError::new("database_error", "locked")),
            ..combine_sync_results(String::new(), report(0, 0), || report(0, 0))
        });
        assert_eq!(result.unwrap_err().code, "database_error");
        let activity = core.core.backend().db().unwrap().get_github_sync_activity();
        let activity = activity.unwrap().expect("the failure is saved");
        assert_eq!(activity.repo, "alice/notes");
        assert_eq!(activity.error_code.as_deref(), Some("database_error"));
        drop(core);
        join_within_deadline(thread);
    }

    /// Another repository while the backup runs: the old one gets no more
    /// files, and the new one is backed up to without another dictation.
    #[test]
    fn a_backup_goes_on_in_the_new_repository() {
        use crate::github_backup::fake_github::FakeGitHub;
        let (worker, thread, runs) = scripted_worker(vec![], NEVER);
        let core = core_with_backups_on(worker);
        let github = FakeGitHub::start();
        let engine = core.core.clone();
        github.during_write(2, move || {
            patch(&engine, &[("githubRepo", "alice/other".into())])
        });
        assert!(back_up_five_days(&core.core, &github).unwrap().stopped);
        assert_eq!(github.paths().len(), 2);
        runs.recv_timeout(TEST_DEADLINE)
            .expect("the new repository");
        drop(core);
        join_within_deadline(thread);
    }
}
