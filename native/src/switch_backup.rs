//! The one-time backup at the switch (`docs/NATIVE-PHASE4.md`).
//!
//! The installed native copy's first start on data the Tauri app wrote
//! copies the database and `replacements.txt` into `before-native` in the
//! data folder (`%APPDATA%\com.natkins.scribe\before-native\` for Scribe),
//! once, before the engine writes anything. The database is copied through
//! SQLite's online backup API from a read-only connection, never as a file
//! copy of a live database, and the copy is checked (`PRAGMA quick_check`)
//! before it counts.
//!
//! What happened is kept in a state file beside the database
//! ([`STATE_FILE`]), so the backup is taken once:
//!
//! - No state file: this is the first start of a native copy on this data,
//!   so the data was last written by the Tauri app (or there is none yet).
//!   With no database there is nothing to keep, and that is recorded.
//! - A backup that fails (a full disk, an unreadable database) is logged
//!   and the app starts anyway; the next start tries again, at most
//!   [`MAX_ATTEMPTS`] starts in all, then it gives up for good.
//! - A backup taken is removed at the first start that is both at least
//!   [`KEEP_FOR`] after it was taken and on a later version than the one
//!   that took it; never earlier.
//!
//! Only the files this module writes are ever removed, by name, never the
//! folder's other contents. Its log lines name files by kind, never by path,
//! and never say what a file holds.
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OpenFlags};

/// The backup's folder, in the data folder.
pub const FOLDER: &str = "before-native";
/// The state file, in the data folder.
pub const STATE_FILE: &str = "native-switch.json";
/// The database, in the data folder and in the backup (the engine's name).
pub const DATABASE: &str = "scribe.sqlite3";
/// The text replacements file, in the data folder and in the backup.
pub const REPLACEMENTS: &str = scribe_core::replacements_file::FILE_NAME;
/// How many starts try the backup before giving up.
pub const MAX_ATTEMPTS: u32 = 3;
/// How long a backup is kept at least.
pub const KEEP_FOR: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// What a start did about the backup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Taken now.
    Taken,
    /// There was no database to keep; recorded, never tried again.
    NothingToKeep,
    /// It failed this start (`attempts` so far); a later start tries again.
    Failed { attempts: u32 },
    /// It failed [`MAX_ATTEMPTS`] times; never tried again.
    GaveUp,
    /// A backup taken earlier stays (too soon, or the same version).
    Kept,
    /// A backup taken earlier was removed now.
    Removed,
    /// Nothing to do: there was nothing to keep, it gave up, or it was
    /// removed already.
    Done,
    /// The state file could not be read or written; nothing was done, so
    /// nothing can be taken twice or removed early.
    StateUnknown,
}

/// The state file's contents.
#[derive(Debug, Clone, PartialEq, Eq)]
enum State {
    Taken { version: String, taken_at: u64 },
    NothingToKeep,
    Failed { attempts: u32 },
    GaveUp,
    Removed,
}

impl State {
    fn to_json(&self) -> serde_json::Value {
        match self {
            State::Taken { version, taken_at } => serde_json::json!({
                "backup": "taken", "version": version, "takenAt": taken_at,
            }),
            State::NothingToKeep => serde_json::json!({ "backup": "nothing-to-keep" }),
            State::Failed { attempts } => {
                serde_json::json!({ "backup": "failed", "attempts": attempts })
            }
            State::GaveUp => serde_json::json!({ "backup": "gave-up" }),
            State::Removed => serde_json::json!({ "backup": "removed" }),
        }
    }

    fn from_json(value: &serde_json::Value) -> Option<Self> {
        Some(match value.get("backup")?.as_str()? {
            "taken" => State::Taken {
                version: value.get("version")?.as_str()?.to_string(),
                taken_at: value.get("takenAt")?.as_u64()?,
            },
            "nothing-to-keep" => State::NothingToKeep,
            "failed" => State::Failed {
                attempts: u32::try_from(value.get("attempts")?.as_u64()?).ok()?,
            },
            "gave-up" => State::GaveUp,
            "removed" => State::Removed,
            _ => return None,
        })
    }
}

/// Reads the state: `Ok(None)` when there is no state file, an error when
/// there is one that cannot be read or understood.
fn read_state(data_dir: &Path) -> Result<Option<State>, String> {
    let path = data_dir.join(STATE_FILE);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.kind().to_string()),
    };
    let value: serde_json::Value =
        serde_json::from_str(&text).map_err(|_| "it is not JSON".to_string())?;
    State::from_json(&value)
        .map(Some)
        .ok_or_else(|| "it is not a state this version knows".to_string())
}

