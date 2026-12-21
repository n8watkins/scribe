//! The one-time backup at the switch to the native Windows app
//! (`docs/NATIVE-PHASE4.md`), shared by both apps so both honor it.
//!
//! The installed native copy's first start on data the Tauri app wrote
//! copies the database and `replacements.txt` into [`FOLDER`] in the data
//! folder (`%APPDATA%\com.natkins.scribe\before-native\` for Scribe), once,
//! before its engine opens anything ([`at_start`]). The database is copied
//! through SQLite's online backup API, never as a file copy of a live
//! database, and the copy counts only once it passed `PRAGMA quick_check`.
//!
//! What happened is kept in a state file beside the database
//! ([`STATE_FILE`]):
//!
//! - "taking" is written before anything is copied, so a start that stops
//!   half way, or a copy whose "taken" could not be recorded, is known.
//! - A copy already in [`FOLDER`] with a missing, "taking" or unreadable
//!   state counts as taken: it is never overwritten, and never removed by
//!   the backup step's failure handling.
//! - Once the native engine has opened the database ([`record_native_opened`],
//!   a marker of its own), no backup is ever taken: the data is no longer
//!   the Tauri app's alone.
//! - A backup that fails (a file held for a moment, a full disk) is tried
//!   again in the same start ([`at_start_with_retries`]), because the engine
//!   opens the data right after it; at most [`MAX_ATTEMPTS`] in all. Then it
//!   is logged and the app starts anyway.
//! - A copy taken is removed at the first start at least [`KEEP_FOR`] after
//!   it was taken, whatever the version; never earlier (a clock set back
//!   keeps it).
//!
//! Privacy: the copy holds dictated text, so what leaves the history leaves
//! the copy too, in both apps (the database code calls it, `db.rs`,
//! `settings_store.rs`):
//!
//! - "Clear history", "Clear notes", "Last transcript", turning History off
//!   and "Remove now" remove the whole copy ([`remove_now`]).
//! - Deleting one entry, editing one, and a restore that replaces entries
//!   delete those rows from the copy; the history and notes windows' trims
//!   run the same delete in it ([`remove_rows`], the trims on a thread of
//!   their own so a dictation's save never waits). Each runs with SQLite's
//!   secure delete and a `VACUUM`, so no deleted text stays in the file,
//!   which stays one file that passes `PRAGMA quick_check`. A copy that
//!   cannot be edited is removed whole.
//!
//! Only the files this module writes are ever removed, by name, never the
//! folder's other contents. Its log lines name files by kind, never by path,
//! and never say what a file holds.

use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OpenFlags, OptionalExtension};

/// The backup's folder, in the data folder.
pub const FOLDER: &str = "before-native";
/// The state file, in the data folder.
pub const STATE_FILE: &str = "native-switch.json";
/// The marker the native engine writes once it has opened the database.
pub const NATIVE_OPENED_FILE: &str = "native-switch.opened";
/// The database, in the data folder and in the backup (the engine's name).
pub const DATABASE: &str = "scribe.sqlite3";
/// The text replacements file, in the data folder and in the backup.
pub const REPLACEMENTS: &str = crate::replacements_file::FILE_NAME;
/// How many times the backup is tried before giving up.
pub const MAX_ATTEMPTS: u32 = 3;
/// The pause before the next try in the same start.
const RETRY_PAUSE: Duration = Duration::from_millis(400);
/// How long a backup is kept: removed at the first start after this.
pub const KEEP_FOR: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// How long a copy waits in all while another connection holds the source.
const BUSY_LIMIT: Duration = Duration::from_secs(30);
/// The pause between tries while another connection holds the source.
const BUSY_PAUSE: Duration = Duration::from_millis(100);
/// Pages copied per step.
const PAGES_PER_STEP: i32 = 256;

/// What a start did about the backup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Taken now.
    Taken,
    /// A copy already there (its "taken" was never recorded) now counts as
    /// taken; it was not touched.
    Adopted,
    /// There was no database to keep; recorded, never tried again.
    NothingToKeep,
    /// It failed this start (`attempts` so far); a later start tries again
    /// if the native engine has not opened the data by then.
    Failed { attempts: u32 },
    /// It failed [`MAX_ATTEMPTS`] times, or the native engine has already
    /// opened the data; never tried again.
    GaveUp,
    /// A copy taken earlier stays (not yet [`KEEP_FOR`] old).
    Kept,
    /// A copy taken earlier was removed now.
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
    /// A copy is being taken (written before anything is copied); the count
    /// includes this attempt.
    Taking {
        attempts: u32,
    },
    Taken {
        version: String,
        taken_at: u64,
    },
    NothingToKeep,
    Failed {
        attempts: u32,
    },
    GaveUp,
    Removed,
}

