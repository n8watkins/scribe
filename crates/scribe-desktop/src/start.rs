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
//!
//! Both shells run the same steps around it, from here: the session watch
//! ([`StartRecord::watch_session_end`]) and safe mode
//! ([`StartRecord::run_safe_mode`], with the real updater in
//! [`SafeModeUpdates`] and the notifications in [`SafeModeToasts`]; tests
//! hand fakes of both).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use scribe_core::host::Flavor;
use scribe_core::updates::{self, SafeModeInstall, StartGuard};

use crate::notify;
use crate::session::{self, SessionEnd};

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

    /// [`begin`](Self::begin) with the counter file in `cache_dir`, where
    /// both shells keep it (`updates::START_COUNT_FILE`).
    pub fn begin_in(&self, cache_dir: &Path) -> u32 {
        self.begin(cache_dir.join(updates::START_COUNT_FILE))
    }

    /// Watches the end of the Windows session for this start
    /// (`crate::session`): a sign-out, restart or shut down ends Scribe on
    /// purpose, however soon after the start; the watch records that and
    /// never delays it. A close the Restart Manager asks for (an installer
    /// replacing files) must also end Scribe, promptly: `on_close_app` does,
    /// through the shell's usual exit (which stops the engine) or, while
    /// nothing runs yet, by ending the process. Returns whether the watch
    /// runs (Windows only, once per process).
    pub fn watch_session_end(
        &'static self,
        on_close_app: impl Fn() + Send + Sync + 'static,
    ) -> bool {
        session::watch_end(move |end| self.session_ends(end, &on_close_app))
    }

    /// What the watch does when the session ends (`end`).
    pub fn session_ends(&self, end: SessionEnd, on_close_app: &dyn Fn()) {
        self.ended_on_purpose();
        match end {
            SessionEnd::Session => {
                log::info!("The Windows session ends; Scribe is ended on purpose");
            }
            SessionEnd::CloseApp => {
                log::info!("Windows asks Scribe to close (Restart Manager); exiting");
                on_close_app();
            }
        }
        log::logger().flush();
    }

    /// Safe mode, before the shell builds anything: after
    /// `updates::SAFE_MODE_AFTER` starts in a row that never got healthy,
    /// this one looks for a newer version (even with automatic installs
    /// off), tells the user, and starts its setup. On
    /// [`BeforeStart::ExitForSetup`] the count is reset and the shell must
    /// exit at once (code 0), so the copy the setup starts finds the
    /// single-copy guard free; otherwise it starts normally.
    pub fn run_safe_mode<U: SafeModeUpdater>(
        &self,
        updater: &U,
        notices: &impl SafeModeNotices,
    ) -> BeforeStart {
        let failed_before = self.failed_before();
        let Some(setup) = updater.find(failed_before, &mut || notices.checking(failed_before))
        else {
            return BeforeStart::StartNormally;
        };
        // Sent (or given up on) before this process exits for the setup.
        notices.installing(&updater.version(&setup));
        match updater.start(setup) {
            Ok(()) => {
                self.handed_to_installer();
                BeforeStart::ExitForSetup
            }
            Err(error) => {
                log::warn!("Safe mode: the setup did not start ({error}); starting normally");
                BeforeStart::StartNormally
            }
        }
    }
}

/// What [`StartRecord::run_safe_mode`] came to.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BeforeStart {
    /// Build the app as usual.
    StartNormally,
    /// A setup started: exit at once with code 0.
    ExitForSetup,
}

/// The updater's part of safe mode: [`SafeModeUpdates`] in the shells, a
/// fake in tests (nothing here may reach the network or start a setup).
pub trait SafeModeUpdater {
    /// A verified setup, ready to start.
    type Setup;
    /// The newer version's setup when this start needs safe mode
    /// (`failed_before` is high enough) and one is found; `on_checking` runs
    /// right before the network is asked.
    fn find(&self, failed_before: u32, on_checking: &mut dyn FnMut()) -> Option<Self::Setup>;
    /// The version `setup` installs.
    fn version(&self, setup: &Self::Setup) -> String;
    /// Starts the setup; on `Ok` it runs and Scribe must exit.
    fn start(&self, setup: Self::Setup) -> Result<(), String>;
}