fn write_state(data_dir: &Path, state: &State) -> Result<(), String> {
    let path = data_dir.join(STATE_FILE);
    let partial = data_dir.join(format!("{STATE_FILE}.partial"));
    let text = serde_json::to_string_pretty(&state.to_json()).map_err(|e| e.to_string())?;
    std::fs::write(&partial, text)
        .and_then(|()| std::fs::rename(&partial, &path))
        .map_err(|error| {
            let _ = std::fs::remove_file(&partial);
            error.kind().to_string()
        })
}

fn seconds(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or(0)
}

/// Whether `candidate` is a later version than `taken_by`, in SemVer order
/// (the updater's). A version that cannot be read is never later.
fn later_version(candidate: &str, taken_by: &str) -> bool {
    let parse = |version: &str| semver::Version::parse(version.trim().trim_start_matches('v'));
    match (parse(candidate), parse(taken_by)) {
        (Ok(candidate), Ok(taken_by)) => candidate > taken_by,
        _ => false,
    }
}

/// The installed copy's step at each start, before the engine opens the
/// data: takes the backup once, or removes it when its time has come.
/// Never fails the start: whatever goes wrong is logged and recorded.
pub fn at_start(data_dir: &Path, version: &str, now: SystemTime) -> Outcome {
    let outcome = run(data_dir, version, now);
    match &outcome {
        Outcome::Taken => {
            log::info!("Backed up the database and replacements before the first native start")
        }
        Outcome::NothingToKeep => {
            log::info!("First native start: no database yet, so there was nothing to back up")
        }
        Outcome::Failed { attempts } => log::warn!(
            "The backup before the first native start failed (attempt {attempts} of {MAX_ATTEMPTS}); Scribe starts anyway"
        ),
        Outcome::GaveUp => log::warn!(
            "The backup before the first native start failed {MAX_ATTEMPTS} times; it will not be tried again"
        ),
        Outcome::Kept => log::info!("The backup from before the native switch is kept"),
        Outcome::Removed => log::info!(
            "Removed the backup from before the native switch (kept for 30 days and until a later version)"
        ),
        Outcome::Done | Outcome::StateUnknown => {}
    }
    outcome
}

fn run(data_dir: &Path, version: &str, now: SystemTime) -> Outcome {
    let state = match read_state(data_dir) {
        Ok(state) => state,
        Err(why) => {
            log::warn!(
                "The native switch's state file cannot be read ({why}); the backup step is skipped"
            );
            return Outcome::StateUnknown;
        }
    };
    let attempts = match state {
        None => 0,
        Some(State::Failed { attempts }) if attempts < MAX_ATTEMPTS => attempts,
        Some(State::Failed { .. }) => return Outcome::Done,
        Some(State::Taken {
            version: taken_by,
            taken_at,
        }) => {
            return remove_when_due(data_dir, version, &taken_by, taken_at, now);
        }
        Some(State::NothingToKeep | State::GaveUp | State::Removed) => return Outcome::Done,
    };
    let database = data_dir.join(DATABASE);
    if !database.is_file() {
        return record(data_dir, State::NothingToKeep, Outcome::NothingToKeep);
    }
    match take(data_dir) {
        Ok(()) => record(
            data_dir,
            State::Taken {
                version: version.to_string(),
                taken_at: seconds(now),
            },
            Outcome::Taken,
        ),
        Err(why) => {
            log::warn!("The backup before the first native start: {why}");
            let attempts = attempts + 1;
            if attempts >= MAX_ATTEMPTS {
                record(data_dir, State::GaveUp, Outcome::GaveUp)
            } else {
                record(
                    data_dir,
                    State::Failed { attempts },
                    Outcome::Failed { attempts },
                )
            }
        }
    }
}

/// Writes `state` and returns `outcome`, or [`Outcome::StateUnknown`] when
/// the state cannot be written.
fn record(data_dir: &Path, state: State, outcome: Outcome) -> Outcome {
    match write_state(data_dir, &state) {
        Ok(()) => outcome,
        Err(why) => {
            log::warn!("The native switch's state file could not be written ({why})");
            Outcome::StateUnknown
        }
    }
}

/// The backup's files: the folder, the database and the replacements in it.
fn backup_files(data_dir: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let folder = data_dir.join(FOLDER);
    let database = folder.join(DATABASE);
    let replacements = folder.join(REPLACEMENTS);
    (folder, database, replacements)
}

