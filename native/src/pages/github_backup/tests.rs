//! The GitHub backup page's rules and controller, on the fixture engine:
//! today's words for readiness, coverage and the last attempt; what a
//! repository change saves; a refused save put back; the sign-in, Cancel,
//! disconnect and "Sync now"; GitHub work that goes on while the page is
//! closed; saves that outlive the page; a backup that is held up not
//! holding up the page's other work; Cancel reaching the engine at once;
//! and an action that panics not leaving the page busy.

use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Utc;
use scribe_core::error::CommandError;
use scribe_core::sync_history::{GitHubSyncActivity, SyncSource};

use super::engine::{BackupSettings, Connection, GitHubBackupEngine, Patch, SignIn};
use super::fixtures::{self, Account, FixtureGitHubBackup};
use super::model::{
    GitHubBackupModel, Readiness, activity_error, activity_text, coverage, repo_valid, synced_text,
};
use super::{GitHubBackupController, Network};

/// Waits for `done` to hold, for 10 seconds at most.
fn wait_for(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::yield_now();
    }
}

fn connected() -> GitHubBackupModel {
    let mut model = GitHubBackupModel::default();
    model.settings = fixtures::settings_of(Account::Connected);
    model.connection = Some(Connection {
        configured: true,
        connected: true,
        username: fixtures::LOGIN.into(),
    });
    model.activity = Some(fixtures::last_backup());
    model
}

fn opened(engine: &Arc<FixtureGitHubBackup>) -> GitHubBackupController {
    let page = GitHubBackupController::new(engine.clone());
    page.start();
    page.wait_idle();
    page
}

#[test]
fn the_repository_rule_is_todays() {
    for good in ["alice/scribe-notes", " a.b/c_d-1 ", "A/B"] {
        assert!(repo_valid(good), "{good}");
    }
    for bad in [
        "",
        "notes",
        "alice/",
        "/notes",
        "a/b/c",
        "alice/scribe notes",
        "ålice/x",
    ] {
        assert!(!repo_valid(bad), "{bad}");
    }
}

#[test]
fn readiness_and_coverage_say_what_todays_say() {
    let mut m = connected();
    assert_eq!(m.readiness(), Readiness::Ready);
    assert!(m.sync_ready() && m.can_sync());
    assert_eq!(m.coverage(), "Notes only");
    m.settings.all_transcripts = true;
    assert_eq!(m.coverage(), "Notes and dictations");
    m.settings.notes = false;
    assert_eq!(m.coverage(), "Dictations only");
    m.settings.all_transcripts = false;
    assert_eq!(coverage(&m.settings), "Nothing selected");
    assert_eq!(m.readiness(), Readiness::NothingSelected);
    assert!(!m.can_sync());
    // A bad repository is said first.
    m.settings.repo = "notes".into();
    assert_eq!(m.readiness(), Readiness::InvalidRepo);
    // Valid and chosen, but nothing connected.
    let mut gone = connected();
    gone.connection = None;
    assert_eq!(gone.readiness(), Readiness::NotConnected);
    // Busy: "Sync now" waits even when ready.
    let mut busy = connected();
    busy.busy = true;
    assert!(busy.sync_ready() && !busy.can_sync());
}

