//! The GitHub backup page's real engine (`CoreGitHubBackup`) on the real
//! engine started headless in a temporary folder, as `main` starts it: every
//! call the page makes answers by a deadline, none waits on a lock it already
//! holds, which the fixture engine cannot show.
//!
//! Nothing here reaches GitHub, a browser or a token. The three calls that
//! would (the sign-in's three steps and Disconnect) are never made, the
//! connection read (which reads the system's credential store) is answered
//! by a stand-in, and "Sync now" runs with both backup switches off, where
//! the engine answers before it looks for a token.

use std::sync::{Arc, mpsc};
use std::time::Duration;

use scribe_core::{
    error::CommandError, events::CoreEvent, github_backup::SyncReport, host::Flavor,
    sync_history::GitHubSyncActivity,
};
use scribe_native::{
    data_folder::Folders,
    engine,
    host::{NativeHost, NoWindow},
    pages::github_backup::{
        GitHubBackupController,
        engine::{BackupSettings, Connection, CoreGitHubBackup, GitHubBackupEngine, Patch, SignIn},
    },
    shutdown::EngineShutdown,
    state::ShellState,
};

/// Says what runs, straight to stderr past the test harness's capture: a
/// call that brings the process down leaves no captured output, but these
/// lines stay.
fn step(what: &str) {
    use std::io::Write as _;
    let _ = std::io::stderr().write_all(format!("github_backup_engine: {what}\n").as_bytes());
}

/// `call`'s answer, on a thread of its own, or a failure when it has not
/// answered by a deadline far past any real answer: a call that takes a lock
/// it holds never answers.
fn answers<T: Send + 'static>(what: &str, call: impl FnOnce() -> T + Send + 'static) -> T {
    step(what);
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = send.send(call());
    });
    receive
        .recv_timeout(Duration::from_secs(20))
        .unwrap_or_else(|_| panic!("{what} never answered (a lock taken twice?)"))
}

/// The real engine for everything that stays on this machine's database,
/// and refusals for everything that would leave it or read the credential
/// store.
struct Offline(CoreGitHubBackup);

fn offline() -> CommandError {
    CommandError::new("offline", "This test never reaches GitHub.")
}

impl GitHubBackupEngine for Offline {
    fn settings(&self) -> Result<BackupSettings, CommandError> {
        self.0.settings()
    }
    fn set(&self, patch: &Patch) -> Result<BackupSettings, CommandError> {
        self.0.set(patch)
    }
    fn connection(&self) -> Result<Connection, CommandError> {
        Ok(Connection {
            configured: true,
            connected: true,
            username: "invented".into(),
        })
    }
    fn activity(&self) -> Result<Option<GitHubSyncActivity>, CommandError> {
        self.0.activity()
    }
    fn start_sign_in(&self) -> Result<SignIn, CommandError> {
        Err(offline())
    }
    fn finish_sign_in(&self, _: &SignIn) -> Result<BackupSettings, CommandError> {
        Err(offline())
    }
    fn cancel_sign_in(&self, _: &SignIn) {}
    fn disconnect(&self) -> Result<BackupSettings, CommandError> {
        Err(offline())
    }
    fn sync_now(&self) -> Result<SyncReport, CommandError> {
        self.0.sync_now()
    }
}

#[test]
fn every_call_of_the_page_answers_on_the_real_engine() {
    let dir = tempfile::tempdir().unwrap();
    let host = Arc::new(
        NativeHost::new(
            Folders::under(dir.path()).paths(),
            Flavor::Dev,
            Arc::new(ShellState::new()),
            Box::new(NoWindow),
            false,
        )
        .unwrap(),
    );
    step("the engine starts");
    let core = engine::start(host).expect("the engine starts");
    let page = Arc::new(Offline(CoreGitHubBackup(core.clone())));
    let call = |what: &'static str| {
        let page = page.clone();
        move |f: fn(&Offline) -> String| answers(what, move || f(&page))
    };

    // The first read: nothing is set up.
    let first = call("the settings")(|p| {
        p.settings()
            .map(|s| format!("{} {} {}", s.repo.is_empty(), s.notes, s.all_transcripts))
            .unwrap_or_else(|e| e.code)
    });
    assert_eq!(first, "true false false");
    let none = call("the last attempt")(|p| format!("{:?}", p.activity().map(|a| a.is_none())));
    assert_eq!(none, "Ok(true)");

    // A repository saves, and reads back, in the engine's own settings.
    let saved = call("the repository save")(|p| {
        p.set(&Patch(vec![(
            "githubRepo",
            serde_json::Value::from("invented/notes"),
        )]))
        .map(|s| s.repo)
        .unwrap_or_else(|e| e.code)
    });
    assert_eq!(saved, "invented/notes");
    let read = call("the settings")(|p| p.settings().map(|s| s.repo).unwrap_or_default());
    assert_eq!(read, "invented/notes");

    // "Sync now" with both backups off answers before it looks for a token,
    // and the attempt is the last one from then on.
    let synced = call("Sync now")(|p| {
        p.sync_now()
            .map(|r| format!("{} {}", r.synced_notes, r.files_written))
            .unwrap_or_else(|e| e.code)
    });
    assert_eq!(synced, "0 0");
    let after = call("the last attempt")(|p| {
        p.activity()
            .map(|a| a.map(|a| a.repo))
            .map_or_else(|e| e.code, |repo| format!("{repo:?}"))
    });
    assert_eq!(after, "Some(\"invented/notes\")");

    // The whole page on it: it opens, reads everything and settles, and an
    // event and Refresh read again, each by the deadline.
    let engine: Arc<dyn GitHubBackupEngine> = page.clone();
    let shown = answers("the page", move || {
        let backup = GitHubBackupController::new(engine);
        backup.start();
        backup.wait_idle();
        step("the page opened");
        let opened = backup.model();
        backup.on_event(&CoreEvent::SettingsChanged(
            scribe_core::settings::AppSettings::default(),
        ));
        backup.refresh();
        backup.wait_idle();
        let later = backup.model();
        format!(
            "{} {:?} {} {}",
            opened.settings.repo,
            opened.error,
            opened.connected(),
            later.settings.repo
        )
    });
    assert!(shown.starts_with("invented/notes None true"), "{shown}");

    step("the engine shuts down");
    drop(page);
    let shutdown = EngineShutdown::new(move || core.shutdown());
    let _ = shutdown.run("test");
    step("done");
}