/// Takes the backup. On failure it leaves none of its own files behind
/// (and the folder only when something else is in it).
fn take(data_dir: &Path) -> Result<(), String> {
    let (folder, database, replacements) = backup_files(data_dir);
    let taken = (|| {
        std::fs::create_dir_all(&folder)
            .map_err(|error| format!("the backup folder could not be made ({})", error.kind()))?;
        copy_database(&data_dir.join(DATABASE), &database)?;
        let source = data_dir.join(REPLACEMENTS);
        if source.is_file() {
            copy_file(&source, &replacements).map_err(|error| {
                format!("the replacements could not be copied ({})", error.kind())
            })?;
        }
        Ok(())
    })();
    if taken.is_err() {
        remove_backup(data_dir);
    }
    taken
}

/// The database through SQLite's online backup API, from a read-only
/// connection (so the source is not written), into a file of its own that
/// is renamed into place once it passed `PRAGMA quick_check`.
fn copy_database(source: &Path, target: &Path) -> Result<(), String> {
    let partial = target.with_extension("sqlite3.partial");
    let _ = std::fs::remove_file(&partial);
    let copied = (|| {
        let from = Connection::open_with_flags(
            source,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|error| {
            format!(
                "the database could not be opened to read ({})",
                sqlite_code(&error)
            )
        })?;
        let mut to = Connection::open(&partial).map_err(|error| {
            format!(
                "the backup file could not be made ({})",
                sqlite_code(&error)
            )
        })?;
        rusqlite::backup::Backup::new(&from, &mut to)
            .and_then(|backup| backup.run_to_completion(256, Duration::ZERO, None))
            .map_err(|error| {
                format!("the database could not be copied ({})", sqlite_code(&error))
            })?;
        drop(from);
        // One self-contained file: the copy takes the source's WAL mode with
        // its pages, so it is switched back to a rollback journal, and the
        // check runs on the same connection, which leaves no side file.
        let check: String = to
            .query_row("PRAGMA journal_mode=DELETE", [], |row| {
                row.get::<_, String>(0)
            })
            .and_then(|_| to.query_row("PRAGMA quick_check", [], |row| row.get(0)))
            .map_err(|error| format!("the copy could not be checked ({})", sqlite_code(&error)))?;
        to.close().map_err(|(_, error)| {
            format!("the copy could not be closed ({})", sqlite_code(&error))
        })?;
        if check != "ok" {
            return Err("the copy did not pass SQLite's check".to_string());
        }
        std::fs::rename(&partial, target)
            .map_err(|error| format!("the copy could not be put in place ({})", error.kind()))
    })();
    if copied.is_err() {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let mut name = partial.clone().into_os_string();
            name.push(suffix);
            let _ = std::fs::remove_file(PathBuf::from(name));
        }
    }
    copied
}

/// A plain file, copied to a file of its own and renamed into place.
fn copy_file(source: &Path, target: &Path) -> std::io::Result<()> {
    let partial = target.with_extension("txt.partial");
    let copied = std::fs::copy(source, &partial).and_then(|_| std::fs::rename(&partial, target));
    if copied.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    copied
}

/// The SQLite error's code only: its message can quote the database.
fn sqlite_code(error: &rusqlite::Error) -> String {
    match error.sqlite_error_code() {
        Some(code) => format!("{code:?}"),
        None => "not an SQLite error".to_string(),
    }
}

/// Removes the backup's own files by name, then the folder when that leaves
/// it empty. Returns whether no backup file is left.
fn remove_backup(data_dir: &Path) -> bool {
    let (folder, database, replacements) = backup_files(data_dir);
    let mut left = false;
    for file in [
        database.clone(),
        database.with_extension("sqlite3.partial"),
        replacements.clone(),
        replacements.with_extension("txt.partial"),
    ] {
        match std::fs::remove_file(&file) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => left = true,
        }
    }
    // Only when empty: never anything this module did not write.
    let _ = std::fs::remove_dir(&folder);
    !left
}