#[test]
fn the_last_attempt_reads_as_todays_for_this_repository_only() {
    let done = fixtures::last_backup();
    assert_eq!(
        activity_text(Some(&done), fixtures::REPO, &Utc),
        "Automatic: 5 items, 6 files on Dec 8, 2026, 2:38 PM"
    );
    let one = GitHubSyncActivity {
        synced_items: 1,
        files_written: 1,
        source: SyncSource::Manual,
        ..fixtures::last_backup()
    };
    assert_eq!(
        activity_text(Some(&one), fixtures::REPO, &Utc),
        "Manual: 1 item, 1 file on Dec 8, 2026, 2:38 PM"
    );
    // Nothing had changed since the backup before it.
    let none = GitHubSyncActivity {
        synced_items: 0,
        files_written: 0,
        ..fixtures::last_backup()
    };
    assert_eq!(
        activity_text(Some(&none), fixtures::REPO, &Utc),
        "Automatic: nothing new on Dec 8, 2026, 2:38 PM"
    );
    assert_eq!(synced_text(0, 0), "Nothing new to back up.");
    assert_eq!(synced_text(5, 1), "Backed up 5 items into 1 file.");
    let failed = fixtures::failed_backup();
    assert_eq!(
        activity_text(Some(&failed), fixtures::REPO, &Utc),
        "Automatic backup failed Dec 8, 2026, 2:38 PM"
    );
    assert_eq!(
        activity_error(Some(&failed), fixtures::REPO).as_deref(),
        Some(fixtures::BACKUP_FAILED)
    );
    let quiet = GitHubSyncActivity {
        error_message: None,
        ..fixtures::failed_backup()
    };
    assert_eq!(
        activity_error(Some(&quiet), fixtures::REPO).as_deref(),
        Some("The last GitHub backup did not complete.")
    );
    // Another repository's attempt is not this one's.
    assert_eq!(
        activity_text(Some(&failed), "alice/other", &Utc),
        "Not run for this repository"
    );
    assert_eq!(activity_error(Some(&failed), "alice/other"), None);
    assert_eq!(activity_error(Some(&done), fixtures::REPO), None);
    assert_eq!(
        activity_text(None, fixtures::REPO, &Utc),
        "Not run for this repository"
    );
    let mut m = connected();
    m.activity = Some(fixtures::failed_backup());
    assert!(m.activity_failed());
    m.settings.repo = "alice/other".into();
    assert!(!m.activity_failed());
}

#[test]
fn the_account_name_is_the_login_then_the_status_then_none() {
    let mut m = connected();
    assert_eq!(m.account(), fixtures::LOGIN);
    m.settings.login.clear();
    assert_eq!(m.account(), fixtures::LOGIN, "the status's username");
    m.connection.as_mut().unwrap().username.clear();
    assert_eq!(m.account(), "", "no name: the page says \"Connected\"");
    // Not connected: no name, so an emptied page carries none.
    assert_eq!(GitHubBackupModel::default().account(), "");
}

#[test]
fn a_repository_change_saves_only_what_changes() {
    let mut m = connected();
    // The same value, or the same with spaces around it: nothing.
    assert_eq!(m.repo_left(fixtures::REPO), None);
    assert_eq!(m.repo_left("  n8watkins/scribe-notes  "), None);
    assert!(m.activity.is_some());
    // A new one: saved trimmed, shown at once, the last attempt forgotten.
    let save = m.repo_left(" alice/notes ").expect("a save");
    assert_eq!(save.patch.describe(), "githubRepo=\"alice/notes\"");
    assert_eq!(m.settings.repo, "alice/notes");
    assert!(m.saving && m.activity.is_none());
    m.saved(save, Ok(m.settings.clone()));
    // Emptied: both backups go off with it (only the one that was on is
    // sent).
    let save = m.repo_left("   ").expect("a save");
    assert_eq!(
        save.patch.describe(),
        "githubRepo=\"\" githubSyncEnabled=false"
    );
    assert!(!m.settings.notes && !m.settings.all_transcripts);
}

#[test]
fn a_refused_save_puts_the_control_back_and_says_why() {
    let mut m = connected();
    let save = m.flip("githubSyncAllTranscripts", true).expect("a save");
    assert!(m.settings.all_transcripts && m.controls_wait());
    assert_eq!(
        m.flip("githubSyncEnabled", false),
        None,
        "one save at a time"
    );
    m.saved(
        save,
        Err(CommandError::new(
            "settings_invalid",
            "The repository is invalid.",
        )),
    );
    assert!(!m.settings.all_transcripts && !m.saving);
    assert_eq!(m.save_error.as_deref(), Some("The repository is invalid."));
    // The next save clears it.
    let save = m.flip("githubSyncEnabled", false).expect("a save");
    assert_eq!(m.save_error, None);
    m.saved(save, Err(CommandError::new("bare_code", "")));
    assert_eq!(m.save_error.as_deref(), Some("bare_code"));
    // Another window's change waits while a save runs.
    let save = m.flip("githubSyncEnabled", false).expect("a save");
    m.follow(BackupSettings::default());
    assert_eq!(m.settings.repo, fixtures::REPO);
    m.saved(save, Ok(BackupSettings::default()));
    m.follow(fixtures::settings_of(Account::Connected));
    assert_eq!(m.settings.repo, fixtures::REPO);
}

