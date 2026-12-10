//! The quit waits for the GitHub backup page's work before the engine stops
//! (`EngineShutdown::run_after` with the window's `quit_work`, what `main`
//! runs on every quit: the tray's Quit, an update's exit, `--exit-after-ms`),
//! on Slint's headless platform and the fixture engine:
//!
//! - closing the window to the tray does not wait, and the backup goes on;
//! - a quit while a slow backup runs stops the engine only after it ended;
//! - a backup that never ends holds the quit for the bound only, and the log
//!   says so by kind, without the account or the repository;
//! - a sign-in waiting for the user is canceled and does not hold the quit.
//!
//! One test, so the testing backend is set up once.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use scribe_core::error::CommandError;
use scribe_core::github_backup::SyncReport;
use scribe_core::sync_history::GitHubSyncActivity;
use scribe_native::{
    nav::Page,
    pages::github_backup::{
        engine::{BackupSettings, Connection, GitHubBackupEngine, Patch, SignIn},
        fixtures::{self, Account, FixtureGitHubBackup},
    },
    shutdown::{EngineShutdown, Outcome, QUIT_WAIT},
    state::ShellState,
    window::MainWindow,
};

/// The fixture engine, with "Sync now" telling when it has returned.
struct Slow {
    fixture: Arc<FixtureGitHubBackup>,
    synced: AtomicBool,
}

impl GitHubBackupEngine for Slow {
    fn settings(&self) -> Result<BackupSettings, CommandError> {
        self.fixture.settings()
    }
    fn set(&self, patch: &Patch) -> Result<BackupSettings, CommandError> {
        self.fixture.set(patch)
    }
    fn connection(&self) -> Result<Connection, CommandError> {
        self.fixture.connection()
    }
    fn activity(&self) -> Result<Option<GitHubSyncActivity>, CommandError> {
        self.fixture.activity()
    }
    fn start_sign_in(&self) -> Result<SignIn, CommandError> {
        self.fixture.start_sign_in()
    }
    fn finish_sign_in(&self, sign_in: &SignIn) -> Result<BackupSettings, CommandError> {
        self.fixture.finish_sign_in(sign_in)
    }
    fn cancel_sign_in(&self, sign_in: &SignIn) {
        self.fixture.cancel_sign_in(sign_in)
    }
    fn disconnect(&self) -> Result<BackupSettings, CommandError> {
        self.fixture.disconnect()
    }
    fn sync_now(&self) -> Result<SyncReport, CommandError> {
        let answer = self.fixture.sync_now();
        self.synced.store(true, Ordering::SeqCst);
        answer
    }
}

/// Every log line, kept for the test to read.
fn log_lines() -> &'static Mutex<Vec<String>> {
    struct Keep(&'static Mutex<Vec<String>>);
    impl log::Log for Keep {
        fn enabled(&self, _: &log::Metadata) -> bool {
            true
        }
        fn log(&self, record: &log::Record) {
            self.0
                .lock()
                .unwrap()
                .push(format!("{} {}", record.level(), record.args()));
        }
        fn flush(&self) {}
    }
    static LINES: OnceLock<&'static Mutex<Vec<String>>> = OnceLock::new();
    LINES.get_or_init(|| {
        let lines: &'static Mutex<Vec<String>> = Box::leak(Box::new(Mutex::new(Vec::new())));
        log::set_boxed_logger(Box::new(Keep(lines))).expect("the only logger");
        log::set_max_level(log::LevelFilter::Info);
        lines
    })
}

fn quit_lines() -> Vec<String> {
    log_lines()
        .lock()
        .unwrap()
        .iter()
        .filter(|line| line.contains("Quitting without waiting"))
        .cloned()
        .collect()
}

/// Runs what the page's threads queued for the interface thread, as the
/// event loop would, without waiting for them.
fn spin() {
    slint::invoke_from_event_loop(|| {
        let _ = slint::quit_event_loop();
    })
    .unwrap();
    slint::run_event_loop().unwrap();
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(50));
    slint::platform::update_timers_and_animations();
}

/// Spins until `done` holds, for 10 seconds at most.
fn until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        spin();
    }
}

/// Opens the GitHub backup page and waits until it has read the engine.
fn open_page(main: &MainWindow) {
    main.open(Some(Page::GitHubBackup)).unwrap();
    until("the page", || main.github_backup().is_some());
    main.github_backup().unwrap().wait_idle();
    spin();
}

/// "Sync now" pressed with the backup held: returns once it runs.
fn start_held_sync(main: &MainWindow, slow: &Slow) {
    let page = main.github_backup().expect("the page is open");
    assert!(page.model().can_sync(), "connected, with a repository");
    slow.synced.store(false, Ordering::SeqCst);
    let before = sync_calls(&slow.fixture);
    slow.fixture.hold_sync(true);
    page.sync_now();
    until("the backup to start", || {
        sync_calls(&slow.fixture) > before && main.github_backup_network().busy()
    });
}

fn sync_calls(fixture: &FixtureGitHubBackup) -> usize {
    fixture
        .calls()
        .iter()
        .filter(|call| *call == "sync-now")
        .count()
}