impl State {
    fn to_json(&self) -> serde_json::Value {
        match self {
            State::Taking { attempts } => {
                serde_json::json!({ "backup": "taking", "attempts": attempts })
            }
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
        let attempts = || u32::try_from(value.get("attempts")?.as_u64()?).ok();
        Some(match value.get("backup")?.as_str()? {
            "taking" => State::Taking {
                attempts: attempts()?,
            },
            "taken" => State::Taken {
                version: value.get("version")?.as_str()?.to_string(),
                taken_at: value.get("takenAt")?.as_u64()?,
            },
            "nothing-to-keep" => State::NothingToKeep,
            "failed" => State::Failed {
                attempts: attempts()?,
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

/// Writes the state durably: to a file of its own, flushed to the disk, then
/// renamed over the old one.
fn write_state(data_dir: &Path, state: &State) -> Result<(), String> {
    use std::io::Write;
    let path = data_dir.join(STATE_FILE);
    let partial = data_dir.join(format!("{STATE_FILE}.partial"));
    let text = serde_json::to_string_pretty(&state.to_json()).map_err(|e| e.to_string())?;
    let written = std::fs::File::create(&partial)
        .and_then(|mut file| {
            file.write_all(text.as_bytes())?;
            file.sync_all()
        })
        .and_then(|()| std::fs::rename(&partial, &path));
    written.map_err(|error| {
        let _ = std::fs::remove_file(&partial);
        error.kind().to_string()
    })
}

fn seconds(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or(0)
}

/// The backup's files: the folder, the database and the replacements in it.
fn backup_files(data_dir: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let folder = data_dir.join(FOLDER);
    let database = folder.join(DATABASE);
    let replacements = folder.join(REPLACEMENTS);
    (folder, database, replacements)
}

/// Whether the native engine has opened this data folder's database.
pub fn native_opened(data_dir: &Path) -> bool {
    data_dir.join(NATIVE_OPENED_FILE).exists()
}

/// Records, durably and once, that the native engine is about to open this
/// data folder's database: from then on no backup is ever taken here, since
/// the data is no longer the Tauri app's alone. Called before the engine
/// touches the data (the pre-rebrand migration and `Database::open`, which
/// migrates). When the marker cannot be written, the state file records
/// "gave-up" instead, which no later start takes a backup after either
/// (unless it already says taken, removed or nothing to keep, which never
/// take one). Returns whether either was recorded; when neither could be,
/// the data folder took no write at all, and the engine's own first write
/// fails the same way.
pub fn record_native_opened(data_dir: &Path) -> bool {
    use std::io::Write;
    let path = data_dir.join(NATIVE_OPENED_FILE);
    if path.is_file() {
        return true;
    }
    let written = std::fs::File::create(&path).and_then(|mut file| {
        file.write_all(b"The native app has opened this data folder's database.\n")?;
        file.sync_all()
    });
    let Err(error) = written else {
        return true;
    };
    log::warn!(
        "Could not record that the native app opened the data ({}); recording that no backup is to be taken instead",
        error.kind()
    );
    let _ = std::fs::remove_file(&path);
    let _guard = lock();
    match read_state(data_dir) {
        Ok(Some(State::Taken { .. } | State::Removed | State::GaveUp | State::NothingToKeep)) => {
            true
        }
        _ => match write_state(data_dir, &State::GaveUp) {
            Ok(()) => true,
            Err(why) => {
                log::error!(
                    "Could not record that the native app opened the data in the state file either ({why})"
                );
                false
            }
        },
    }
}

/// One edit of the backup at a time: the start's step, a row removal (also
/// one handed to a thread of its own), and a whole removal.
static COPY_LOCK: Mutex<()> = Mutex::new(());
/// Row removals handed to a thread of their own and not done yet.
static PENDING: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

fn lock() -> MutexGuard<'static, ()> {
    COPY_LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Rows the live history lost, which the backup loses too
/// ([`remove_rows`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rows {
    /// These entries: one deleted, one edited (its old text must not stay),
    /// or ones a restore replaced.
    Ids(Vec<String>),
    /// The history window's trim: dictations created before this time, and
    /// the last transcript buffer when it is older.
    DictationsBefore(chrono::DateTime<chrono::Utc>),
    /// The notes window's trim: notes created before this time.
    NotesBefore(chrono::DateTime<chrono::Utc>),
}

/// Whether a backup database is kept in `data_dir`: one file check, no
/// SQLite (the hooks on the history's paths call this first).
pub fn has_copy(data_dir: &Path) -> bool {
    backup_files(data_dir).1.is_file()
}

/// Takes `rows` out of the backup too, as the live history lost them: the
/// same delete in the copy, with SQLite's secure delete and a `VACUUM`, so
/// no deleted text stays in the file's free pages, and the copy stays one
/// file that passes `PRAGMA quick_check`. When the copy cannot be edited
/// for any reason, it is removed whole and "removed" is recorded: privacy
/// comes before keeping it. Nothing at all when there is no copy.
pub fn remove_rows(data_dir: &Path, rows: &Rows) {
    if !has_copy(data_dir) {
        return;
    }
    let _guard = lock();
    if !has_copy(data_dir) {
        return;
    }
    if let Err(why) = edit_copy(&backup_files(data_dir).1, rows) {
        log::warn!(
            "The backup from before the native switch could not be edited ({why}); it is removed whole"
        );
        match remove_now_locked(data_dir) {
            Ok(_) => {}
            Err(why) => log::warn!(
                "The backup from before the native switch could not be removed either ({why})"
            ),
        }
    }
}

/// [`remove_rows`] on a thread of its own, for the retention trim, which
/// runs on a dictation's save: the save never waits for the copy's
/// `VACUUM`. Nothing at all when there is no copy. [`settle`] waits for it.
pub fn remove_rows_in_background(data_dir: &Path, rows: Rows) {
    if !has_copy(data_dir) {
        return;
    }
    fn finished() {
        let (count, done) = &PENDING;
        *count.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
        done.notify_all();
    }
    *PENDING.0.lock().unwrap_or_else(PoisonError::into_inner) += 1;
    let folder = data_dir.to_path_buf();
    let job_rows = rows.clone();
    let spawned = std::thread::Builder::new()
        .name("before-native-trim".into())
        .spawn(move || {
            remove_rows(&folder, &job_rows);
            finished();
        });
    if let Err(error) = spawned {
        // No thread: done here instead, as the copy must still lose them.
        log::warn!("The backup's trim could not start a thread ({error}); trimming now");
        remove_rows(data_dir, &rows);
        finished();
    }
}

/// Waits until every trim handed to a thread is done (tests, and an engine
/// that stops).
pub fn settle() {
    let (count, done) = &PENDING;
    let mut count = count.lock().unwrap_or_else(PoisonError::into_inner);
    while *count > 0 {
        count = done.wait(count).unwrap_or_else(PoisonError::into_inner);
    }
}

/// The edit itself, on the copy at `path`.
fn edit_copy(path: &Path, rows: &Rows) -> Result<(), String> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|error| format!("it could not be opened ({})", sqlite_code(&error)))?;
    let sql = |error: rusqlite::Error| sqlite_code(&error);
    conn.busy_timeout(Duration::from_secs(5)).map_err(sql)?;
    conn.pragma_update(None, "secure_delete", "ON")
        .map_err(sql)?;
    let mut changed = match rows {
        Rows::Ids(ids) => {
            let mut changed = 0;
            for id in ids {
                changed += conn
                    .execute("DELETE FROM transcripts WHERE id = ?1", [id])
                    .map_err(sql)?;
            }
            changed
        }
        Rows::DictationsBefore(cutoff) => conn
            .execute(
                "DELETE FROM transcripts WHERE created_at < ?1 AND COALESCE(is_note, 0) = 0",
                [cutoff.to_rfc3339()],
            )
            .map_err(sql)?,
        Rows::NotesBefore(cutoff) => conn
            .execute(
                "DELETE FROM transcripts WHERE created_at < ?1 AND is_note = 1",
                [cutoff.to_rfc3339()],
            )
            .map_err(sql)?,
    };
    // The copy's last transcript buffer holds an entry's text too.
    if buffer_goes(&conn, rows)? {
        conn.execute(
            "UPDATE settings SET value = '' WHERE key IN ('last_transcript_buffer', 'last_transcript_id')",
            [],
        )
        .map_err(sql)?;
        changed += 1;
    }
    if changed == 0 {
        return Ok(());
    }
    // A rollback journal, never a WAL beside the copy, and the freed pages
    // rebuilt away.
    conn.query_row("PRAGMA journal_mode=DELETE", [], |row| {
        row.get::<_, String>(0)
    })
    .map_err(sql)?;
    conn.execute_batch("VACUUM").map_err(sql)?;
    let check: String = conn
        .query_row("PRAGMA quick_check", [], |row| row.get(0))
        .map_err(sql)?;
    conn.close()
        .map_err(|(_, error)| format!("it could not be closed ({})", sqlite_code(&error)))?;
    if check != "ok" {
        return Err("it did not pass SQLite's check after the edit".to_string());
    }
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        if PathBuf::from(name).exists() {
            return Err(format!("a {suffix} file stayed beside it"));
        }
    }
    Ok(())
}

/// Whether the copy's last transcript buffer goes with `rows`: its entry is
/// one of the ids, or it is older than the history window.
fn buffer_goes(conn: &Connection, rows: &Rows) -> Result<bool, String> {
    let value: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = 'last_transcript_buffer'",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|error| sqlite_code(&error))?;
    let Some(value) = value.filter(|value| !value.trim().is_empty()) else {
        return Ok(false);
    };
    let Ok(buffer) = serde_json::from_str::<crate::transcript::Transcript>(&value) else {
        // Text that cannot be read cannot be judged: it goes.
        return Ok(!matches!(rows, Rows::NotesBefore(_)));
    };
    Ok(match rows {
        Rows::Ids(ids) => ids.contains(&buffer.id),
        Rows::DictationsBefore(cutoff) => buffer.created_at < *cutoff,
        Rows::NotesBefore(_) => false,
    })
}

/// The installed native copy's step at each start, before its engine opens
/// the data: [`at_start`], tried again after a short pause while it fails
/// and tries are left. The start is the only chance there is: the engine opens
/// the data next, and from then on no backup is taken. A database that stayed
/// busy for [`BUSY_LIMIT`] is not waited for again.
pub fn at_start_with_retries(data_dir: &Path, version: &str, now: SystemTime) -> Outcome {
    let began = Instant::now();
    loop {
        let outcome = at_start(data_dir, version, now);
        if !matches!(outcome, Outcome::Failed { .. }) || began.elapsed() >= BUSY_LIMIT {
            return outcome;
        }
        std::thread::sleep(RETRY_PAUSE);
    }
}

/// One try: takes the backup once, or removes it when its time has come.
/// Never fails the start: whatever goes wrong is logged and recorded.
pub fn at_start(data_dir: &Path, version: &str, now: SystemTime) -> Outcome {
    let outcome = {
        let _guard = lock();
        run(data_dir, version, now)
    };
    match &outcome {
        Outcome::Taken => {
            log::info!("Backed up the database and replacements before the first native start")
        }
        Outcome::Adopted => log::info!(
            "A backup from before the native switch is already here; it counts as taken and is kept"
        ),
        Outcome::NothingToKeep => {
            log::info!("First native start: no database yet, so there was nothing to back up")
        }
        Outcome::Failed { attempts } => log::warn!(
            "The backup before the first native start failed (attempt {attempts} of {MAX_ATTEMPTS}); Scribe starts anyway"
        ),
        Outcome::GaveUp => log::warn!(
            "The backup before the first native start was given up; it will not be tried again"
        ),
        Outcome::Kept => log::info!("The backup from before the native switch is kept"),
        Outcome::Removed => {
            log::info!("Removed the backup from before the native switch (kept for 30 days)")
        }
        Outcome::Done | Outcome::StateUnknown => {}
    }
    outcome
}

fn run(data_dir: &Path, version: &str, now: SystemTime) -> Outcome {
    let (_, backup_database, _) = backup_files(data_dir);
    let copy_here = backup_database.is_file();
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
        Some(State::Taken { taken_at, .. }) => return remove_when_due(data_dir, taken_at, now),
        Some(State::NothingToKeep | State::GaveUp | State::Removed) => return Outcome::Done,
        // A copy whose "taken" was never recorded (the start stopped after
        // the copy was put in place): it counts as taken, untouched.
        None | Some(State::Taking { .. } | State::Failed { .. }) if copy_here => {
            return record(
                data_dir,
                State::Taken {
                    version: version.to_string(),
                    taken_at: seconds(now),
                },
                Outcome::Adopted,
            );
        }
        None => 0,
        Some(State::Taking { attempts } | State::Failed { attempts }) => attempts,
    };
    if native_opened(data_dir) {
        log::info!("The native app has already opened this data, so it is not backed up now");
        return record(data_dir, State::GaveUp, Outcome::GaveUp);
    }
    if attempts >= MAX_ATTEMPTS {
        return record(data_dir, State::GaveUp, Outcome::GaveUp);
    }
    if !data_dir.join(DATABASE).is_file() {
        return record(data_dir, State::NothingToKeep, Outcome::NothingToKeep);
    }
    let attempts = attempts + 1;
    // Before anything is copied, so a start that stops half way is known.
    if let Err(why) = write_state(data_dir, &State::Taking { attempts }) {
        log::warn!("The native switch's state file could not be written ({why}); no backup now");
        return Outcome::StateUnknown;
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

/// Takes the backup into a folder that holds no copy. On failure it removes
/// only what this attempt wrote (and the folder only when that leaves it
/// empty); a copy that was already there is never touched.
fn take(data_dir: &Path) -> Result<(), String> {
    let (folder, database, replacements) = backup_files(data_dir);
    if database.exists() {
        return Err("a backup is already there".to_string());
    }
    let mut wrote_database = false;
    let mut wrote_replacements = false;
    // The replacements first (a few bytes), then the database: a start that
    // stops after the database is in place, which a later start adopts as a
    // whole backup, always has both.
    let taken = (|| {
        std::fs::create_dir_all(&folder)
            .map_err(|error| format!("the backup folder could not be made ({})", error.kind()))?;
        let source = data_dir.join(REPLACEMENTS);
        if source.is_file() {
            wrote_replacements = true;
            copy_file(&source, &replacements).map_err(|error| {
                format!("the replacements could not be copied ({})", error.kind())
            })?;
        }
        copy_database(&data_dir.join(DATABASE), &database)?;
        wrote_database = true;
        Ok(())
    })();
    if taken.is_err() {
        if wrote_database {
            let _ = std::fs::remove_file(&database);
        }
        if wrote_replacements {
            let _ = std::fs::remove_file(&replacements);
        }
        let _ = std::fs::remove_dir(&folder);
    }
    taken
}

/// The database through SQLite's online backup API into a file of its own
/// that is renamed into place once it passed `PRAGMA quick_check`. First
/// from a read-only connection, so the source is not written; when that
/// cannot read it (a write-ahead log left by an app that was stopped, which
/// a read-only connection cannot recover), once more from a connection that
/// can, as the engine's own would at its start.
fn copy_database(source: &Path, target: &Path) -> Result<(), String> {
    match copy_database_with(source, target, OpenFlags::SQLITE_OPEN_READ_ONLY) {
        Ok(()) => Ok(()),
        Err(first) => {
            log::info!(
                "The read-only copy of the database failed ({first}); trying once with a connection that can recover it"
            );
            copy_database_with(source, target, OpenFlags::SQLITE_OPEN_READ_WRITE)
        }
    }
}

fn copy_database_with(source: &Path, target: &Path, flags: OpenFlags) -> Result<(), String> {
    let partial = target.with_extension("sqlite3.partial");
    remove_partial(&partial);
    let copied = (|| {
        let from = Connection::open_with_flags(source, flags | OpenFlags::SQLITE_OPEN_NO_MUTEX)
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
        copy_pages(&from, &mut to)
            .map_err(|why| format!("the database could not be copied ({why})"))?;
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
        if target.exists() {
            return Err("a backup is already there".to_string());
        }
        std::fs::rename(&partial, target)
            .map_err(|error| format!("the copy could not be put in place ({})", error.kind()))
    })();
    if copied.is_err() {
        remove_partial(&partial);
    }
    copied
}

/// Every page, a step at a time; while another connection holds the source
/// it waits [`BUSY_PAUSE`] between tries, [`BUSY_LIMIT`] in all.
fn copy_pages(from: &Connection, to: &mut Connection) -> Result<(), String> {
    use rusqlite::backup::{Backup, StepResult};
    let backup = Backup::new(from, to).map_err(|error| sqlite_code(&error))?;
    let deadline = Instant::now() + BUSY_LIMIT;
    loop {
        match backup
            .step(PAGES_PER_STEP)
            .map_err(|error| sqlite_code(&error))?
        {
            StepResult::Done => return Ok(()),
            StepResult::More => {}
            _ => {
                if Instant::now() >= deadline {
                    return Err("the database stayed busy".to_string());
                }
                std::thread::sleep(BUSY_PAUSE);
            }
        }
    }
}

fn remove_partial(partial: &Path) {
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let mut name = partial.as_os_str().to_owned();
        name.push(suffix);
        let _ = std::fs::remove_file(PathBuf::from(name));
    }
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
fn remove_backup_files(data_dir: &Path) -> bool {
    let (folder, database, replacements) = backup_files(data_dir);
    let mut left = false;
    let database_partial = database.with_extension("sqlite3.partial").into_os_string();
    let partial_files: Vec<PathBuf> = ["", "-wal", "-shm", "-journal"]
        .iter()
        .map(|suffix| {
            let mut name = database_partial.clone();
            name.push(suffix);
            PathBuf::from(name)
        })
        .collect();
    for file in [
        database.clone(),
        replacements.clone(),
        replacements.with_extension("txt.partial"),
    ]
    .into_iter()
    .chain(partial_files)
    {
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

fn remove_when_due(data_dir: &Path, taken_at: u64, now: SystemTime) -> Outcome {
    if seconds(now) < taken_at.saturating_add(KEEP_FOR.as_secs()) {
        return Outcome::Kept;
    }
    if remove_backup_files(data_dir) {
        record(data_dir, State::Removed, Outcome::Removed)
    } else {
        log::warn!(
            "The backup from before the native switch could not be removed; a later start tries again"
        );
        Outcome::Kept
    }
}

/// What the backup is, for Your data: when it was taken and its size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupInfo {
    /// Seconds since 1970 (UTC) when it was taken; `None` when the state
    /// does not say.
    pub taken_at: Option<u64>,
    /// The bytes of its files.
    pub bytes: u64,
}

/// The backup in `data_dir`, if there is one.
pub fn info(data_dir: &Path) -> Option<BackupInfo> {
    let (_, database, replacements) = backup_files(data_dir);
    let database_bytes = std::fs::metadata(&database)
        .ok()
        .filter(|meta| meta.is_file())?
        .len();
    let replacements_bytes = std::fs::metadata(&replacements)
        .map(|meta| meta.len())
        .unwrap_or(0);
    let taken_at = match read_state(data_dir) {
        Ok(Some(State::Taken { taken_at, .. })) => Some(taken_at),
        _ => None,
    };
    Some(BackupInfo {
        taken_at,
        bytes: database_bytes + replacements_bytes,
    })
}

/// Removes the backup now, for good: "Remove now" on Your data, and every
/// action that takes dictated text out of the history (the copy holds it
/// too). Records "removed" so it is never taken again. Does nothing (and
/// writes nothing) in a data folder that never had one. Returns whether a
/// copy was removed; an error when one could not be.
pub fn remove_now(data_dir: &Path) -> Result<bool, String> {
    let _guard = lock();
    remove_now_locked(data_dir)
}

/// [`remove_now`], with the copy's lock already held.
fn remove_now_locked(data_dir: &Path) -> Result<bool, String> {
    let (folder, database, _) = backup_files(data_dir);
    let had_copy = database.exists() || folder.exists();
    let state = read_state(data_dir);
    let had_state = !matches!(state, Ok(None));
    if !had_copy && !had_state {
        return Ok(false);
    }
    if matches!(state, Ok(Some(State::Removed))) && !had_copy {
        return Ok(false);
    }
    let removed = remove_backup_files(data_dir);
    if !removed {
        return Err("a file of the backup could not be removed".to_string());
    }
    // A copy someone else's file keeps the folder for is still gone.
    if let Err(why) = write_state(data_dir, &State::Removed) {
        log::warn!("The native switch's state file could not be written ({why})");
    }
    Ok(had_copy)
}

/// [`remove_now`] for an action that took dictated text out of the
/// history; failures are logged, never returned (the action itself worked).
pub fn remove_after_history_change(data_dir: &Path) {
    match remove_now(data_dir) {
        Ok(true) => log::info!(
            "Removed the backup from before the native switch, since history was cleared or deleted"
        ),
        Ok(false) => {}
        Err(why) => log::warn!(
            "The backup from before the native switch could not be removed after history was cleared ({why})"
        ),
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

    fn copy_path(dir: &Path) -> PathBuf {
        dir.join(FOLDER).join(DATABASE)
    }

    fn texts(path: &Path) -> Vec<String> {
        let copy = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let mut statement = copy
            .prepare("SELECT text FROM transcripts ORDER BY id")
            .unwrap();
        statement
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    fn set_text(dir: &Path, text: &str) {
        let db = Connection::open(dir.join(DATABASE)).unwrap();
        db.execute("UPDATE transcripts SET text = ?1", [text])
            .unwrap();
    }

    #[test]
    fn the_first_start_on_tauri_data_backs_up_the_database_and_replacements() {
        let dir = tauri_data();
        let before = std::fs::read(dir.path().join(DATABASE)).unwrap();
        assert_eq!(at_start(dir.path(), "0.21.0", start()), Outcome::Taken);
        assert_eq!(texts(&copy_path(dir.path())), ["kept across the switch"]);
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
        set_text(dir.path(), "written by native");
        assert_eq!(at_start(dir.path(), "0.21.0", start() + DAY), Outcome::Kept);
        assert_eq!(texts(&copy_path(dir.path())), ["kept across the switch"]);
    }

    /// A Tauri app that was stopped mid-write leaves a write-ahead log that
    /// was never folded in (and no shared-memory file): the copy holds the
    /// last committed rows.
    #[test]
    fn a_killed_writers_database_is_backed_up_with_its_last_committed_rows() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DATABASE);
        let writer = Connection::open(&path).unwrap();
        writer
            .execute_batch(
                "PRAGMA journal_mode=WAL;
                 PRAGMA wal_autocheckpoint=0;
                 CREATE TABLE transcripts (id INTEGER PRIMARY KEY, text TEXT);
                 INSERT INTO transcripts (text) VALUES ('first');
                 INSERT INTO transcripts (text) VALUES ('last committed');",
            )
            .unwrap();
        // Stopped: no checkpoint, no clean close.
        std::mem::forget(writer);
        let wal = dir.path().join(format!("{DATABASE}-wal"));
        assert!(
            std::fs::metadata(&wal).unwrap().len() > 0,
            "the WAL holds the rows"
        );
        let _ = std::fs::remove_file(dir.path().join(format!("{DATABASE}-shm")));

        assert_eq!(at_start(dir.path(), "0.21.0", start()), Outcome::Taken);
        assert_eq!(texts(&copy_path(dir.path())), ["first", "last committed"]);
    }

    /// "taking" is on disk before anything is copied: a start that stopped
    /// after the copy was put in place, but before "taken" was recorded,
    /// leaves the copy, and the next start counts it as taken without
    /// copying the (since changed) data over it.
    #[test]
    fn a_copy_whose_taken_was_never_recorded_counts_as_taken_and_is_not_overwritten() {
        for state in [Some(State::Taking { attempts: 1 }), None] {
            let dir = tauri_data();
            assert_eq!(at_start(dir.path(), "0.21.0", start()), Outcome::Taken);
            match &state {
                Some(state) => write_state(dir.path(), state).unwrap(),
                None => std::fs::remove_file(dir.path().join(STATE_FILE)).unwrap(),
            }
            set_text(dir.path(), "written by native");
            assert_eq!(
                at_start(dir.path(), "0.21.0", start() + DAY),
                Outcome::Adopted,
                "{state:?}"
            );
            assert_eq!(texts(&copy_path(dir.path())), ["kept across the switch"]);
            assert!(matches!(
                read_state(dir.path()).unwrap(),
                Some(State::Taken { .. })
            ));
        }
    }

    /// A state file that cannot be understood stops the step: a copy there
    /// is neither overwritten nor removed, and none is taken.
    #[test]
    fn an_unreadable_state_touches_nothing() {
        let dir = tauri_data();
        std::fs::write(dir.path().join(STATE_FILE), "{ not json").unwrap();
        assert_eq!(
            at_start(dir.path(), "0.21.0", start()),
            Outcome::StateUnknown
        );
        assert!(!dir.path().join(FOLDER).exists());

        let dir = tauri_data();
        assert_eq!(at_start(dir.path(), "0.21.0", start()), Outcome::Taken);
        std::fs::write(dir.path().join(STATE_FILE), "{\"backup\":\"later\"}").unwrap();
        set_text(dir.path(), "written by native");
        for after in [DAY, 400 * DAY] {
            assert_eq!(
                at_start(dir.path(), "0.21.0", start() + after),
                Outcome::StateUnknown
            );
            assert_eq!(texts(&copy_path(dir.path())), ["kept across the switch"]);
        }
    }

    /// When "taking" cannot be written, nothing is copied.
    #[test]
    fn no_backup_is_taken_when_its_state_cannot_be_written() {
        let dir = tauri_data();
        // The partial file's name is taken by a folder: the write fails.
        std::fs::create_dir(dir.path().join(format!("{STATE_FILE}.partial"))).unwrap();
        assert_eq!(
            at_start(dir.path(), "0.21.0", start()),
            Outcome::StateUnknown
        );
        assert!(!dir.path().join(FOLDER).exists());
    }

    /// Once the native engine has opened the data, no backup is taken: a
    /// first start that failed and a data folder whose state is gone both
    /// give up rather than copy data the native app has written.
    #[test]
    fn no_backup_once_the_native_engine_opened_the_data() {
        let dir = tauri_data();
        std::fs::write(dir.path().join(FOLDER), "in the way").unwrap();
        assert_eq!(
            at_start(dir.path(), "0.21.0", start()),
            Outcome::Failed { attempts: 1 }
        );
        record_native_opened(dir.path());
        assert!(native_opened(dir.path()));
        std::fs::remove_file(dir.path().join(FOLDER)).unwrap();
        assert_eq!(at_start(dir.path(), "0.21.0", start()), Outcome::GaveUp);
        assert!(!dir.path().join(FOLDER).exists());
        assert_eq!(state(dir.path()), Some(State::GaveUp));

        let dir = tauri_data();
        record_native_opened(dir.path());
        assert_eq!(at_start(dir.path(), "0.21.0", start()), Outcome::GaveUp);
        assert!(!dir.path().join(FOLDER).exists());
        // Recording it again is harmless.
        record_native_opened(dir.path());
    }

    /// When the marker cannot be written, the state file says "gave-up" in
    /// its place: no later start takes a backup either. A state that
    /// already never takes one is left as it is.
    #[test]
    fn a_marker_that_cannot_be_written_is_recorded_as_gave_up() {
        let dir = tauri_data();
        // Its name is taken by a folder: the marker cannot be made.
        std::fs::create_dir(dir.path().join(NATIVE_OPENED_FILE)).unwrap();
        assert!(record_native_opened(dir.path()));
        assert_eq!(state(dir.path()), Some(State::GaveUp));
        assert_eq!(at_start(dir.path(), "0.21.0", start()), Outcome::Done);
        assert!(!dir.path().join(FOLDER).exists());

        let dir = tauri_data();
        assert_eq!(at_start(dir.path(), "0.21.0", start()), Outcome::Taken);
        std::fs::create_dir(dir.path().join(NATIVE_OPENED_FILE)).unwrap();
        assert!(record_native_opened(dir.path()));
        assert!(matches!(state(dir.path()), Some(State::Taken { .. })));

        // Neither can be written: said so, for the log.
        let dir = tauri_data();
        std::fs::create_dir(dir.path().join(NATIVE_OPENED_FILE)).unwrap();
        std::fs::create_dir(dir.path().join(format!("{STATE_FILE}.partial"))).unwrap();
        assert!(!record_native_opened(dir.path()));
    }

    /// The replacements go in before the database, so a start that stopped
    /// once the database was in place left both, and the backup a later
    /// start adopts is whole; a failed database copy takes the replacements
    /// it wrote back out.
    #[test]
    fn the_replacements_are_copied_before_the_database() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(DATABASE), "not a database at all").unwrap();
        std::fs::write(dir.path().join(REPLACEMENTS), "teh -> the\n").unwrap();
        assert_eq!(
            at_start(dir.path(), "0.21.0", start()),
            Outcome::Failed { attempts: 1 }
        );
        // The replacements were written, then taken back out.
        assert!(!dir.path().join(FOLDER).exists());
        assert!(dir.path().join(REPLACEMENTS).exists());
    }

    #[test]
    fn no_database_means_nothing_to_keep_and_no_later_backup() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            at_start(dir.path(), "0.21.0", start()),
            Outcome::NothingToKeep
        );
        assert!(!dir.path().join(FOLDER).exists());
        Connection::open(dir.path().join(DATABASE)).unwrap();
        assert_eq!(at_start(dir.path(), "0.21.0", start()), Outcome::Done);
        assert!(!dir.path().join(FOLDER).exists());
    }