#[test]
fn the_page_reads_the_settings_the_connection_and_the_last_attempt() {
    let engine = Arc::new(FixtureGitHubBackup::new(None));
    let page = opened(&engine);
    assert_eq!(engine.calls(), ["settings", "status", "activity"]);
    let m = page.model();
    assert!(m.shows_backup() && m.sync_ready());
    assert_eq!(m.settings.repo, fixtures::REPO);

    engine.set_account(Account::Unconfigured);
    let page = opened(&engine);
    let m = page.model();
    assert!(m.unconfigured() && !m.shows_backup());
}

#[test]
fn signing_in_shows_the_code_then_connects() {
    let engine = Arc::new(FixtureGitHubBackup::new(None));
    engine.set_account(Account::Disconnected);
    let page = opened(&engine);
    assert!(!page.model().connected());
    page.connect();
    wait_for("the code", || page.model().sign_in.is_some());
    let m = page.model();
    assert!(m.busy);
    let shown = m.sign_in.unwrap();
    assert_eq!(shown.user_code, fixtures::USER_CODE);
    assert_eq!(shown.verification_uri, fixtures::VERIFICATION_URI);
    // A second press while it waits starts nothing.
    page.connect();
    engine.authorize();
    wait_for("the connection", || page.model().connected());
    page.wait_idle();
    let m = page.model();
    assert!(!m.busy && m.sign_in.is_none() && m.error.is_none());
    assert_eq!(m.settings.login, fixtures::LOGIN);
    assert_eq!(
        engine
            .calls()
            .iter()
            .filter(|c| *c == "start-sign-in")
            .count(),
        1
    );
}

#[test]
fn cancel_lets_go_at_once_and_stores_nothing() {
    let engine = Arc::new(FixtureGitHubBackup::new(None));
    engine.set_account(Account::Disconnected);
    let page = opened(&engine);
    page.connect();
    wait_for("the code", || page.model().sign_in.is_some());
    page.cancel_sign_in();
    let m = page.model();
    assert!(!m.busy && m.sign_in.is_none());
    assert_eq!(m.notice.as_deref(), Some("GitHub sign-in canceled."));
    assert!(
        engine.calls().iter().any(|c| c == "cancel-sign-in"),
        "the engine is told at once, not after the page's queued jobs"
    );
    page.wait_idle();
    let m = page.model();
    assert!(!m.connected(), "nothing was stored");
    assert_eq!(m.error, None, "the canceled poll's answer is not shown");
    assert_eq!(engine.account(), Account::Disconnected);
}

#[test]
fn a_late_authorize_after_cancel_stores_nothing_even_with_a_save_queued() {
    let engine = Arc::new(FixtureGitHubBackup::new(None));
    engine.set_account(Account::Disconnected);
    let page = opened(&engine);
    page.connect();
    wait_for("the code", || page.model().sign_in.is_some());
    // The page's job thread is held up by a save.
    engine.hold_saves(true);
    page.set_notes(true);
    page.cancel_sign_in();
    // The user authorizes on GitHub's page after pressing Cancel.
    engine.authorize();
    page.inner.network.wait_settled();
    assert_eq!(engine.account(), Account::Disconnected, "no token stored");
    let m = page.model();
    assert!(!m.connected() && m.sign_in.is_none() && !m.busy);
    assert_eq!(m.error, None, "the canceled sign-in draws nothing");
    assert_eq!(m.notice.as_deref(), Some("GitHub sign-in canceled."));
    engine.hold_saves(false);
    page.wait_idle();
    assert_eq!(engine.account(), Account::Disconnected);
}

