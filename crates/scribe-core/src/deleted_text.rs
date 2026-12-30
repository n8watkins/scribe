//! Takes deleted text out of the database's files.
//!
//! SQLite's secure delete, which is on (`db.rs`), is not enough for that:
//!
//! - The log beside the database (`-wal`) keeps the pages as they were before
//!   the delete, and until it is written back the database file does too.
//! - Secure delete overwrites an entry where it is. When SQLite moved it to
//!   another page before, as many edits make it do, a copy can be left in the
//!   unused part of the old page.
//!
//! So what removes text says so in the same transaction ([`mark`]), and a
//! thread rebuilds the file (`VACUUM`) and empties the log soon after
//! ([`CleanUp`]). The mark goes only when both are done: a clean-up that a
//! crash, a quit or a full disk ended is taken up again.
//!
//! A dictation does not wait for it. The thread has a connection of its own,
//! so reading goes on meanwhile, and whoever has to write stops it
//! ([`CleanUp::busy_handler`]).

use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use chrono::Utc;
use rusqlite::{params, Connection, ErrorCode, InterruptHandle, OpenFlags, OptionalExtension as _};

use crate::db::{BUSY_TIMEOUT, COUNT_BUSY_TIMEOUT};

/// The mark, in the settings table: some id while the files may hold deleted
/// text, empty when they do not. A database without it comes from a version
/// that never cleaned up, so it may.
const MARK_KEY: &str = "deleted_text_left";

/// How a text went, which says how soon its last bytes do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextRemoved {
    /// The user deleted it.
    OnRequest,
    /// A timer deleted it, or other words took its place. That can happen
    /// with every dictation, so the file is not rebuilt each time.
    InPassing,
}

impl TextRemoved {
    fn wait(self) -> Duration {
        match self {
            // Several deletes in a row are one clean-up.
            Self::OnRequest => Duration::from_secs(3),
            Self::InPassing => Duration::from_secs(10 * 60),
        }
    }
}

/// The wait after a start, which has enough to do.
const AFTER_START: Duration = Duration::from_secs(20);
/// The wait after a clean-up that made way for something else.
const AFTER_MAKING_WAY: Duration = Duration::from_secs(10);
/// The wait after one that failed, as on a full disk.
const AFTER_FAILING: Duration = Duration::from_secs(10 * 60);
/// What stays free on the drive while the file is rebuilt.
const SPARE_ROOM: u64 = 100_000_000;

/// Notes that text is being removed. Call it in the transaction that removes
/// it.
pub(crate) fn mark(conn: &Connection) -> rusqlite::Result<()> {
    set_mark(conn, &uuid::Uuid::new_v4().to_string())
}

/// Notes that a new database holds no deleted text.
pub(crate) fn mark_new(conn: &Connection) -> rusqlite::Result<()> {
    set_mark(conn, "")
}

fn set_mark(conn: &Connection, value: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET
            value = excluded.value, updated_at = excluded.updated_at",
        params![MARK_KEY, value, Utc::now().to_rfc3339()],
    )?;
    Ok(())
}

fn read_mark(conn: &Connection) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT value FROM settings WHERE key = ?1",
        [MARK_KEY],
        |row| row.get(0),
    )
    .optional()
}

