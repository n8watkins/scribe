//! Auto-sync: when a note is saved and GitHub sync is enabled, push the day's
//! notes to a private GitHub repo off the dictation thread. A background worker
//! debounces a burst of saves into a single sync.

use std::thread;
use std::time::Duration;

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};

use crate::backend::BackendState;
use crate::core::{Core, CoreCell, CoreLookup};
use crate::day_file::Removed;
use crate::error::CommandError;
use crate::github_backup::{GitHubBackup, SyncReport};
use crate::replacements_file::{self, ReplacementStore};
use crate::sync_history::{GitHubSyncActivity, SyncSource};
use crate::text_replace::TextReplacement;

/// Quiet period after the last note save before a sync fires, so rapid notes
/// collapse into one upload.
const DEBOUNCE: Duration = Duration::from_secs(3);

/// Gathers the notes from the DB and syncs them to GitHub. Shared by the manual
/// `github_sync_now` command and the auto-sync worker. Blocking (DB + network),
/// so callers run it off the main thread. The DB lock is dropped before any
/// network call.
///
/// The sign-in is looked up under the shell's credential service
/// ([`Core::credential_service`]).
pub fn collect_and_sync(core: &Core) -> Result<SyncReport, CommandError> {
    collect_notes(
        core.backend(),
        core.replacements(),
        &core.credential_service(),
    )
}

fn collect_notes(
    state: &BackendState,
    replacements_store: &ReplacementStore,
    service: &str,
) -> Result<SyncReport, CommandError> {
    let (repo, notes, removed, uploaded) = {
        let db = state.db()?;
        let settings = db.get_settings()?;
        // Gate on the notes-sync setting, mirroring the all-transcripts gate in
        // collect_and_sync_all_transcripts: the worker (and Sync now) must not
        // push notes when only "Back up all transcripts" is on.
        if !settings.github_sync_enabled {
            return Ok(SyncReport {
                synced_notes: 0,
                files_written: 0,
            });
        }
        if !crate::github_oauth::has_stored_token(service) {
            return Err(CommandError::new(
                "github_not_signed_in",
                "Connect GitHub on the GitHub backup page first.",
            ));
        }
        if settings.github_repo.trim().is_empty() {
            return Err(CommandError::new(
                "github_repo_unset",
                "Set a GitHub repository (owner/name) on the GitHub backup page first.",
            ));
        }
        // The daily GitHub file is a clean notes-only log.
        let notes = db
            .search_transcripts(
                None,
                true,
                None,
                None,
                crate::transcript::TranscriptSort::default(),
                100_000,
                0,
            )?
            .transcripts;
        let removed = removed_of(&db, true)?;
        let uploaded = db.github_replacements(&settings.github_repo)?;
        (settings.github_repo, notes, removed, uploaded)
    };

    // replacements.txt goes along with the notes, when it changed since the
    // last upload in this session.
    let replacements = pending_replacements(replacements_store);
    if notes.is_empty() && removed.is_empty() && replacements.is_none() {
        return Ok(SyncReport {
            synced_notes: 0,
            files_written: 0,
        });
    }

    let token = crate::github_oauth::access_token(service)?;
    let result = GitHubBackup::new(token, &repo).and_then(|backup| {
        let mut report = if notes.is_empty() && removed.is_empty() {
            SyncReport {
                synced_notes: 0,
                files_written: 0,
            }
        } else {
            let report = backup.sync_notes(&notes, &removed)?;
            state.db()?.forget_github_removed(&removed)?;
            report
        };
        if let Some((text, hash)) = replacements {
            let written = sync_replacements(&backup, &text, &uploaded)?;
            let (rows, _) = replacements_file::parse(&text);
            state.db()?.save_github_replacements(&repo, &rows)?;
            *lock_uploaded() = Some(hash);
            report.files_written += u32::from(written);
        }
        Ok(report)
    });
    clear_token_if_unauthorized(service, result)
}