#[test]
fn cancel_then_connect_again_signs_in() {
    let engine = Arc::new(FixtureGitHubBackup::new(None));
    engine.set_account(Account::Disconnected);
    let page = opened(&engine);
    page.connect();
    wait_for("the first code", || page.model().sign_in.is_some());
    page.cancel_sign_in();
    page.connect();
    wait_for("the second code", || page.model().sign_in.is_some());
    assert!(page.model().busy);
    engine.authorize();
    wait_for("the connection", || page.model().connected());
    page.wait_idle();
    let m = page.model();
    assert!(!m.busy && m.sign_in.is_none() && m.error.is_none());
    assert_eq!(engine.account(), Account::Connected);
    assert_eq!(
        engine
            .calls()
            .iter()
            .filter(|c| *c == "start-sign-in")
            .count(),
        2
    );
}

#[test]
fn only_the_page_the_window_shows_is_current() {
    let engine = Arc::new(FixtureGitHubBackup::new(None));
    let network = Network::new();
    let first = GitHubBackupController::with_network(engine.clone(), network.clone());
    assert!(first.is_current());
    // Closed: nothing is current, so its late redraws draw nothing.
    network.detach();
    assert!(!first.is_current());
    // Reopened: the new page is current, the old one still is not.
    let second = GitHubBackupController::with_network(engine, network);
    assert!(second.is_current() && !first.is_current());
}

#[test]
fn a_panicking_action_does_not_leave_the_page_busy() {
    let network = Network::new();
    let epoch = network.begin().expect("nothing runs");
    network.spawn(super::Work::Sync, epoch, || panic!("an invented failure"));
    network.wait_settled();
    assert!(!network.busy(), "the guard ended the action");
    assert!(network.begin().is_some(), "a new action can start");
}

#[test]
fn a_denied_sign_in_says_why() {
    let engine = Arc::new(FixtureGitHubBackup::new(None));
    engine.set_account(Account::Disconnected);
    let page = opened(&engine);
    page.connect();
    wait_for("the code", || page.model().sign_in.is_some());
    engine.deny("GitHub sign-in was denied.");
    wait_for("the answer", || !page.model().busy);
    page.wait_idle();
    let m = page.model();
    assert_eq!(m.error.as_deref(), Some("GitHub sign-in was denied."));
    assert!(m.sign_in.is_none() && !m.connected());
}

#[test]
fn a_waiting_sign_in_is_canceled_when_the_page_closes_or_the_app_quits() {
    // The window detaches the network when it drops the page, on leaving the
    // page and on quitting alike; `Core::shutdown` cancels no device flow.
    let engine = Arc::new(FixtureGitHubBackup::new(None));
    engine.set_account(Account::Disconnected);
    let network = Network::new();
    let page = GitHubBackupController::with_network(engine.clone(), network.clone());
    page.start();
    page.connect();
    wait_for("the code", || network.signing_in());
    let before = engine.calls().len();
    drop(page);
    network.detach();
    network.wait_settled();
    assert!(!network.signing_in() && !network.busy());
    let heard: Vec<String> = engine.calls()[before..].to_vec();
    assert_eq!(
        heard.iter().filter(|c| *c == "cancel-sign-in").count(),
        1,
        "the engine is told once: {heard:?}"
    );
    // The user authorizes afterwards: nothing is stored.
    engine.authorize();
    assert_eq!(engine.account(), Account::Disconnected);
    // Detaching again, or with nothing waiting, tells the engine nothing more.
    network.detach();
    assert_eq!(
        engine.calls()[before..]
            .iter()
            .filter(|c| *c == "cancel-sign-in")
            .count(),
        1
    );
    // A page opened afterwards starts clean, not waiting.
    let page = GitHubBackupController::with_network(engine.clone(), network);
    page.start();
    page.wait_idle();
    assert!(page.model().sign_in.is_none() && !page.model().connected());
}