/// What the user is told during safe mode: nothing is on screen during the
/// check (at most a minute), so the notifications say why.
pub trait SafeModeNotices {
    /// The check is about to start.
    fn checking(&self, failed_before: u32);
    /// A setup is about to start; returns once the notification was sent or
    /// given up on.
    fn installing(&self, version: &str);
}

/// The real updater (`scribe_core::updates`): `run_safe_mode` and
/// `start_safe_mode_install`, with this copy's version and cache folder.
pub struct SafeModeUpdates<'a> {
    pub flavor: Flavor,
    pub app_version: &'a str,
    pub cache_dir: &'a Path,
}

impl SafeModeUpdater for SafeModeUpdates<'_> {
    type Setup = SafeModeInstall;

    fn find(&self, failed_before: u32, on_checking: &mut dyn FnMut()) -> Option<SafeModeInstall> {
        updates::run_safe_mode(
            self.flavor,
            self.app_version,
            self.cache_dir,
            failed_before,
            on_checking,
        )
    }

    fn version(&self, setup: &SafeModeInstall) -> String {
        setup.version().to_string()
    }

    fn start(&self, setup: SafeModeInstall) -> Result<(), String> {
        updates::start_safe_mode_install(self.cache_dir, self.app_version, setup)
    }
}

/// [`SafeModeUpdates`] whose log names the setup by its file name only, with
/// no path and no parameters (the native shell; `LogPaths::ByKind`).
pub struct SafeModeUpdatesByFileName<'a>(pub SafeModeUpdates<'a>);

impl SafeModeUpdater for SafeModeUpdatesByFileName<'_> {
    type Setup = SafeModeInstall;

    fn find(&self, failed_before: u32, on_checking: &mut dyn FnMut()) -> Option<SafeModeInstall> {
        self.0.find(failed_before, on_checking)
    }

    fn version(&self, setup: &SafeModeInstall) -> String {
        self.0.version(setup)
    }

    fn start(&self, setup: SafeModeInstall) -> Result<(), String> {
        updates::start_safe_mode_install_logged(
            self.0.cache_dir,
            self.0.app_version,
            setup,
            scribe_core::rebrand::LogPaths::ByKind,
        )
    }
}

/// Safe mode's notifications, from `sender` (each shell's own).
pub struct SafeModeToasts {
    pub sender: notify::Sender,
    /// The flavor's display name (`Scribe`, `Scribe Dev`).
    pub name: &'static str,
}

impl SafeModeNotices for SafeModeToasts {
    fn checking(&self, failed_before: u32) {
        let name = self.name;
        let _ = notify::show(
            &self.sender,
            &format!("{name} is looking for a fix"),
            &format!(
                "{name} didn't start the last {failed_before} times. It's checking for a newer version first."
            ),
        );
    }

    fn installing(&self, version: &str) {
        let name = self.name;
        notify::show_and_wait(
            &self.sender,
            &format!("{name} is updating to fix a problem"),
            &format!("{name} is installing version {version}. It starts again when that's done."),
            Duration::from_secs(3),
        );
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

    /// The updater's part of safe mode, with nothing on the network: finds
    /// `found` once `failed_before` reaches the threshold, and starts it or
    /// fails as told. Records every call.
    struct FakeUpdater {
        found: Option<&'static str>,
        start_fails: bool,
        calls: std::cell::RefCell<Vec<String>>,
    }

    impl FakeUpdater {
        fn new(found: Option<&'static str>, start_fails: bool) -> Self {
            Self {
                found,
                start_fails,
                calls: Default::default(),
            }
        }

        fn calls(&self) -> Vec<String> {
            self.calls.borrow().clone()
        }
    }

    impl SafeModeUpdater for FakeUpdater {
        type Setup = &'static str;

        fn find(&self, failed_before: u32, on_checking: &mut dyn FnMut()) -> Option<&'static str> {
            self.calls
                .borrow_mut()
                .push(format!("find {failed_before}"));
            if failed_before < updates::SAFE_MODE_AFTER {
                return None;
            }
            on_checking();
            self.found
        }

        fn version(&self, setup: &&'static str) -> String {
            setup.to_string()
        }

        fn start(&self, setup: &'static str) -> Result<(), String> {
            self.calls.borrow_mut().push(format!("start {setup}"));
            if self.start_fails {
                Err("the setup is gone".into())
            } else {
                Ok(())
            }
        }
    }