/// The clean-ups of one database, and their thread. It ends with this.
pub(crate) struct CleanUp {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

struct Shared {
    database: PathBuf,
    plan: Mutex<Plan>,
    changed: Condvar,
    /// Stops the clean-up that is running.
    running: Mutex<Option<InterruptHandle>>,
    /// A write gives up soon ([`CleanUp::hurry`]).
    in_a_hurry: AtomicBool,
    /// Tests: what is free on the drive.
    #[cfg(test)]
    room: Mutex<Option<u64>>,
    /// Tests: how many times the file was rebuilt.
    #[cfg(test)]
    rebuilt: std::sync::atomic::AtomicUsize,
}

#[derive(Default)]
struct Plan {
    due: Option<Instant>,
    stop: bool,
}

impl Plan {
    fn due_in(&mut self, wait: Duration) {
        let due = Instant::now() + wait;
        self.due = Some(self.due.map_or(due, |before| before.min(due)));
    }
}

/// How a clean-up ended.
#[derive(Debug, PartialEq, Eq)]
enum Ended {
    Done,
    /// Something else needed the database.
    MadeWay,
    /// Why, in words for the log: no path and nothing of the user's.
    Failed(String),
}

impl From<&rusqlite::Error> for Ended {
    fn from(error: &rusqlite::Error) -> Self {
        match error.sqlite_error_code() {
            Some(
                ErrorCode::DatabaseBusy
                | ErrorCode::DatabaseLocked
                | ErrorCode::OperationInterrupted,
            ) => Self::MadeWay,
            Some(code) => Self::Failed(format!("{code:?}")),
            None => Self::Failed("The database could not be read.".into()),
        }
    }
}

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

impl CleanUp {
    /// For the database that `conn` has open; takes up what an earlier run
    /// left. None for one in memory.
    pub(crate) fn of(conn: &Connection) -> rusqlite::Result<Option<Self>> {
        let Some(database) = conn.path().filter(|path| !path.is_empty()) else {
            return Ok(None);
        };
        let left = read_mark(conn)?.is_none_or(|mark| !mark.is_empty());
        let shared = Arc::new(Shared {
            database: database.into(),
            plan: Mutex::new(Plan {
                due: left.then(|| Instant::now() + AFTER_START),
                stop: false,
            }),
            changed: Condvar::new(),
            running: Mutex::new(None),
            in_a_hurry: AtomicBool::new(false),
            #[cfg(test)]
            room: Mutex::new(None),
            #[cfg(test)]
            rebuilt: Default::default(),
        });
        let theirs = shared.clone();
        let thread = std::thread::Builder::new()
            .name("deleted-text".into())
            .spawn(move || theirs.run())
            .inspect_err(|error| {
                // The mark stays, for the next start.
                log::warn!("Deleted text stays in the database file for now: {error}");
            })
            .ok();
        Ok(Some(Self { shared, thread }))
    }

    /// What the database's own connection does when something else is writing:
    /// it stops a clean-up and waits for its end, and waits for another
    /// program as long as `busy_timeout` would.
    pub(crate) fn busy_handler(&self) -> impl FnMut(i32) -> bool + Send + 'static {
        let shared = self.shared.clone();
        let mut began = Instant::now();
        move |tries| {
            if tries == 0 {
                began = Instant::now();
            }
            let hurry = shared.in_a_hurry.load(Ordering::Relaxed);
            // The last step of a rebuild, writing it out, can't be stopped.
            // On a slow disk a dictation's save waits for it and is not lost.
            let for_us = shared.make_way() && !hurry;
            std::thread::sleep(Duration::from_millis(if tries < 20 { 1 } else { 10 }));
            let limit = if hurry {
                COUNT_BUSY_TIMEOUT
            } else {
                BUSY_TIMEOUT
            };
            for_us || began.elapsed() < limit
        }
    }

    /// While on, a write gives up soon: what it stores is worth no wait.
    pub(crate) fn hurry(&self, on: bool) {
        self.shared.in_a_hurry.store(on, Ordering::Relaxed);
    }

    #[cfg(test)]
    pub(crate) fn in_a_hurry(&self) -> bool {
        self.shared.in_a_hurry.load(Ordering::Relaxed)
    }

    /// Text was removed and marked: cleans up in a while.
    pub(crate) fn after(&self, removed: TextRemoved) {
        lock(&self.shared.plan).due_in(removed.wait());
        self.shared.changed.notify_all();
    }