#[test]
fn sync_now_reports_and_reads_the_last_attempt_again() {
    let engine = Arc::new(FixtureGitHubBackup::new(None));
    let page = opened(&engine);
    page.sync_now();
    page.wait_idle();
    let m = page.model();
    assert_eq!(m.notice.as_deref(), Some("Backed up 5 items into 6 files."));
    let last = m.current_activity().expect("the attempt");
    assert_eq!(last.source, SyncSource::Manual);
    assert_eq!(last.completed_at.to_rfc3339(), "2026-12-08T14:40:00+00:00");

    engine.fail_next("GitHub returned 403 for n8watkins/scribe-notes.");
    page.sync_now();
    page.wait_idle();
    let m = page.model();
    assert_eq!(m.notice, None);
    assert_eq!(
        m.error.as_deref(),
        Some("GitHub returned 403 for n8watkins/scribe-notes.")
    );
    assert!(m.activity_failed());
    assert!(
        engine.calls().iter().filter(|c| *c == "status").count() >= 2,
        "a failed backup reads the connection again: {:?}",
        engine.calls()
    );
    // Not ready: the press does nothing.
    let mut stored = engine.stored();
    stored.notes = false;
    engine.set_settings(stored);
    let page = opened(&engine);
    let before = engine.calls().len();
    page.sync_now();
    page.wait_idle();
    assert_eq!(engine.calls().len(), before);
}

#[test]
fn disconnect_clears_the_account_and_its_backups() {
    let engine = Arc::new(FixtureGitHubBackup::new(None));
    let page = opened(&engine);
    page.disconnect();
    page.wait_idle();
    let m = page.model();
    assert!(!m.connected() && !m.busy);
    assert_eq!(m.settings, BackupSettings::default());
    assert_eq!(m.activity, None);
}

#[test]
fn a_held_backup_does_not_hold_up_the_pages_jobs() {
    let engine = Arc::new(FixtureGitHubBackup::new(None));
    let page = opened(&engine);
    engine.hold_sync(true);
    page.sync_now();
    wait_for("the backup to start", || {
        engine.calls().iter().any(|c| c == "sync-now")
    });
    assert!(page.model().busy);
    // The switches wait while busy (today's `busy`), but the page's job
    // thread (here a settings read, Refresh) still runs while the backup is
    // held.
    page.refresh();
    page.wait_jobs();
    assert_eq!(
        engine.calls().last().map(String::as_str),
        Some("settings"),
        "the page's jobs ran while the backup was held"
    );
    assert!(page.model().busy, "the backup is still held");
    engine.hold_sync(false);
    page.wait_idle();
    assert!(!page.model().busy);
}

/// Backup turned off elsewhere while "Sync now" runs: the page says it
/// stopped, not that it failed or found nothing new.
#[test]
fn a_backup_turned_off_while_it_runs_says_it_stopped() {
    let engine = Arc::new(FixtureGitHubBackup::new(None));
    let page = opened(&engine);
    engine.hold_sync(true);
    page.sync_now();
    wait_for("the backup to start", || {
        engine.calls().iter().any(|c| c == "sync-now")
    });
    let off = [
        ("githubSyncEnabled", false.into()),
        ("githubSyncAllTranscripts", false.into()),
    ];
    engine.set(&Patch(off.to_vec())).unwrap();
    engine.hold_sync(false);
    page.wait_idle();
    let m = page.model();
    assert_eq!(m.notice.as_deref(), Some("Backup stopped."));
    assert_eq!(m.error, None);
}

#[test]
fn saves_asked_for_before_the_page_closed_still_reach_the_engine() {
    let engine = Arc::new(FixtureGitHubBackup::new(None));
    let page = opened(&engine);
    page.set_all_transcripts(true);
    drop(page);
    wait_for("the save", || {
        engine
            .calls()
            .iter()
            .any(|c| c == "set githubSyncAllTranscripts=true")
    });
    assert!(engine.stored().all_transcripts);
    // And a backup asked for: the engine runs it.
    let page = opened(&engine);
    page.sync_now();
    drop(page);
    wait_for("the backup", || {
        engine.calls().iter().any(|c| c == "sync-now")
    });
}

