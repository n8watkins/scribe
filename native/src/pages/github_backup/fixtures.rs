//! A fixture engine for the GitHub backup page's proofs and tests: settings,
//! a connection and a last backup attempt kept in memory, and a sign-in, a
//! disconnect and a backup that never reach GitHub or the system's
//! credential store. A proof run (`--frame-proof`) gets it instead of the
//! real engine; every command it hears is written, one per line, to its
//! journal (`github-backup-calls.txt` in the data folder), so a proof can
//! tell that a control reached the engine. Its account, repository and last
//! attempt are the ones today's fixture answers give (`mock-ipc.js`,
//! `gallery/web/github_backup-scenes.mjs`), so the two pages show the same
//! words. Its codes are invented and work nowhere.

use std::collections::HashMap;
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

use chrono::{DateTime, Utc};
use scribe_core::error::CommandError;
use scribe_core::github_backup::SyncReport;
use scribe_core::sync_history::{GitHubSyncActivity, SyncOutcome, SyncSource};

use super::engine::{BackupSettings, Connection, GitHubBackupEngine, Patch, SignIn};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub const LOGIN: &str = "n8watkins";
pub const REPO: &str = "n8watkins/scribe-notes";
/// The one-time code the fixture's sign-in shows (an invented one).
pub const USER_CODE: &str = "WDJB-MJHT";
pub const VERIFICATION_URI: &str = "https://github.com/login/device";
/// When the fixture's last automatic backup ran, and a manual one runs.
pub const LAST_BACKUP: &str = "2026-12-08T14:38:00Z";
pub const SYNCED_AT: &str = "2026-12-08T14:40:00Z";
/// What the fixture's failed automatic backup says (today's words for a
/// repository the app is not installed on).
pub const BACKUP_FAILED: &str =
    "GitHub returned 404 for n8watkins/scribe-notes. Install the Scribe Local Backup app on it.";

fn at(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .expect("a fixture time")
        .with_timezone(&Utc)
}

/// The connection the fixture reports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Account {
    /// Signed in as [`LOGIN`], backing up notes to [`REPO`].
    #[default]
    Connected,
    /// No token stored.
    Disconnected,
    /// A build with no GitHub App client: connecting cannot work.
    Unconfigured,
}

/// What the user does on GitHub's page while a sign-in waits.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Answer {
    Pending,
    Authorized,
    Denied(String),
    Canceled,
}

/// The sign-ins started, by device code, as the engine's registry keeps
/// them (`github_device_flows`): each its own answer, so a canceled one
/// never takes a later one's.
#[derive(Default)]
struct Flows {
    started: u64,
    answers: HashMap<String, Answer>,
}

pub struct FixtureGitHubBackup {
    settings: Mutex<BackupSettings>,
    account: Mutex<Account>,
    activity: Mutex<Option<GitHubSyncActivity>>,
    flows: Mutex<Flows>,
    answered: Condvar,
    /// "Sync now" waits while held.
    sync_held: Mutex<bool>,
    sync_released: Condvar,
    /// A save waits while held (it holds up the page's job thread).
    saves_held: Mutex<bool>,
    saves_released: Condvar,
    /// While `Some`, a cancel is recorded but its sign-in goes on waiting
    /// (as the engine's poll sleeps out its interval); the device codes
    /// whose cancel is held.
    cancels_held: Mutex<Option<Vec<String>>>,
    /// The next command fails with this message.
    fail_next: Mutex<Option<String>>,
    /// The next command whose journal line starts with this panics.
    panic_next: Mutex<Option<String>>,
    calls: Mutex<Vec<String>>,
    journal: Option<PathBuf>,
    /// Held while a journal line is written.
    journal_lock: Mutex<()>,
}

/// The settings of an account.
pub fn settings_of(account: Account) -> BackupSettings {
    match account {
        Account::Connected => BackupSettings {
            repo: REPO.into(),
            notes: true,
            all_transcripts: false,
            login: LOGIN.into(),
        },
        _ => BackupSettings::default(),
    }
}

/// The last attempt the fixture reports for a connected account: an
/// automatic backup of 5 items in 6 files.
pub fn last_backup() -> GitHubSyncActivity {
    GitHubSyncActivity {
        completed_at: at(LAST_BACKUP),
        outcome: SyncOutcome::Success,
        source: SyncSource::Automatic,
        repo: REPO.into(),
        synced_items: 5,
        files_written: 6,
        error_code: None,
        error_message: None,
    }
}

/// The same attempt, failed.
pub fn failed_backup() -> GitHubSyncActivity {
    GitHubSyncActivity {
        outcome: SyncOutcome::Error,
        synced_items: 0,
        files_written: 0,
        error_code: Some("github_backup_failed".into()),
        error_message: Some(BACKUP_FAILED.into()),
        ..last_backup()
    }
}