    /// Tests: cleans up now, if there is a need, and waits until it is done.
    #[cfg(test)]
    pub(crate) fn finish(&self) {
        let conn = Connection::open(&self.shared.database).unwrap();
        let began = Instant::now();
        while read_mark(&conn).unwrap().as_deref() != Some("") {
            assert!(
                began.elapsed() < Duration::from_secs(60),
                "never cleaned up"
            );
            self.now();
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[cfg(test)]
    fn now(&self) {
        lock(&self.shared.plan).due_in(Duration::ZERO);
        self.shared.changed.notify_all();
    }
}

impl Drop for CleanUp {
    fn drop(&mut self) {
        lock(&self.shared.plan).stop = true;
        self.shared.changed.notify_all();
        if let Some(thread) = self.thread.take() {
            // Asked again until it ends: it may just be beginning one.
            while !thread.is_finished() {
                self.shared.make_way();
                std::thread::sleep(Duration::from_millis(1));
            }
            let _ = thread.join();
        }
    }
}

impl Shared {
    fn run(&self) {
        let mut failed = false;
        while self.wait_until_due() {
            let ended = self.clean();
            let again = match &ended {
                Ended::Done => None,
                Ended::MadeWay => Some(AFTER_MAKING_WAY),
                Ended::Failed(why) => {
                    if !failed {
                        log::warn!(
                            "Deleted text could not be taken out of the database file yet; Scribe tries again later. {why}"
                        );
                    }
                    Some(AFTER_FAILING)
                }
            };
            failed = matches!(ended, Ended::Failed(_));
            if let Some(wait) = again {
                lock(&self.plan).due_in(wait);
            }
        }
    }

    /// Waits for the next clean-up. False when there will be none.
    fn wait_until_due(&self) -> bool {
        let mut plan = lock(&self.plan);
        loop {
            if plan.stop {
                return false;
            }
            let now = Instant::now();
            plan = match plan.due {
                None => self
                    .changed
                    .wait(plan)
                    .unwrap_or_else(PoisonError::into_inner),
                Some(due) if due > now => {
                    let waited = self.changed.wait_timeout(plan, due - now);
                    waited.unwrap_or_else(PoisonError::into_inner).0
                }
                Some(_) => {
                    plan.due = None;
                    return true;
                }
            };
        }
    }

    /// Stops a clean-up; false when none is running.
    fn make_way(&self) -> bool {
        let running = lock(&self.running);
        if let Some(running) = &*running {
            running.interrupt();
        }
        running.is_some()
    }

    fn clean(&self) -> Ended {
        let conn = match self.open() {
            Ok(conn) => conn,
            Err(error) => return (&error).into(),
        };
        *lock(&self.running) = Some(conn.get_interrupt_handle());
        let ended = self.clean_with(&conn);
        *lock(&self.running) = None;
        ended.unwrap_or_else(|error| (&error).into())
    }

    fn open(&self) -> rusqlite::Result<Connection> {
        let conn = Connection::open_with_flags(
            &self.database,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        // It never waits for others while it holds what they need.
        conn.busy_timeout(Duration::ZERO)?;
        conn.pragma_update(None, "secure_delete", "ON")?;
        Ok(conn)
    }

    fn clean_with(&self, conn: &Connection) -> rusqlite::Result<Ended> {
        let began = Instant::now();
        let left = read_mark(conn)?;
        if left.as_deref() == Some("") {
            return Ok(Ended::Done);
        }
        let rebuilt = self.rebuild(conn);
        if rebuilt == Ended::MadeWay {
            return Ok(rebuilt);
        }
        // Also when the disk is full: it takes no room, and the log holds
        // the most.
        if !self.empty_log(conn)? {
            return Ok(Ended::MadeWay);
        }
        if rebuilt != Ended::Done {
            return Ok(rebuilt);
        }
        // Not when more was removed meanwhile, which has a mark of its own.
        conn.execute(
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, '', ?3)
             ON CONFLICT(key) DO UPDATE SET value = '', updated_at = excluded.updated_at
             WHERE settings.value IS ?2",
            params![MARK_KEY, left, Utc::now().to_rfc3339()],
        )?;
        log::debug!(
            "Took deleted text out of the database file in {:?}",
            began.elapsed()
        );
        Ok(Ended::Done)
    }

    /// Writes the file anew from what is still in it.
    fn rebuild(&self, conn: &Connection) -> Ended {
        // It makes two copies for a moment: a temporary file and the log.
        let size = std::fs::metadata(&self.database).map_or(0, |file| file.len());
        if self
            .free_space()
            .is_some_and(|free| free < 2 * size + SPARE_ROOM)
        {
            return Ended::Failed("There is too little free disk space.".into());
        }
        match conn.execute_batch("VACUUM") {
            Ok(()) => {
                #[cfg(test)]
                self.rebuilt.fetch_add(1, Ordering::Relaxed);
                Ended::Done
            }
            Err(error) => (&error).into(),
        }
    }

    /// Writes the log back into the file and empties it; false when others
    /// were using it all the while.
    fn empty_log(&self, conn: &Connection) -> rusqlite::Result<bool> {
        let checkpoint = |how: &str| {
            conn.query_row(&format!("PRAGMA wal_checkpoint({how})"), [], |row| {
                row.get::<_, bool>(0)
            })
        };
        // Most of the work, during which others can write.
        let _ = checkpoint("PASSIVE");
        for _ in 0..50 {
            match checkpoint("TRUNCATE").map_err(|error| (Ended::from(&error), error)) {
                Ok(false) => return Ok(true),
                Ok(true) | Err((Ended::MadeWay, _)) => {}
                Err((_, error)) => return Err(error),
            }
            if lock(&self.plan).stop {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Ok(false)
    }

    fn free_space(&self) -> Option<u64> {
        #[cfg(test)]
        if let Some(room) = *lock(&self.room) {
            return Some(room);
        }
        crate::storage::free_space(self.database.parent().unwrap_or(Path::new(".")))
    }
}

#[cfg(test)]
mod tests;