/// What the engine's shutdown saw when it ran: whether the backup had
/// returned, and when.
type Seen = Arc<Mutex<Option<(bool, Instant)>>>;

/// The engine's shutdown, which records what it saw ([`Seen`]).
fn recording_shutdown(slow: &Arc<Slow>) -> (EngineShutdown, Seen) {
    let seen = Arc::new(Mutex::new(None));
    let shutdown = EngineShutdown::new({
        let slow = slow.clone();
        let seen = seen.clone();
        move || *seen.lock().unwrap() = Some((slow.synced.load(Ordering::SeqCst), Instant::now()))
    });
    (shutdown, seen)
}

#[test]
fn the_quit_waits_for_the_github_work_and_closing_to_the_tray_does_not() {
    let _ = log_lines();
    i_slint_backend_testing::init_integration_test_with_mock_time();

    let main = MainWindow::new(true, Arc::new(ShellState::new()), None);
    let fixture = Arc::new(FixtureGitHubBackup::new(None));
    fixture.set_account(Account::Connected);
    let slow = Arc::new(Slow {
        fixture: fixture.clone(),
        synced: AtomicBool::new(false),
    });
    main.use_github_backup(slow.clone());
    open_page(&main);
    let network = main.github_backup_network();

    // ---- closing to the tray does not wait; the backup goes on ----
    start_held_sync(&main, &slow);
    let began = Instant::now();
    main.close();
    until("the window to close", || !main.is_open());
    assert!(
        began.elapsed() < Duration::from_secs(2),
        "closing to the tray waits for nothing"
    );
    assert!(main.github_backup().is_none(), "the page is gone");
    assert!(network.busy(), "the backup goes on in the tray");
    assert!(!slow.synced.load(Ordering::SeqCst));

    // ---- a quit while it runs: the engine stops only after it ended ----
    let releaser = {
        let fixture = fixture.clone();
        std::thread::spawn(move || {
            // The slow call: it ends a moment after the quit was asked.
            std::thread::sleep(Duration::from_millis(300));
            fixture.hold_sync(false);
        })
    };
    let (shutdown, seen) = recording_shutdown(&slow);
    let work = main.quit_work();
    let asked = Instant::now();
    assert_eq!(
        shutdown.run_after(&[work.as_ref()], QUIT_WAIT, "test quit"),
        Outcome::Finished
    );
    releaser.join().unwrap();
    let (synced_first, stopped_at) = seen.lock().unwrap().expect("the engine was stopped");
    assert!(
        synced_first,
        "the engine stopped while the GitHub backup was still running"
    );
    assert!(
        stopped_at.duration_since(asked) < QUIT_WAIT,
        "the quit went on as soon as the backup ended"
    );
    assert!(!network.busy());
    assert!(quit_lines().is_empty(), "nothing was left running");

    // ---- a backup that never ends holds the quit for the bound only ----
    open_page(&main);
    start_held_sync(&main, &slow);
    let bound = Duration::from_millis(400);
    let (shutdown, seen) = recording_shutdown(&slow);
    let asked = Instant::now();
    assert_eq!(
        shutdown.run_after(&[work.as_ref()], bound, "test quit"),
        Outcome::Finished
    );
    let (synced_first, stopped_at) = seen.lock().unwrap().expect("the engine was stopped");
    assert!(!synced_first, "the backup never ended");
    assert!(
        stopped_at.duration_since(asked) >= bound,
        "the quit waited for the bound"
    );
    assert!(
        stopped_at.duration_since(asked) < bound + Duration::from_secs(3),
        "and then went on"
    );
    let lines = quit_lines();
    assert_eq!(
        lines,
        ["WARN Quitting without waiting longer for a GitHub backup: still running after 400 ms"],
        "one line, by kind"
    );
    for private in [fixtures::REPO, fixtures::LOGIN, "scribe-notes"] {
        assert!(!lines[0].contains(private), "the line names no {private}");
    }
    fixture.hold_sync(false);
    until("the held backup to end", || !network.busy());
    network.wait_settled();

    // ---- a sign-in waiting for the user is canceled, not waited for ----
    // The quit above let go of the open page: a fresh opening, as after a
    // start.
    main.close();
    until("the window to close", || !main.is_open());
    fixture.set_account(Account::Disconnected);
    open_page(&main);
    main.github_backup().unwrap().connect();
    until("the sign-in to wait for the user", || network.signing_in());
    let (shutdown, _) = recording_shutdown(&slow);
    let began = Instant::now();
    assert_eq!(
        shutdown.run_after(&[work.as_ref()], QUIT_WAIT, "test quit"),
        Outcome::Finished
    );
    assert!(
        began.elapsed() < Duration::from_secs(2),
        "a sign-in waiting for the user does not hold the quit"
    );
    assert!(
        fixture.calls().iter().any(|call| call == "cancel-sign-in"),
        "the quit canceled it, so it stores nothing"
    );
    assert!(!network.signing_in());
    assert_eq!(quit_lines().len(), 1, "no new line: nothing was left");
    network.wait_settled();
}