impl FixtureGitHubBackup {
    /// Connected, backing up notes, the last automatic backup done.
    pub fn new(journal: Option<PathBuf>) -> Self {
        Self {
            settings: Mutex::new(settings_of(Account::Connected)),
            account: Mutex::new(Account::Connected),
            activity: Mutex::new(Some(last_backup())),
            flows: Mutex::default(),
            answered: Condvar::new(),
            sync_held: Mutex::new(false),
            sync_released: Condvar::new(),
            saves_held: Mutex::new(false),
            saves_released: Condvar::new(),
            cancels_held: Mutex::new(None),
            fail_next: Mutex::new(None),
            panic_next: Mutex::new(None),
            calls: Mutex::new(Vec::new()),
            journal,
            journal_lock: Mutex::new(()),
        }
    }

    /// Sets the account, with its settings and last attempt (the next
    /// opening of the page shows them).
    pub fn set_account(&self, account: Account) {
        *lock(&self.account) = account;
        *lock(&self.settings) = settings_of(account);
        *lock(&self.activity) = (account == Account::Connected).then(last_backup);
    }

    pub fn set_settings(&self, settings: BackupSettings) {
        *lock(&self.settings) = settings;
    }

    pub fn set_activity(&self, activity: Option<GitHubSyncActivity>) {
        *lock(&self.activity) = activity;
    }

    pub fn stored(&self) -> BackupSettings {
        lock(&self.settings).clone()
    }

    pub fn account(&self) -> Account {
        *lock(&self.account)
    }

    /// The user authorizes on GitHub's page: every sign-in still waiting.
    pub fn authorize(&self) {
        self.answer_waiting(Answer::Authorized);
    }

    /// The user denies on GitHub's page.
    pub fn deny(&self, message: &str) {
        self.answer_waiting(Answer::Denied(message.into()));
    }

    fn answer_waiting(&self, given: Answer) {
        for answer in lock(&self.flows).answers.values_mut() {
            if *answer == Answer::Pending {
                *answer = given.clone();
            }
        }
        self.answered.notify_all();
    }

    /// While true, "Sync now" waits before it answers.
    pub fn hold_sync(&self, on: bool) {
        *lock(&self.sync_held) = on;
        self.sync_released.notify_all();
    }

    /// While true, a save waits before it is stored.
    pub fn hold_saves(&self, on: bool) {
        *lock(&self.saves_held) = on;
        self.saves_released.notify_all();
    }

    /// While on, a cancel is recorded but the canceled sign-in keeps
    /// waiting; turned off, the held cancels take effect.
    pub fn hold_cancels(&self, on: bool) {
        let held = {
            let mut held = lock(&self.cancels_held);
            if on {
                held.get_or_insert_with(Vec::new);
                return;
            }
            held.take().unwrap_or_default()
        };
        for device_code in held {
            self.cancel(&device_code);
        }
    }

    fn cancel(&self, device_code: &str) {
        if let Some(answer) = lock(&self.flows).answers.get_mut(device_code) {
            *answer = Answer::Canceled;
        }
        self.answered.notify_all();
    }

    /// The next command fails with `message`.
    pub fn fail_next(&self, message: &str) {
        *lock(&self.fail_next) = Some(message.to_string());
    }

    /// The next command whose journal line starts with `call` panics (a bug
    /// in the engine), to show the page contains it.
    pub fn panic_next(&self, call: &str) {
        *lock(&self.panic_next) = Some(call.to_string());
    }

    pub fn calls(&self) -> Vec<String> {
        lock(&self.calls).clone()
    }

    fn record(&self, call: String) -> Result<(), CommandError> {
        log::info!("Fixture GitHub backup engine: {call}");
        if let Some(path) = &self.journal {
            // The lock is held while a line is written, and a line is one
            // `write_all`: lines from the page's threads never mix.
            let _writing = lock(&self.journal_lock);
            let line = format!("{call}\n");
            let written = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .and_then(|mut file| file.write_all(line.as_bytes()));
            if let Err(error) = written {
                log::warn!(
                    "The fixture GitHub backup engine could not write {}: {error}",
                    path.display()
                );
            }
        }
        lock(&self.calls).push(call.clone());
        let panics = {
            let mut next = lock(&self.panic_next);
            match next.take() {
                Some(failing) if call.starts_with(failing.as_str()) => true,
                other => {
                    *next = other;
                    false
                }
            }
        };
        assert!(!panics, "the fixture GitHub backup engine panics on {call}");
        match lock(&self.fail_next).take() {
            Some(message) => Err(CommandError::new("fixture_failure", message)),
            None => Ok(()),
        }
    }
}

impl GitHubBackupEngine for FixtureGitHubBackup {
    fn settings(&self) -> Result<BackupSettings, CommandError> {
        self.record("settings".into())?;
        Ok(self.stored())
    }

