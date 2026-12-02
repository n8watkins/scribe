//! The start guard's wiring for safe mode (`docs/NATIVE-PHASE2.md`, step 7,
//! item 5): this start is counted until it is healthy, so that after two
//! starts in a row that never got there, the next one installs a newer
//! version before it builds any window (`scribe_core::updates::safe_mode`).
//!
//! The shell keeps one [`StartRecord`] for the process ([`START`]):
//!
//! 1. [`StartRecord::begin`] in `run()`, right after the single-copy guard
//!    (a launch that only hands its command line to the running copy never
//!    counts), before anything else that could fail. A counter that cannot
//!    be written means "start normally": it never stops Scribe from
//!    starting.
//! 2. [`StartRecord::setup_done`] at the end of setup and
//!    [`StartRecord::window_answered`] when the main window first asks the
//!    engine for something; the second of the two makes the start healthy
//!    and the count goes back to zero. A crash, a panic or a kill before that
//!    leaves it raised.
//! 3. An end on purpose before that takes this start's count back
//!    ([`StartRecord::ended_on_purpose`]): a quit, a self-test run, the end
//!    of the Windows session (`crate::session`). Handing over to an update's
//!    setup resets the count ([`StartRecord::handed_to_installer`]): the
//!    failures belonged to the version being replaced.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use scribe_core::updates::StartGuard;

/// This process's start.
pub static START: StartRecord = StartRecord::new();

/// One process's start, until it is healthy or ends.
pub struct StartRecord {
    guard: Mutex<Option<StartGuard>>,
    failed_before: AtomicU32,
    setup_done: AtomicBool,
    window_answered: AtomicBool,
}

impl Default for StartRecord {
    fn default() -> Self {
        Self::new()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl StartRecord {
    pub const fn new() -> Self {
        Self {
            guard: Mutex::new(None),
            failed_before: AtomicU32::new(0),
            setup_done: AtomicBool::new(false),
            window_answered: AtomicBool::new(false),
        }
    }

    /// Counts this start in the counter file at `path`, and returns how many
    /// starts in a row before it never got healthy (0 when the counter
    /// cannot be written: then safe mode is off for this start).
    pub fn begin(&self, path: PathBuf) -> u32 {
        match StartGuard::begin(path) {
            Ok(guard) => {
                let failed_before = guard.failed_before();
                if failed_before > 0 {
                    log::warn!(
                        "The last {failed_before} start(s) of Scribe ended before it was running"
                    );
                }
                self.failed_before.store(failed_before, Ordering::SeqCst);
                *lock(&self.guard) = Some(guard);
                failed_before
            }
            Err(error) => {
                log::warn!(
                    "The start counter could not be written ({error}); safe mode is off for this start"
                );
                0
            }
        }
    }

    /// The starts in a row before this one that never got healthy.
    pub fn failed_before(&self) -> u32 {
        self.failed_before.load(Ordering::SeqCst)
    }

    /// Setup is complete.
    pub fn setup_done(&self) {
        self.setup_done.store(true, Ordering::SeqCst);
        self.healthy_if_ready();
    }

    /// The main window asked the engine for something: its page loaded and
    /// runs.
    pub fn window_answered(&self) {
        self.window_answered.store(true, Ordering::SeqCst);
        self.healthy_if_ready();
    }

    fn healthy_if_ready(&self) {
        if !self.setup_done.load(Ordering::SeqCst) || !self.window_answered.load(Ordering::SeqCst) {
            return;
        }
        if let Some(guard) = lock(&self.guard).take() {
            match guard.healthy() {
                Ok(()) => log::info!("Scribe started cleanly; the start counter is reset"),
                Err(error) => log::warn!("The start counter could not be reset: {error}"),
            }
        }
    }

    /// Scribe ends on purpose before the start was healthy: this start's
    /// count is taken back.
    pub fn ended_on_purpose(&self) {
        if let Some(guard) = lock(&self.guard).take() {
            if let Err(error) = guard.abandon() {
                log::warn!("The start counter could not be reset: {error}");
            }
        }
    }

    /// An update's setup was started: the count goes back to zero, since the
    /// failed starts were the replaced version's.
    pub fn handed_to_installer(&self) {
        if let Some(guard) = lock(&self.guard).take() {
            if let Err(error) = guard.healthy() {
                log::warn!("The start counter could not be reset: {error}");
            }
        }
    }

    /// Whether this start is still counted (not yet healthy or ended).
    pub fn counting(&self) -> bool {
        lock(&self.guard).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(path: &std::path::Path) -> u32 {
        std::fs::read_to_string(path)
            .unwrap()
            .trim()
            .parse()
            .unwrap()
    }

    #[test]
    fn a_start_is_healthy_once_setup_and_the_window_are_both_done() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("start-count");
        // The window first, then setup.
        let start = StartRecord::new();
        assert_eq!(start.begin(path.clone()), 0);
        assert_eq!(count(&path), 1);
        start.window_answered();
        assert!(start.counting());
        start.setup_done();
        assert!(!start.counting());
        assert_eq!(count(&path), 0);
        // Setup first, then the window.
        let start = StartRecord::new();
        start.begin(path.clone());
        start.setup_done();
        assert!(start.counting());
        start.window_answered();
        assert_eq!(count(&path), 0);
    }

    #[test]
    fn two_crashed_starts_raise_the_count_for_the_third() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("start-count");
        for expected in 0..3 {
            // A crash: the record is never told anything more.
            let start = StartRecord::new();
            assert_eq!(start.begin(path.clone()), expected);
            assert_eq!(start.failed_before(), expected);
        }
    }

    #[test]
    fn an_end_on_purpose_takes_the_start_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("start-count");
        StartRecord::new().begin(path.clone()); // one crash
        let start = StartRecord::new();
        assert_eq!(start.begin(path.clone()), 1);
        start.ended_on_purpose();
        assert_eq!(count(&path), 1);
        // Once: a later end changes nothing.
        start.handed_to_installer();
        assert_eq!(count(&path), 1);
    }

    #[test]
    fn a_setup_handed_an_update_resets_the_count() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("start-count");
        StartRecord::new().begin(path.clone());
        StartRecord::new().begin(path.clone());
        let start = StartRecord::new();
        assert_eq!(start.begin(path.clone()), 2);
        start.handed_to_installer();
        assert_eq!(count(&path), 0);
    }

    #[test]
    fn an_unwritable_counter_never_stops_a_start() {
        let dir = tempfile::tempdir().unwrap();
        let blocker = dir.path().join("a file");
        std::fs::write(&blocker, "").unwrap();
        let start = StartRecord::new();
        assert_eq!(start.begin(blocker.join("start-count")), 0);
        assert!(!start.counting());
        start.setup_done();
        start.window_answered();
        start.ended_on_purpose();
    }
}