#[test]
fn no_device_code_in_what_the_page_shows_or_logs() {
    let sign_in = super::engine::SignIn {
        user_code: "ABCD-1234".into(),
        verification_uri: fixtures::VERIFICATION_URI.into(),
        device_code: "invented-secret-device-code".into(),
        interval: 5,
    };
    assert!(!format!("{sign_in:?}").contains("invented-secret-device-code"));
    let engine = Arc::new(FixtureGitHubBackup::new(None));
    engine.set_account(Account::Disconnected);
    let page = opened(&engine);
    page.connect();
    wait_for("the code", || page.model().sign_in.is_some());
    assert!(!format!("{:?}", page.model()).contains("invented-device-code"));
    assert!(
        engine
            .calls()
            .iter()
            .all(|c| !c.contains("invented-device-code"))
    );
    page.cancel_sign_in();
    page.wait_idle();
}

#[test]
fn a_panic_in_a_queued_job_stays_in_it() {
    let engine = Arc::new(FixtureGitHubBackup::new(None));
    let page = opened(&engine);
    // A bug in the engine's save: the page ends the save, says there is
    // nothing to show, and its next job still runs.
    engine.panic_next("set ");
    page.set_notes(false);
    page.wait_idle();
    let model = page.model();
    assert!(!model.saving, "the save ended");
    assert_eq!(
        model.save_error.as_deref(),
        Some(crate::friendly_error::NOTHING_TO_SHOW)
    );
    page.set_all_transcripts(true);
    page.wait_idle();
    assert!(engine.stored().all_transcripts, "the next job ran");
}

#[test]
fn a_panic_in_a_github_action_ends_it_and_says_so() {
    let engine = Arc::new(FixtureGitHubBackup::new(None));
    let page = opened(&engine);
    engine.panic_next("sync-now");
    page.sync_now();
    page.wait_idle();
    let model = page.model();
    assert!(!model.busy, "the action ended");
    assert_eq!(
        model.error.as_deref(),
        Some(crate::friendly_error::NOTHING_TO_SHOW)
    );
    page.sync_now();
    page.wait_idle();
    assert!(page.model().error.is_none(), "a new action starts clean");
}

#[test]
fn a_settings_event_heard_during_a_save_is_not_undone_by_its_answer() {
    let engine = Arc::new(FixtureGitHubBackup::new(None));
    let page = opened(&engine);
    engine.hold_saves(true);
    page.set_notes(false);
    wait_for("the save", || page.model().saving);
    // Another window stored a repository meanwhile.
    let settings = scribe_core::settings::AppSettings {
        github_repo: "alice/elsewhere".into(),
        ..scribe_core::settings::AppSettings::default()
    };
    page.on_event(&scribe_core::events::CoreEvent::SettingsChanged(settings));
    assert!(
        !page.model().settings.notes,
        "the save's change still shows"
    );
    engine.hold_saves(false);
    page.wait_idle();
    assert_eq!(page.model().settings.repo, "alice/elsewhere");
}

#[test]
fn a_read_older_than_an_event_is_not_shown() {
    let mut model = connected();
    let asked = model.heard();
    let newer = BackupSettings {
        repo: "alice/newer".into(),
        ..BackupSettings::default()
    };
    model.follow(newer);
    model.loaded(BackupSettings::default(), asked);
    assert_eq!(model.settings.repo, "alice/newer");
    let asked = model.heard();
    model.loaded(fixtures::settings_of(Account::Connected), asked);
    assert_eq!(model.settings.repo, fixtures::REPO);
}