    fn set(&self, patch: &Patch) -> Result<BackupSettings, CommandError> {
        let mut held = lock(&self.saves_held);
        while *held {
            held = self
                .saves_released
                .wait(held)
                .unwrap_or_else(PoisonError::into_inner);
        }
        drop(held);
        // Held across the record and the change: a save heard is a save
        // stored for whoever reads the settings next.
        let mut settings = lock(&self.settings);
        self.record(format!("set {}", patch.describe()))?;
        patch.apply(&mut settings);
        Ok(settings.clone())
    }

    fn connection(&self) -> Result<Connection, CommandError> {
        self.record("status".into())?;
        let account = self.account();
        Ok(Connection {
            configured: account != Account::Unconfigured,
            connected: account == Account::Connected,
            username: if account == Account::Connected {
                LOGIN.into()
            } else {
                String::new()
            },
        })
    }

    fn activity(&self) -> Result<Option<GitHubSyncActivity>, CommandError> {
        self.record("activity".into())?;
        Ok(lock(&self.activity).clone())
    }

    fn start_sign_in(&self) -> Result<SignIn, CommandError> {
        self.record("start-sign-in".into())?;
        let mut flows = lock(&self.flows);
        flows.started += 1;
        let device_code = format!("invented-device-code-{}", flows.started);
        flows.answers.insert(device_code.clone(), Answer::Pending);
        Ok(SignIn {
            user_code: USER_CODE.into(),
            verification_uri: VERIFICATION_URI.into(),
            device_code,
            interval: 5,
        })
    }

    /// Waits for the user's answer to this sign-in, then stores the token
    /// only if it was not canceled first, as the engine does
    /// (`ensure_attempt_active` before `store_credential`).
    fn finish_sign_in(&self, sign_in: &SignIn) -> Result<BackupSettings, CommandError> {
        self.record("finish-sign-in".into())?;
        let mut flows = lock(&self.flows);
        while flows.answers.get(&sign_in.device_code) == Some(&Answer::Pending) {
            flows = self
                .answered
                .wait(flows)
                .unwrap_or_else(PoisonError::into_inner);
        }
        let given = flows.answers.remove(&sign_in.device_code);
        drop(flows);
        match given {
            Some(Answer::Authorized) => {
                *lock(&self.account) = Account::Connected;
                let mut settings = lock(&self.settings);
                settings.login = LOGIN.into();
                Ok(settings.clone())
            }
            Some(Answer::Denied(message)) => Err(CommandError::new("github_auth_failed", message)),
            Some(Answer::Canceled | Answer::Pending) => Err(CommandError::new(
                "github_auth_cancelled",
                "GitHub sign-in was canceled.",
            )),
            None => Err(CommandError::new(
                "github_auth_cancelled",
                "This GitHub sign-in attempt is no longer active.",
            )),
        }
    }

    /// Cancels this sign-in: an answer not yet taken is dropped, so a later
    /// authorize stores nothing.
    fn cancel_sign_in(&self, sign_in: &SignIn) {
        let _ = self.record("cancel-sign-in".into());
        if let Some(held) = lock(&self.cancels_held).as_mut() {
            held.push(sign_in.device_code.clone());
            return;
        }
        self.cancel(&sign_in.device_code);
    }

    fn disconnect(&self) -> Result<BackupSettings, CommandError> {
        self.record("disconnect".into())?;
        *lock(&self.account) = Account::Disconnected;
        *lock(&self.activity) = None;
        let mut settings = lock(&self.settings);
        *settings = BackupSettings::default();
        Ok(settings.clone())
    }

    fn sync_now(&self) -> Result<SyncReport, CommandError> {
        let recorded = self.record("sync-now".into());
        let mut held = lock(&self.sync_held);
        while *held {
            held = self
                .sync_released
                .wait(held)
                .unwrap_or_else(PoisonError::into_inner);
        }
        drop(held);
        let stored = self.stored();
        if !stored.notes && !stored.all_transcripts {
            // Turned off while it was held, as the engine says it.
            return Ok(SyncReport {
                stopped: true,
                ..SyncReport::default()
            });
        }
        let repo = stored.repo;
        let (activity, result) = match recorded {
            Ok(()) => (
                GitHubSyncActivity {
                    completed_at: at(SYNCED_AT),
                    source: SyncSource::Manual,
                    repo,
                    ..last_backup()
                },
                Ok(SyncReport {
                    synced_notes: 5,
                    files_written: 6,
                    ..SyncReport::default()
                }),
            ),
            Err(error) => (
                GitHubSyncActivity {
                    completed_at: at(SYNCED_AT),
                    source: SyncSource::Manual,
                    repo,
                    error_message: Some(error.message.clone()),
                    ..failed_backup()
                },
                Err(error),
            ),
        };
        *lock(&self.activity) = Some(activity);
        result
    }
}