    #[derive(Default)]
    struct FakeNotices(std::cell::RefCell<Vec<String>>);

    impl SafeModeNotices for FakeNotices {
        fn checking(&self, failed_before: u32) {
            self.0
                .borrow_mut()
                .push(format!("checking {failed_before}"));
        }

        fn installing(&self, version: &str) {
            self.0.borrow_mut().push(format!("installing {version}"));
        }
    }

    /// A start record after `crashes` starts that never got healthy.
    fn after_crashes(path: &std::path::Path, crashes: u32) -> StartRecord {
        for _ in 0..crashes {
            StartRecord::new().begin(path.to_path_buf());
        }
        let start = StartRecord::new();
        assert_eq!(start.begin(path.to_path_buf()), crashes);
        start
    }

    #[test]
    fn safe_mode_waits_for_two_failed_starts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("start-count");
        let start = after_crashes(&path, 1);
        let updater = FakeUpdater::new(Some("9.9.9"), false);
        let notices = FakeNotices::default();
        assert_eq!(
            start.run_safe_mode(&updater, &notices),
            BeforeStart::StartNormally
        );
        assert_eq!(updater.calls(), ["find 1"]);
        assert!(notices.0.borrow().is_empty(), "nobody is told anything");
        assert!(start.counting());
        assert_eq!(count(&path), 2);
    }

    #[test]
    fn safe_mode_starts_a_newer_setup_and_resets_the_count() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("start-count");
        let start = after_crashes(&path, 2);
        let updater = FakeUpdater::new(Some("9.9.9"), false);
        let notices = FakeNotices::default();
        assert_eq!(
            start.run_safe_mode(&updater, &notices),
            BeforeStart::ExitForSetup
        );
        assert_eq!(updater.calls(), ["find 2", "start 9.9.9"]);
        assert_eq!(*notices.0.borrow(), ["checking 2", "installing 9.9.9"]);
        assert!(!start.counting());
        assert_eq!(count(&path), 0, "the failures were the old version's");
    }

    #[test]
    fn safe_mode_starts_normally_when_nothing_newer_is_found() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("start-count");
        let start = after_crashes(&path, 3);
        let updater = FakeUpdater::new(None, false);
        let notices = FakeNotices::default();
        assert_eq!(
            start.run_safe_mode(&updater, &notices),
            BeforeStart::StartNormally
        );
        assert_eq!(updater.calls(), ["find 3"]);
        assert_eq!(*notices.0.borrow(), ["checking 3"]);
        assert!(start.counting(), "this start is still counted");
    }

    #[test]
    fn a_setup_that_does_not_start_lets_scribe_start_normally() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("start-count");
        let start = after_crashes(&path, 2);
        let updater = FakeUpdater::new(Some("9.9.9"), true);
        let notices = FakeNotices::default();
        assert_eq!(
            start.run_safe_mode(&updater, &notices),
            BeforeStart::StartNormally
        );
        assert_eq!(updater.calls(), ["find 2", "start 9.9.9"]);
        assert!(start.counting(), "still counted until it is healthy");
        assert_eq!(count(&path), 3);
    }

    #[test]
    fn the_end_of_the_session_is_an_end_on_purpose() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("start-count");
        for (end, closes) in [(SessionEnd::Session, 0), (SessionEnd::CloseApp, 1)] {
            let start = after_crashes(&path, 1);
            let closed = std::cell::Cell::new(0);
            start.session_ends(end, &|| closed.set(closed.get() + 1));
            assert_eq!(closed.get(), closes, "{end:?}");
            assert!(!start.counting(), "{end:?}");
            // This start's count was taken back; the crash before it stays.
            assert_eq!(count(&path), 1, "{end:?}");
            std::fs::remove_file(&path).unwrap();
        }
    }

    #[test]
    fn the_counter_lives_in_the_cache_folder() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache");
        let start = StartRecord::new();
        assert_eq!(start.begin_in(&cache), 0);
        assert_eq!(count(&cache.join(updates::START_COUNT_FILE)), 1);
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
