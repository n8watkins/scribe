//! Publishes Scribe's dictation state to a small on-disk status file so a
//! second app (T-Hub) can tell when the user is actively talking and hold its
//! own voice announcements until they stop.
//!
//! The file lives at `app_cache_dir()/status.json`. Using the cache dir gives
//! the dev/prod split for free: the Scribe Dev flavor writes under its own
//! `.dev` identifier, so stable and dev never clobber each other's status.
//!
//! Writes are atomic (stage to a temp file, then rename over the target), the
//! same discipline the reader (T-Hub) uses, so a reader never observes a
//! half-written or truncated payload.
//!
//! The file is written on every state change ([`publish`]) and, only while a
//! dictation cycle is under way, re-written on a heartbeat ([`refresh`], from
//! `state_server`) so `updatedAt` stays fresh during a long recording. At
//! idle nothing writes it: an `Idle` file with an old `updatedAt` means the
//! same as a fresh one (not dictating), and its `pid` tells whether Scribe is
//! still running (contract section 7.2).
//!
//! Because nothing re-writes the file at idle, a write that fails (on
//! Windows the rename onto `status.json` can fail while a reader holds the
//! file open) is tried again with backoff on a thread of its own until one
//! succeeds, a newer state replaces it, or Scribe quits ([`stop_retrying`]).

use crate::app_state::{AppStateSnapshot, AppStatus};
use crate::dictation_state::{self, SCHEMA_VERSION};
use crate::host::Host;
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

/// Each status file's latest state, as Scribe asked for it, and whether
/// writing it is still owed. Every write happens under this lock, so a
/// heartbeat re-write can never land after a newer state's write and bring
/// the old state back.
static FILES: Mutex<Vec<FileState>> = Mutex::new(Vec::new());
/// A retry thread is running (it ends when nothing is owed).
static RETRYING: AtomicBool = AtomicBool::new(false);
/// The first and the longest wait between two tries of a failed write.
const RETRY_FIRST: Duration = Duration::from_millis(100);
const RETRY_LONGEST: Duration = Duration::from_secs(5);

struct FileState {
    dir: PathBuf,
    /// The latest state asked for.
    snapshot: AppStateSnapshot,
    app_version: String,
    /// Its write failed and has not succeeded since.
    owed: bool,
    /// Scribe is quitting ([`stop_retrying`]): a failed write is not tried
    /// again.
    stopped: bool,
}

/// A status and when it began.
fn shown(snapshot: &AppStateSnapshot) -> (&AppStatus, DateTime<Utc>) {
    (&snapshot.status, snapshot.updated_at)
}

/// The on-disk payload. `rename_all = "camelCase"` keeps the JSON keys aligned
/// with the rest of Scribe's IPC surface (e.g. `updatedAt`).
///
/// This is a superset of the canonical snapshot in the dictation-state wire
/// contract; the derivation of `dictating` / `busy` lives in `dictation_state`
/// so this file and the HTTP transport cannot disagree.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct StatusFile {
    /// File-format version, matching the snapshot `schemaVersion` in the wire
    /// contract.
    schema_version: u32,
    /// Constant `"scribe"`, so a reader can confirm which producer wrote this.
    app: &'static str,
    /// Scribe's semver, for reader diagnostics / feature-gating: the running
    /// app's version as the host reports it (a Dev build's own pre-release).
    app_version: String,
    /// Current state-machine status, serialized exactly as the webview sees it
    /// (PascalCase: "Idle", "Recording", ...).
    status: AppStatus,
    /// Narrow flag: the microphone is actively capturing (mirrors the HTTP
    /// snapshot's `dictating`). Derived once, in `dictation_state`.
    dictating: bool,
    /// Broad flag: the user is anywhere inside the capture-to-insert cycle.
    busy: bool,
    /// DEPRECATED alias of `dictating`, kept for one release so existing readers
    /// (T-Hub) keep working while they migrate. Remove in a future version.
    listening: bool,
    /// When the current status was entered (the state machine's `updated_at`).
    since: DateTime<Utc>,
    /// When this file was last written. A reader compares this to wall-clock
    /// time to spot a stale file left behind by a crashed Scribe.
    updated_at: DateTime<Utc>,
    /// The writing process, so a reader can confirm Scribe is still alive.
    pid: u32,
}

