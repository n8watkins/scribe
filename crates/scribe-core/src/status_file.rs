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

use crate::app_state::{AppStateSnapshot, AppStatus};
use crate::dictation_state::{self, SCHEMA_VERSION};
use crate::host::Host;
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The state each status file last showed (its status and when that status
/// began), by file. Every write happens under this lock, so a heartbeat
/// re-write can never land after a newer state's write and bring the old
/// state back.
static LAST_STATE: Mutex<Vec<(PathBuf, ShownState)>> = Mutex::new(Vec::new());

/// A status and when it began: what a status file shows, for [`refresh`].
type ShownState = (AppStatus, DateTime<Utc>);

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
/// write. `dir` is assumed to already exist.
fn write_atomic(dir: &Path, payload: &StatusFile) -> std::io::Result<()> {
    let json = serde_json::to_vec_pretty(payload)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    let target = dir.join("status.json");
    // The temp file carries the pid so two flavors (or a stale run) can never
    // fight over the same staging path mid-write.
    let staging = dir.join(format!("status.json.{}.tmp", payload.pid));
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
/// publishing can never disrupt dictation. Called next to every
/// `emit_state_snapshot`.
pub fn publish(host: &dyn Host, snapshot: &AppStateSnapshot) {
    write(host, snapshot, false);
}

/// Re-write the file with `snapshot` to refresh its `updatedAt` (the
/// heartbeat during a dictation cycle), but only while the file still shows
/// that same state: a newer state written meanwhile is never overwritten.
/// Best-effort, like [`publish`].
pub fn refresh(host: &dyn Host, snapshot: &AppStateSnapshot) {
    write(host, snapshot, true);
}

fn write(host: &dyn Host, snapshot: &AppStateSnapshot, only_if_current: bool) {
    let dir = host.paths().cache_dir();
    let state = (snapshot.status.clone(), snapshot.updated_at);
    let mut last = LAST_STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let index = last.iter().position(|(file, _)| file == dir);
    if only_if_current && index.is_none_or(|index| last[index].1 != state) {
        return;
    }
    // The cache dir is created during setup(), but a first write on a fresh
    // profile (or after a manual wipe) should still succeed.
    if let Err(error) = std::fs::create_dir_all(dir) {
        log::warn!("Could not create cache dir for status file: {}", error);
        return;
    }
    let payload = build(snapshot, Utc::now(), std::process::id(), host.app_version());
    if let Err(error) = write_atomic(dir, &payload) {
        log::warn!("Could not write status file: {}", error);
    }
    match index {
        Some(index) => last[index].1 = state,
        None => last.push((dir.to_path_buf(), state)),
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
        let staging = dir.join(format!("status.json.{}.tmp", payload.pid));
        assert!(!staging.exists(), "temp file must be renamed away");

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