    /// Removed at the first start 30 days after it was taken, whatever the
    /// version; never earlier, and not when the clock went back.
    #[test]
    fn the_backup_goes_at_the_first_start_30_days_later() {
        let dir = tauri_data();
        assert_eq!(at_start(dir.path(), "0.21.0", start()), Outcome::Taken);
        for (version, after) in [
            ("0.22.0", 29 * DAY),
            ("0.21.0", KEEP_FOR - Duration::from_secs(1)),
        ] {
            assert_eq!(
                at_start(dir.path(), version, start() + after),
                Outcome::Kept
            );
            assert!(copy_path(dir.path()).exists());
        }
        assert_eq!(at_start(dir.path(), "0.22.0", start() - DAY), Outcome::Kept);
        // The same version as took it.
        assert_eq!(
            at_start(dir.path(), "0.21.0", start() + KEEP_FOR),
            Outcome::Removed
        );
        assert!(!dir.path().join(FOLDER).exists());
        assert_eq!(state(dir.path()), Some(State::Removed));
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
        assert!(!copy_path(dir.path()).exists());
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
        std::fs::remove_file(dir.path().join(FOLDER)).unwrap();
        assert_eq!(at_start(dir.path(), "0.21.0", start()), Outcome::Done);
        assert!(!dir.path().join(FOLDER).exists());
        assert!(dir.path().join(DATABASE).exists());
    }