/// Build the on-disk payload from a state snapshot. `now` is the file's write
/// time; `since` comes from the snapshot's `updated_at`; `app_version` is the
/// host's [`Host::app_version`].
fn build(
    snapshot: &AppStateSnapshot,
    now: DateTime<Utc>,
    pid: u32,
    app_version: String,
) -> StatusFile {
    let dictating = dictation_state::is_dictating(&snapshot.status);
    StatusFile {
        schema_version: SCHEMA_VERSION,
        app: dictation_state::APP_NAME,
        app_version,
        status: snapshot.status.clone(),
        dictating,
        busy: dictation_state::is_busy(&snapshot.status),
        listening: dictating,
        since: snapshot.updated_at,
        updated_at: now,
        pid,
    }
}

/// Atomically write `payload` as JSON to `dir/status.json`: stage to a sibling
/// temp file, then rename over the target so a reader never sees a partial
/// write. Creates `dir` if it is missing (a fresh profile, a manual wipe).
fn write_atomic(dir: &Path, payload: &StatusFile) -> std::io::Result<()> {
    static WRITES: AtomicU64 = AtomicU64::new(0);
    #[cfg(test)]
    fake::maybe_fail(dir)?;
    std::fs::create_dir_all(dir)?;
    let json = serde_json::to_vec_pretty(payload)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    let target = dir.join("status.json");
    // The temp file carries the pid and a count, so two flavors, a stale run
    // or two writes of this one can never share a staging path.
    let write = WRITES.fetch_add(1, Ordering::Relaxed);
    let staging = dir.join(format!("status.json.{}.{write}.tmp", payload.pid));
    std::fs::write(&staging, &json)?;
    match std::fs::rename(&staging, &target) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = std::fs::remove_file(&staging);
            Err(error)
        }
    }
}

/// Publish a state snapshot to the status file in the host's cache folder.
/// Best-effort: a failure is logged and swallowed, never propagated, so status
/// publishing can never disrupt dictation; the write is tried again in the
/// background until it succeeds. Called next to every `emit_state_snapshot`.
pub fn publish(host: &dyn Host, snapshot: &AppStateSnapshot) {
    write(host, snapshot, false);
}

/// Re-write the file with `snapshot` to refresh its `updatedAt` (the
/// heartbeat during a dictation cycle), but only while `snapshot` is still the
/// latest state asked for: a newer state is never overwritten. Best-effort,
/// like [`publish`].
pub fn refresh(host: &dyn Host, snapshot: &AppStateSnapshot) {
    write(host, snapshot, true);
}

/// Ends the retries of failed writes to the host's status file (at
/// shutdown, after the final `Idle`).
pub fn stop_retrying(host: &dyn Host) {
    let dir = host.paths().cache_dir();
    for file in lock_files().iter_mut().filter(|file| file.dir == dir) {
        file.stopped = true;
        file.owed = false;
    }
}

fn lock_files() -> std::sync::MutexGuard<'static, Vec<FileState>> {
    FILES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn write(host: &dyn Host, snapshot: &AppStateSnapshot, only_if_current: bool) {
    let dir = host.paths().cache_dir();
    let mut files = lock_files();
    let index = files.iter().position(|file| file.dir == dir);
    if only_if_current {
        // The heartbeat: only the latest state, and not while its write is
        // owed (the retry thread has it).
        match index.map(|index| &files[index]) {
            Some(file) if !file.owed && shown(&file.snapshot) == shown(snapshot) => {}
            _ => return,
        }
    }
    let index = index.unwrap_or_else(|| {
        files.push(FileState {
            dir: dir.to_path_buf(),
            snapshot: snapshot.clone(),
            app_version: String::new(),
            owed: false,
            stopped: false,
        });
        files.len() - 1
    });
    let file = &mut files[index];
    file.snapshot = snapshot.clone();
    file.app_version = host.app_version();
    let payload = build(
        &file.snapshot,
        Utc::now(),
        std::process::id(),
        file.app_version.clone(),
    );
    match write_atomic(dir, &payload) {
        Ok(()) => file.owed = false,
        Err(error) if file.stopped => {
            log::warn!("Could not write status file: {error}");
        }
        Err(error) => {
            log::warn!("Could not write status file: {error}; trying again shortly");
            file.owed = true;
            drop(files);
            start_retrying();
        }
    }
}