#[test]
fn errors_are_shown_through_the_friendly_text_and_nowhere_else() {
    use super::model::error_text;
    let known = CommandError::new("app_database_error", "a raw message");
    assert_eq!(
        error_text(&known),
        crate::friendly_error::friendly_text("app_database_error").unwrap()
    );
    let plain = CommandError::new("github_repo_unset", "Set a repository.");
    assert_eq!(error_text(&plain), "Set a repository.");
    assert_eq!(error_text(&CommandError::new("some_code", "")), "some_code");
}

#[test]
fn the_journal_has_one_whole_line_per_command_whatever_the_thread() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("github-backup-calls.txt");
    let engine = Arc::new(FixtureGitHubBackup::new(Some(path.clone())));
    let threads: Vec<_> = (0..8)
        .map(|_| {
            let engine = engine.clone();
            std::thread::spawn(move || {
                for _ in 0..25 {
                    let _ = super::engine::GitHubBackupEngine::settings(engine.as_ref());
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    let text = std::fs::read_to_string(path).unwrap();
    assert_eq!(text.lines().count(), 200);
    assert!(text.lines().all(|line| line == "settings"), "{text}");
}

/// An engine whose sign-in stores its token after Cancel was pressed: GitHub
/// had given the token as the cancel came, so nothing could stop it any more.
struct LateToken {
    inner: Arc<FixtureGitHubBackup>,
    released: std::sync::Mutex<bool>,
    release: std::sync::Condvar,
}

impl LateToken {
    fn give_the_token(&self) {
        *self
            .released
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = true;
        self.release.notify_all();
    }
}

impl GitHubBackupEngine for LateToken {
    fn settings(&self) -> Result<BackupSettings, CommandError> {
        self.inner.settings()
    }
    fn set(&self, patch: &Patch) -> Result<BackupSettings, CommandError> {
        self.inner.set(patch)
    }
    fn connection(&self) -> Result<Connection, CommandError> {
        self.inner.connection()
    }
    fn activity(&self) -> Result<Option<GitHubSyncActivity>, CommandError> {
        self.inner.activity()
    }
    fn start_sign_in(&self) -> Result<SignIn, CommandError> {
        self.inner.start_sign_in()
    }
    fn finish_sign_in(&self, _sign_in: &SignIn) -> Result<BackupSettings, CommandError> {
        let mut released = self
            .released
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        while !*released {
            released = self
                .release
                .wait(released)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        drop(released);
        self.inner.set_account(Account::Connected);
        self.inner.settings()
    }
    fn cancel_sign_in(&self, sign_in: &SignIn) {
        self.inner.cancel_sign_in(sign_in);
    }
    fn disconnect(&self) -> Result<BackupSettings, CommandError> {
        self.inner.disconnect()
    }
    fn sync_now(&self) -> Result<scribe_core::github_backup::SyncReport, CommandError> {
        self.inner.sync_now()
    }
}

#[test]
fn a_token_stored_as_cancel_was_pressed_shows_as_connected() {
    let fixture = Arc::new(FixtureGitHubBackup::new(None));
    fixture.set_account(Account::Disconnected);
    let engine = Arc::new(LateToken {
        inner: fixture.clone(),
        released: std::sync::Mutex::new(false),
        release: std::sync::Condvar::new(),
    });
    let page = GitHubBackupController::new(engine.clone());
    page.start();
    page.wait_idle();
    assert!(!page.model().connected());
    page.connect();
    wait_for("the code", || page.model().sign_in.is_some());
    page.cancel_sign_in();
    assert!(!page.model().connected(), "the page says not connected");
    // GitHub's answer was already on its way: the token is stored.
    engine.give_the_token();
    wait_for("the token", || fixture.account() == Account::Connected);
    // The canceled sign-in's thread tells the page after that, and
    // `wait_idle` does not wait for a canceled sign-in.
    wait_for("the page to show it", || page.model().connected());
    page.wait_idle();
    let m = page.model();
    assert!(m.connected(), "the page shows the account that is stored");
    assert!(!m.busy && m.sign_in.is_none());
    assert_eq!(m.error, None);
}