    /// The start itself tries three times: a file in the way for a moment
    /// costs a pause, not the backup.
    #[test]
    fn one_start_tries_three_times() {
        let dir = tauri_data();
        let in_the_way = dir.path().join(FOLDER);
        std::fs::write(&in_the_way, "in the way").unwrap();
        let freed = std::thread::spawn({
            let in_the_way = in_the_way.clone();
            move || {
                std::thread::sleep(RETRY_PAUSE / 2);
                std::fs::remove_file(in_the_way).unwrap();
            }
        });
        assert_eq!(
            at_start_with_retries(dir.path(), "0.21.0", start()),
            Outcome::Taken
        );
        freed.join().unwrap();
        assert_eq!(texts(&copy_path(dir.path())), ["kept across the switch"]);

        // In the way for good: given up in the same start.
        let dir = tauri_data();
        std::fs::write(dir.path().join(FOLDER), "in the way").unwrap();
        assert_eq!(
            at_start_with_retries(dir.path(), "0.21.0", start()),
            Outcome::GaveUp
        );
    }

    /// A start that stopped while taking counts as an attempt.
    #[test]
    fn a_start_that_stopped_while_taking_counts_as_an_attempt() {
        let dir = tauri_data();
        write_state(dir.path(), &State::Taking { attempts: 3 }).unwrap();
        assert_eq!(at_start(dir.path(), "0.21.0", start()), Outcome::GaveUp);
        assert!(!dir.path().join(FOLDER).exists());

        let dir = tauri_data();
        write_state(dir.path(), &State::Taking { attempts: 1 }).unwrap();
        assert_eq!(at_start(dir.path(), "0.21.0", start()), Outcome::Taken);
    }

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
        assert_eq!(texts(&copy_path(dir.path())), ["kept across the switch"]);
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