/// Starts the retry thread unless one is running.
fn start_retrying() {
    if RETRYING.swap(true, Ordering::SeqCst) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("status-file-retry".to_string())
        .spawn(retry_owed_writes);
    if let Err(error) = spawned {
        RETRYING.store(false, Ordering::SeqCst);
        log::warn!("Could not start retrying the status file: {error}");
    }
}

/// Tries every owed write again, waiting longer each round (up to
/// [`RETRY_LONGEST`]), until none is owed or Scribe quits. Each try writes
/// the latest state asked for, with a fresh `updatedAt`.
fn retry_owed_writes() {
    let mut wait = RETRY_FIRST;
    loop {
        std::thread::sleep(wait);
        let mut files = lock_files();
        for file in files.iter_mut().filter(|file| file.owed) {
            let payload = build(
                &file.snapshot,
                Utc::now(),
                std::process::id(),
                file.app_version.clone(),
            );
            if write_atomic(&file.dir, &payload).is_ok() {
                log::info!("Wrote the status file after an earlier failure");
                file.owed = false;
            }
        }
        if !files.iter().any(|file| file.owed) {
            // Cleared under the lock, so a write failing from now on starts
            // a new thread.
            RETRYING.store(false, Ordering::SeqCst);
            return;
        }
        drop(files);
        wait = (wait * 2).min(RETRY_LONGEST);
    }
}

/// Writes that fail on purpose, for tests: a reader holding the file open
/// on Windows, in any test's folder.
#[cfg(test)]
pub(crate) mod fake {
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    static FAILING: Mutex<Vec<(PathBuf, usize)>> = Mutex::new(Vec::new());

    /// The next `count` writes into `dir` fail.
    pub(crate) fn fail_writes(dir: &Path, count: usize) {
        let mut failing = FAILING.lock().unwrap();
        failing.retain(|(failing_dir, _)| failing_dir != dir);
        failing.push((dir.to_path_buf(), count));
    }

    pub(super) fn maybe_fail(dir: &Path) -> std::io::Result<()> {
        let mut failing = FAILING.lock().unwrap();
        if let Some((_, left)) = failing
            .iter_mut()
            .find(|(failing_dir, left)| failing_dir == dir && *left > 0)
        {
            *left -= 1;
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "a reader holds status.json open",
            ));
        }
        Ok(())
    }
}