fn remove_when_due(
    data_dir: &Path,
    version: &str,
    taken_by: &str,
    taken_at: u64,
    now: SystemTime,
) -> Outcome {
    let old_enough = seconds(now) >= taken_at.saturating_add(KEEP_FOR.as_secs());
    if !(old_enough && later_version(version, taken_by)) {
        return Outcome::Kept;
    }
    if remove_backup(data_dir) {
        record(data_dir, State::Removed, Outcome::Removed)
    } else {
        log::warn!(
            "The backup from before the native switch could not be removed; a later start tries again"
        );
        Outcome::Kept
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: Duration = Duration::from_secs(24 * 60 * 60);

    fn start() -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(1_800_000_000)
    }

    /// A data folder as the Tauri app leaves it: a database in WAL mode
    /// with a row in it, and a replacements file.
    fn tauri_data() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let db = Connection::open(dir.path().join(DATABASE)).unwrap();
        db.execute_batch(
            "PRAGMA journal_mode=WAL;
             CREATE TABLE transcripts (id INTEGER PRIMARY KEY, text TEXT);
             INSERT INTO transcripts (text) VALUES ('kept across the switch');",
        )
        .unwrap();
        drop(db);
        std::fs::write(dir.path().join(REPLACEMENTS), "teh -> the\n").unwrap();
        dir
    }

    fn state(dir: &Path) -> Option<State> {
        read_state(dir).unwrap()
    }

    fn backed_up_text(dir: &Path) -> String {
        let copy = Connection::open_with_flags(
            dir.join(FOLDER).join(DATABASE),
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        copy.query_row("SELECT text FROM transcripts", [], |row| row.get(0))
            .unwrap()
    }

    #[test]
    fn the_first_start_on_tauri_data_backs_up_the_database_and_replacements() {
        let dir = tauri_data();
        let before = std::fs::read(dir.path().join(DATABASE)).unwrap();
        assert_eq!(at_start(dir.path(), "0.21.0", start()), Outcome::Taken);
        assert_eq!(backed_up_text(dir.path()), "kept across the switch");
        assert_eq!(
            std::fs::read_to_string(dir.path().join(FOLDER).join(REPLACEMENTS)).unwrap(),
            "teh -> the\n"
        );
        // The source was only read.
        assert_eq!(std::fs::read(dir.path().join(DATABASE)).unwrap(), before);
        assert_eq!(
            state(dir.path()),
            Some(State::Taken {
                version: "0.21.0".into(),
                taken_at: seconds(start())
            })
        );
        // No partial file is left, and the state holds nothing of the data.
        let names: Vec<_> = std::fs::read_dir(dir.path().join(FOLDER))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(names.len(), 2, "{names:?}");
        let text = std::fs::read_to_string(dir.path().join(STATE_FILE)).unwrap();
        assert!(
            !text.contains("kept across") && !text.contains("teh"),
            "{text}"
        );
    }

    /// Taken once: a later start, even after the data changed, neither
    /// takes it again nor touches it while it is due to stay.
    #[test]
    fn the_backup_is_taken_once() {
        let dir = tauri_data();
        assert_eq!(at_start(dir.path(), "0.21.0", start()), Outcome::Taken);
        let db = Connection::open(dir.path().join(DATABASE)).unwrap();
        db.execute("UPDATE transcripts SET text = 'written by native'", [])
            .unwrap();
        drop(db);
        assert_eq!(at_start(dir.path(), "0.21.0", start() + DAY), Outcome::Kept);
        assert_eq!(backed_up_text(dir.path()), "kept across the switch");
    }

    #[test]
    fn no_database_means_nothing_to_keep_and_no_later_backup() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            at_start(dir.path(), "0.21.0", start()),
            Outcome::NothingToKeep
        );
        assert!(!dir.path().join(FOLDER).exists());
        // The database the native app then writes is never backed up.
        Connection::open(dir.path().join(DATABASE)).unwrap();
        assert_eq!(at_start(dir.path(), "0.21.0", start()), Outcome::Done);
        assert!(!dir.path().join(FOLDER).exists());
    }

    /// Removed only at a start that is both 30 days later and on a later
    /// version; never earlier, whichever of the two comes first.
    #[test]
    fn the_backup_goes_only_after_30_days_and_on_a_later_version() {
        let dir = tauri_data();
        assert_eq!(at_start(dir.path(), "0.21.0", start()), Outcome::Taken);
        let backup = dir.path().join(FOLDER).join(DATABASE);
        for (version, after) in [
            ("0.22.0", 29 * DAY),
            ("0.22.0", KEEP_FOR - Duration::from_secs(1)),
            ("0.21.0", 31 * DAY),
            ("0.21.0", 400 * DAY),
            // Older, or a candidate of the same release.
            ("0.20.0", 31 * DAY),
            ("0.21.0-rc.1", 31 * DAY),
            ("not a version", 31 * DAY),
        ] {
            assert_eq!(
                at_start(dir.path(), version, start() + after),
                Outcome::Kept,
                "{version} after {after:?}"
            );
            assert!(backup.exists(), "{version} after {after:?}");
        }
        // A clock that went back keeps it too.
        assert_eq!(at_start(dir.path(), "0.22.0", start() - DAY), Outcome::Kept);
        assert_eq!(
            at_start(dir.path(), "0.21.1", start() + KEEP_FOR),
            Outcome::Removed
        );
        assert!(!dir.path().join(FOLDER).exists());
        assert_eq!(state(dir.path()), Some(State::Removed));
        // The data itself is untouched, and nothing is taken again.
        assert!(dir.path().join(DATABASE).exists());
        assert!(dir.path().join(REPLACEMENTS).exists());
        assert_eq!(
            at_start(dir.path(), "0.23.0", start() + 99 * DAY),
            Outcome::Done
        );
        assert!(!dir.path().join(FOLDER).exists());
    }

    /// Removal takes only the backup's own files: anything else someone put
    /// in the folder stays, and so does the folder.
    #[test]
    fn removal_takes_only_the_backups_own_files() {
        let dir = tauri_data();
        assert_eq!(at_start(dir.path(), "0.21.0", start()), Outcome::Taken);
        let other = dir.path().join(FOLDER).join("notes.txt");
        std::fs::write(&other, "mine").unwrap();
        assert_eq!(
            at_start(dir.path(), "0.22.0", start() + KEEP_FOR),
            Outcome::Removed
        );
        assert!(other.exists());
        assert!(!dir.path().join(FOLDER).join(DATABASE).exists());
        assert!(!dir.path().join(FOLDER).join(REPLACEMENTS).exists());
    }

    /// A backup that cannot be written (here the folder's name is taken by
    /// a file, as a full disk refuses a write) fails without stopping the
    /// start, leaves no partial copy, and is tried at most three times.
    #[test]
    fn a_failed_backup_is_retried_a_few_times_then_given_up() {
        let dir = tauri_data();
        std::fs::write(dir.path().join(FOLDER), "in the way").unwrap();
        assert_eq!(
            at_start(dir.path(), "0.21.0", start()),
            Outcome::Failed { attempts: 1 }
        );
        assert_eq!(
            at_start(dir.path(), "0.21.0", start()),
            Outcome::Failed { attempts: 2 }
        );
        assert_eq!(at_start(dir.path(), "0.21.0", start()), Outcome::GaveUp);
        assert_eq!(state(dir.path()), Some(State::GaveUp));
        // Never again, even once it could work.
        std::fs::remove_file(dir.path().join(FOLDER)).unwrap();
        assert_eq!(at_start(dir.path(), "0.21.0", start()), Outcome::Done);
        assert!(!dir.path().join(FOLDER).exists());
        // The data is untouched.
        assert!(dir.path().join(DATABASE).exists());
    }

    /// A retry that works after a failure takes the backup.
    #[test]
    fn a_retry_that_works_takes_the_backup() {
        let dir = tauri_data();
        std::fs::write(dir.path().join(FOLDER), "in the way").unwrap();
        assert_eq!(
            at_start(dir.path(), "0.21.0", start()),
            Outcome::Failed { attempts: 1 }
        );
        std::fs::remove_file(dir.path().join(FOLDER)).unwrap();
        assert_eq!(at_start(dir.path(), "0.21.0", start()), Outcome::Taken);
        assert_eq!(backed_up_text(dir.path()), "kept across the switch");
    }

    /// A database that is not one fails the check and leaves nothing.
    #[test]
    fn a_database_that_cannot_be_read_leaves_no_copy() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(DATABASE),
            "not a database at all, just text",
        )
        .unwrap();
        assert_eq!(
            at_start(dir.path(), "0.21.0", start()),
            Outcome::Failed { attempts: 1 }
        );
        assert!(!dir.path().join(FOLDER).exists());
    }

    /// A state file that cannot be understood stops the step: nothing is
    /// taken twice and nothing removed early.
    #[test]
    fn an_unreadable_state_does_nothing() {
        let dir = tauri_data();
        std::fs::write(dir.path().join(STATE_FILE), "{ not json").unwrap();
        assert_eq!(
            at_start(dir.path(), "0.21.0", start()),
            Outcome::StateUnknown
        );
        assert!(!dir.path().join(FOLDER).exists());
    }

    #[test]
    fn versions_compare_as_the_updater_does() {
        assert!(later_version("0.21.1", "0.21.0"));
        assert!(later_version("v0.22.0", "0.21.0"));
        assert!(later_version("0.21.0", "0.21.0-rc.2"));
        assert!(!later_version("0.21.0", "0.21.0"));
        assert!(!later_version("0.21.0-rc.2", "0.21.0"));
        assert!(!later_version("garbage", "0.21.0"));
    }
}