    /// "Remove now" and every history clearing: the copy goes, "removed"
    /// is recorded and it is never taken again; a data folder that never had
    /// one gets no file at all.
    #[test]
    fn remove_now_removes_the_copy_for_good() {
        let dir = tauri_data();
        assert_eq!(at_start(dir.path(), "0.21.0", start()), Outcome::Taken);
        let info = info(dir.path()).unwrap();
        assert_eq!(info.taken_at, Some(seconds(start())));
        assert!(info.bytes > 0);
        assert_eq!(remove_now(dir.path()), Ok(true));
        assert!(!dir.path().join(FOLDER).exists());
        assert_eq!(super::info(dir.path()), None);
        assert_eq!(state(dir.path()), Some(State::Removed));
        assert_eq!(at_start(dir.path(), "0.21.0", start()), Outcome::Done);
        assert!(!dir.path().join(FOLDER).exists());
        assert_eq!(remove_now(dir.path()), Ok(false));

        // The Tauri app's own folder, never switched: nothing is written.
        let dir = tauri_data();
        remove_after_history_change(dir.path());
        assert!(!dir.path().join(STATE_FILE).exists());
        assert!(!dir.path().join(FOLDER).exists());

        // A failed attempt is stopped for good too.
        let dir = tauri_data();
        std::fs::write(dir.path().join(FOLDER), "in the way").unwrap();
        assert_eq!(
            at_start(dir.path(), "0.21.0", start()),
            Outcome::Failed { attempts: 1 }
        );
        std::fs::remove_file(dir.path().join(FOLDER)).unwrap();
        assert_eq!(remove_now(dir.path()), Ok(false));
        assert_eq!(at_start(dir.path(), "0.21.0", start()), Outcome::Done);
        assert!(!dir.path().join(FOLDER).exists());
    }
}