/// Publish a fresh `Idle` snapshot. Used at startup (so the file exists before
/// the first real transition) and at shutdown (so a reader sees Scribe is no
/// longer listening).
pub fn publish_idle(host: &dyn Host) {
    let snapshot = AppStateSnapshot {
        status: AppStatus::Idle,
        error: None,
        updated_at: Utc::now(),
    };
    publish(host, &snapshot);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Dev build's version: not the engine crate's `CARGO_PKG_VERSION`.
    const DEV_VERSION: &str = "0.16.4-57";

    fn build(snapshot: &AppStateSnapshot, now: DateTime<Utc>, pid: u32) -> StatusFile {
        super::build(snapshot, now, pid, DEV_VERSION.to_string())
    }

    fn snapshot(status: AppStatus) -> AppStateSnapshot {
        AppStateSnapshot {
            status,
            error: None,
            updated_at: Utc::now(),
        }
    }

    #[test]
    fn build_derives_flags_and_carries_since() {
        let snap = snapshot(AppStatus::Recording);
        let now = Utc::now();
        let payload = build(&snap, now, 4242);
        assert!(payload.dictating);
        assert!(payload.busy);
        // `listening` stays a faithful alias of `dictating` for one release.
        assert_eq!(payload.listening, payload.dictating);
        assert_eq!(payload.since, snap.updated_at);
        assert_eq!(payload.updated_at, now);
        assert_eq!(payload.pid, 4242);
    }

    #[test]
    fn build_marks_idle_not_dictating_or_busy() {
        let payload = build(&snapshot(AppStatus::Idle), Utc::now(), 1);
        assert!(!payload.dictating);
        assert!(!payload.busy);
        assert!(!payload.listening);
    }

    #[test]
    fn build_marks_transcribing_busy_but_not_dictating() {
        // The broad flag must cover the whole cycle: mid-transcription, the mic
        // is closed but output would still collide with the pending result.
        let payload = build(&snapshot(AppStatus::Transcribing), Utc::now(), 1);
        assert!(!payload.dictating);
        assert!(payload.busy);
        assert!(!payload.listening);
    }

    #[test]
    fn payload_serializes_with_camelcase_keys() {
        let payload = build(&snapshot(AppStatus::Recording), Utc::now(), 7);
        let value: serde_json::Value = serde_json::to_value(&payload).unwrap();
        assert_eq!(value["schemaVersion"], 1);
        assert_eq!(value["app"], "scribe");
        assert_eq!(value["appVersion"], DEV_VERSION);
        assert_eq!(value["status"], "Recording");
        assert_eq!(value["dictating"], true);
        assert_eq!(value["busy"], true);
        assert_eq!(value["listening"], true);
        assert!(value.get("since").is_some());
        assert!(
            value.get("updatedAt").is_some(),
            "updatedAt must be camelCase"
        );
        assert_eq!(value["pid"], 7);
    }

    #[test]
    fn write_atomic_writes_valid_json_and_leaves_no_temp() {
        let dir = std::env::temp_dir().join(format!("scribe-status-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let payload = build(
            &snapshot(AppStatus::Stopping),
            Utc::now(),
            std::process::id(),
        );
        write_atomic(&dir, &payload).unwrap();

        let contents = std::fs::read_to_string(dir.join("status.json")).unwrap();
        let value: serde_json::Value = serde_json::from_str(&contents).unwrap();
        assert_eq!(value["status"], "Stopping");
        assert_eq!(value["dictating"], true);
        assert_eq!(value["listening"], true);

        // A successful write leaves no staging file behind.
        let left: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(left.is_empty(), "temp file must be renamed away: {left:?}");

        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The status file lands in the host's cache folder, created if missing,
    /// with no Tauri app in sight.
    #[test]
    fn publish_writes_into_the_hosts_cache_folder() {
        use crate::host::{Flavor, RecordingHost};
        use crate::paths::Paths;

        let root =
            std::env::temp_dir().join(format!("scribe-status-host-test-{}", std::process::id()));
        let cache = root.join("cache");
        let host = RecordingHost::new(
            Paths::from_parts(
                root.join("data"),
                cache.clone(),
                root.join("logs"),
                None,
                None,
            ),
            Flavor::Stable,
        );

        publish_idle(&host);
        let value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(cache.join("status.json")).unwrap())
                .unwrap();
        assert_eq!(value["status"], "Idle");
        assert_eq!(value["dictating"], false);

        publish(&host, &snapshot(AppStatus::Recording));
        let value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(cache.join("status.json")).unwrap())
                .unwrap();
        assert_eq!(value["status"], "Recording");
        // Publishing sends no event; the interface hears about state through
        // `scribe:app-state`, not the status file.
        assert!(host.events().is_empty());

        std::fs::remove_dir_all(&root).unwrap();
    }

    /// The heartbeat's re-write refreshes `updatedAt` only while the file
    /// still shows the same state: one that lost the race with a newer state
    /// never brings the old state back.
    #[test]
    fn a_refresh_never_overwrites_a_newer_state() {
        use crate::host::{Flavor, RecordingHost};
        use crate::paths::Paths;

        let root = tempfile::tempdir().unwrap();
        let cache = root.path().join("cache");
        let host = RecordingHost::new(
            Paths::from_parts(
                root.path().join("data"),
                cache.clone(),
                root.path().join("logs"),
                None,
                None,
            ),
            Flavor::Stable,
        );
        let read = || -> serde_json::Value {
            serde_json::from_str(&std::fs::read_to_string(cache.join("status.json")).unwrap())
                .unwrap()
        };

        // Nothing written yet: a refresh has nothing to refresh.
        let recording = snapshot(AppStatus::Recording);
        refresh(&host, &recording);
        assert!(!cache.join("status.json").exists());

        publish(&host, &recording);
        let first = read();
        refresh(&host, &recording);
        let refreshed = read();
        assert_eq!(refreshed["status"], "Recording");
        assert_eq!(refreshed["since"], first["since"]);
        assert_ne!(refreshed["updatedAt"], first["updatedAt"]);

        // Idle came in; the heartbeat still holding Recording writes nothing.
        let idle = snapshot(AppStatus::Idle);
        publish(&host, &idle);
        let at_idle = read();
        refresh(&host, &recording);
        assert_eq!(read(), at_idle);
        assert_eq!(at_idle["status"], "Idle");
    }

    fn temp_host(root: &Path) -> crate::host::RecordingHost {
        crate::host::RecordingHost::new(
            crate::paths::Paths::from_parts(
                root.join("data"),
                root.join("cache"),
                root.join("logs"),
                None,
                None,
            ),
            crate::host::Flavor::Stable,
        )
    }

    /// Waits up to ten seconds for `file` to show `status`.
    fn shows(file: &Path, status: &str) -> bool {
        let started = std::time::Instant::now();
        while started.elapsed() < Duration::from_secs(10) {
            let value = std::fs::read_to_string(file)
                .ok()
                .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
            if value.is_some_and(|value| value["status"] == status) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    /// A state change whose write fails (a reader holding the file open on
    /// Windows) is written again in the background until it succeeds, since
    /// nothing re-writes the file at idle; and a heartbeat does not write
    /// over the owed state meanwhile.
    #[test]
    fn a_failed_write_is_tried_again_until_it_succeeds() {
        let root = tempfile::tempdir().unwrap();
        let host = temp_host(root.path());
        let file = root.path().join("cache").join("status.json");
        let recording = snapshot(AppStatus::Recording);
        publish(&host, &recording);
        assert!(shows(&file, "Recording"));

        fake::fail_writes(&root.path().join("cache"), 3);
        let idle = snapshot(AppStatus::Idle);
        publish(&host, &idle);
        // Not written yet; an old heartbeat cannot write Recording back, and
        // even an Idle heartbeat leaves it to the retries.
        refresh(&host, &recording);
        refresh(&host, &idle);
        assert!(shows(&file, "Idle"), "the failed write was never repaired");
    }

    /// While a write is owed, a newer state replaces it: the retries write
    /// the latest state, never an older one.
    #[test]
    fn the_retries_write_the_latest_state() {
        let root = tempfile::tempdir().unwrap();
        let host = temp_host(root.path());
        let file = root.path().join("cache").join("status.json");
        publish_idle(&host);
        fake::fail_writes(&root.path().join("cache"), 4);
        publish(&host, &snapshot(AppStatus::Recording));
        publish(&host, &snapshot(AppStatus::Transcribing));
        assert!(shows(&file, "Transcribing"));
        // And then it stays.
        std::thread::sleep(Duration::from_millis(300));
        assert!(shows(&file, "Transcribing"));
    }

    /// After `stop_retrying` (shutdown) a failed write is not tried again.
    #[test]
    fn no_retries_after_stop() {
        let root = tempfile::tempdir().unwrap();
        let host = temp_host(root.path());
        let file = root.path().join("cache").join("status.json");
        publish(&host, &snapshot(AppStatus::Recording));
        stop_retrying(&host);
        fake::fail_writes(&root.path().join("cache"), 1);
        publish_idle(&host);
        std::thread::sleep(RETRY_FIRST * 5);
        let value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(value["status"], "Recording");
    }

    /// `appVersion` is the host's answer: the running app's own version,
    /// which a Dev or installer-upgrade build overrides, never the engine
    /// crate's `CARGO_PKG_VERSION`. Reading it is a query, so the host
    /// records no call.
    #[test]
    fn the_status_file_reports_the_hosts_app_version() {
        use crate::host::{Flavor, RecordingHost};
        use crate::paths::Paths;

        let root = std::env::temp_dir().join(format!(
            "scribe-status-version-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let cache = root.join("cache");
        let host = RecordingHost::new(
            Paths::from_parts(
                root.join("data"),
                cache.clone(),
                root.join("logs"),
                None,
                None,
            ),
            Flavor::Dev,
        )
        .with_app_version(DEV_VERSION);

        let written_version = || {
            let value: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(cache.join("status.json")).unwrap())
                    .unwrap();
            value["appVersion"].clone()
        };
        publish_idle(&host);
        assert_eq!(written_version(), DEV_VERSION);
        publish(&host, &snapshot(AppStatus::Recording));
        assert_eq!(written_version(), DEV_VERSION);
        assert_ne!(written_version(), env!("CARGO_PKG_VERSION"));
        assert!(host.events().is_empty());
        assert!(host.calls().is_empty());

        std::fs::remove_dir_all(&root).unwrap();
    }
}