/// What was deleted or edited here among the notes, or the dictations.
fn removed_of(db: &crate::db::Database, note: bool) -> Result<Vec<Removed>, CommandError> {
    let mut removed = db.github_removed()?;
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
) -> Result<bool, CommandError> {
    let heard = |row: &TextReplacement| row.from.trim().to_lowercase();
    backup.sync_file(REPLACEMENTS_PATH, |there| {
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
    result: Result<SyncReport, CommandError>,
) -> Result<SyncReport, CommandError> {
    if let Err(error) = &result {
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
pub fn collect_and_sync_all_transcripts(core: &Core) -> Result<SyncReport, CommandError> {
    collect_transcripts(core.backend(), &core.credential_service())
}

fn collect_transcripts(state: &BackendState, service: &str) -> Result<SyncReport, CommandError> {
    let (repo, dictations, removed) = {
        let db = state.db()?;
        let settings = db.get_settings()?;
        if !settings.github_sync_all_transcripts {
            return Ok(SyncReport {
                synced_notes: 0,
                files_written: 0,
            });
        }
        if !crate::github_oauth::has_stored_token(service) {
            return Err(CommandError::new(
                "github_not_signed_in",
                "Connect GitHub on the GitHub backup page first.",
            ));
        }
        if settings.github_repo.trim().is_empty() {
            return Err(CommandError::new(
                "github_repo_unset",
                "Set a GitHub repository (owner/name) on the GitHub backup page first.",
            ));
        }
        let dictations = db.search_dictation_transcripts(100_000, 0)?.transcripts;
        let removed = removed_of(&db, false)?;
        (settings.github_repo, dictations, removed)
    };

    if dictations.is_empty() && removed.is_empty() {
        return Ok(SyncReport {
            synced_notes: 0,
            files_written: 0,
        });
    }

    let token = crate::github_oauth::access_token(service)?;
    let result = GitHubBackup::new(token, &repo)
        .and_then(|backup| backup.sync_all_transcripts(&dictations, &removed));
    if result.is_ok() {
        state.db()?.forget_github_removed(&removed)?;
    }
    clear_token_if_unauthorized(service, result)
}

#[derive(Debug)]
pub struct SyncAttempt {
    pub repo: String,
    pub report: SyncReport,
    pub error: Option<CommandError>,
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
/// retained for persisted health reporting.
pub fn collect_sync_attempt(core: &Core) -> SyncAttempt {
    let repo = core
        .backend()
        .db()
        .and_then(|db| db.get_settings())
        .map(|settings| settings.github_repo)
        .unwrap_or_default();
    combine_sync_results(
        repo,
        collect_and_sync(core),
        collect_and_sync_all_transcripts(core),
    )
}

/// "Sync now" (`github_sync_now`, and the native GitHub backup page): pushes
/// the notes and, when "Back up all transcripts" is on, every dictation, so a
/// user who enabled only that backup is not met with a no-op. Serialized
/// against the debounce worker (the same daily file is never written twice
/// at once) and recorded as a manual attempt whatever its outcome. Blocking.
pub fn sync_now(core: &Core) -> Result<SyncReport, CommandError> {
    // Held for the whole sync; recovers from a poisoned lock (the guarded
    // value is `()`).
    let _guard = core.backend().github_sync_lock();
    let attempt = collect_sync_attempt(core);
    record_sync_attempt(core, SyncSource::Manual, &attempt);
    attempt.into_result()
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
    notes: Result<SyncReport, CommandError>,
    transcripts: Result<SyncReport, CommandError>,
) -> SyncAttempt {
    let mut report = SyncReport {
        synced_notes: 0,
        files_written: 0,
    };
    let mut first_error = None;
    for result in [notes, transcripts] {
        match result {
            Ok(next) => {
                report.synced_notes += next.synced_notes;
                report.files_written += next.files_written;
            }
            Err(error) if first_error.is_none() => first_error = Some(error),
            Err(_) => {}
        }
    }
    SyncAttempt {
        repo,
        report,
        error: first_error,
    }
}

/// Owns the channel that note-save events are pushed onto. Clones share the
/// channel; the `Core` holds one. The thread ends once every clone is dropped,
/// or at the next signal after the `Core` is gone, but nothing may rely on
/// drop to finish a sync: the app ends the thread with the process.
#[derive(Clone)]
pub struct NoteSyncWorker {
    tx: Sender<()>,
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
        Self::start(move || cell.lookup(), sync_automatically, DEBOUNCE).0
    }

    /// Starts the thread over any way of finding the engine, so tests can run
    /// the whole worker on a stand-in engine. Returns the thread's handle too
    /// (`None` when the thread could not start).
    fn start<C: Send + 'static>(
        find_core: impl Fn() -> CoreLookup<C> + Send + 'static,
        sync: impl Fn(&C) + Send + 'static,
        debounce: Duration,
    ) -> (Self, Option<thread::JoinHandle<()>>) {
        let (tx, rx) = crossbeam_channel::unbounded::<()>();
        let handle = thread::Builder::new()
            .name("scribe-note-sync".into())
            .spawn(move || worker_loop(find_core, sync, debounce, rx))
            .ok();
        (Self { tx }, handle)
    }

    /// Signals that a note was saved. The worker debounces, then syncs. Cheap
    /// and non-blocking; safe to call from the dictation path.
    pub fn notify(&self) {
        let _ = self.tx.send(());
    }
}

/// How often the worker looks for the engine while it is not managed yet.
const CORE_POLL: Duration = Duration::from_millis(50);

/// Waits for the engine, which the shell builds after it starts this worker.
/// Returns `None`, and the thread ends, when the engine is gone for good or
/// the channel disconnects (the app is shutting down); otherwise a
/// note-saved signal is never dropped whatever the startup timing.
fn wait_for_core<C>(find_core: &impl Fn() -> CoreLookup<C>, rx: &Receiver<()>) -> Option<C> {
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
            // More saves while waiting: the sync that follows covers them.
            Ok(()) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return None,
        }
    }
}

fn worker_loop<C>(
    find_core: impl Fn() -> CoreLookup<C>,
    sync: impl Fn(&C),
    debounce: Duration,
    rx: Receiver<()>,
) {
    loop {
        // Block until at least one note-saved signal arrives.
        if rx.recv().is_err() {
            return; // sender dropped — app is shutting down
        }
        // Debounce: keep waiting while more saves keep coming in.
        loop {
            match rx.recv_timeout(debounce) {
                Ok(()) => continue,
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        let Some(core) = wait_for_core(&find_core, &rx) else {
            return;
        };
        sync(&core);
    }
}

fn sync_automatically(core: &Core) {
    // Serialize this whole sync against a manual "Sync now" so the same
    // daily file is never PUT concurrently. Acquired once here (not inside
    // the collect_* helpers) to stay re-entrancy-/deadlock-free, and held
    // across both collect calls below. Dropped at the end of the sync.
    let _guard = core.backend().github_sync_lock();

    // A github_unauthorized error has already cleared the dead token inside
    // collect_*, so by the time we record this attempt connection state is
    // clean. Both configured paths run even if one fails.
    let attempt = collect_sync_attempt(core);
    record_sync_attempt(core, SyncSource::Automatic, &attempt);
    log_automatic_attempt(&attempt);
}

/// The log's line for an automatic backup. A failure is named by its code
/// only: its message can name the GitHub account and the repository.
fn log_automatic_attempt(attempt: &SyncAttempt) {
    let SyncReport {
        synced_notes,
        files_written,
    } = attempt.report;
    if let Some(error) = &attempt.error {
        log::warn!(
            "Automatic GitHub backup failed ({}) after syncing {synced_notes} item(s) into {files_written} file(s)",
            error.code
        );
    } else {
        log::info!(
            "Automatically backed up {synced_notes} item(s) into {files_written} GitHub file(s)"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(items: u32, files: u32) -> Result<SyncReport, CommandError> {
        Ok(SyncReport {
            synced_notes: items,
            files_written: files,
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
        let notes = collect_notes(&state, &store, "test.scribe.sync").unwrap();
        assert_eq!((notes.synced_notes, notes.files_written), (0, 0));
        let all = collect_transcripts(&state, "test.scribe.sync").unwrap();
        assert_eq!((all.synced_notes, all.files_written), (0, 0));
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
            },
            error: Some(CommandError::new("github_unauthorized", "revoked")),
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
        ));
        let attempt = combine_sync_results("heron/heron-diary".into(), report(2, 1), refused);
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
        assert!(sync_replacements(&backup, text, uploaded).unwrap());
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
    use std::sync::Arc;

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
        let (tx, rx) = crossbeam_channel::unbounded::<()>();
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
                },
                Duration::from_millis(5),
                rx,
            )
        });
        tx.send(()).unwrap();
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
        let (tx, rx) = crossbeam_channel::unbounded::<()>();
        let polls = Arc::new(AtomicUsize::new(0));
        let synced = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (seen_polls, seen_synced) = (polls.clone(), synced.clone());
        let worker = thread::spawn(move || {
            worker_loop(
                move || ready_after(&seen_polls, 3, 7u32),
                move |core| seen_synced.lock().unwrap().push(*core),
                Duration::from_millis(5),
                rx,
            )
        });
        tx.send(()).unwrap();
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
            move |core| seen_synced.lock().unwrap().push(*core),
            Duration::from_millis(20),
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
            },
            Duration::from_millis(5),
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
                    },
                    Duration::ZERO,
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
        let attempt = combine_sync_results("alice/notes".into(), report(2, 1), report(3, 2));
        assert_eq!(attempt.repo, "alice/notes");
        assert_eq!(attempt.report.synced_notes, 5);
        assert_eq!(attempt.report.files_written, 3);
        assert!(attempt.error.is_none());
    }

    #[test]
    fn keeps_partial_progress_and_first_error() {
        let attempt = combine_sync_results(
            "alice/notes".into(),
            Err(CommandError::new("notes_failed", "notes failed")),
            report(3, 2),
        );
        assert_eq!(attempt.report.synced_notes, 3);
        assert_eq!(attempt.report.files_written, 2);
        assert_eq!(attempt.error.unwrap().code, "notes_failed");
    }
}
