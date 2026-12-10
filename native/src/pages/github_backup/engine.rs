//! What the GitHub backup page asks of the engine: the stored settings and
//! `patch_settings` (the repository and the two backup switches, through
//! `actions.updateSettings` in `app/src/App.tsx`), and today's seven GitHub
//! commands (`app/src-tauri/src/commands/sync.rs`). [`CoreGitHubBackup`] is
//! the real engine: each answer is the same `scribe_core` function today's
//! command calls (`github_oauth::status`, `start_device_flow`,
//! `finish_device_flow`, `cancel_device_flow`, `disconnect`,
//! `note_sync::sync_now`), so both pages sign in, back up and sign out with
//! one piece of code. A proof run gets the fixture engine
//! (`fixtures::FixtureGitHubBackup`) and the tests their own: neither reaches
//! GitHub or the system's credential store.
//!
//! No token passes through the page: the engine keeps it in the system's
//! credential store, under the app's identifier, as today's does. The page
//! holds only the sign-in's one-time code, its address and the device code
//! that cancels it, and only while the sign-in runs.

use scribe_core::{
    core::Core,
    error::CommandError,
    github_backup::SyncReport,
    github_oauth::{self, GithubDeviceStart},
    note_sync,
    settings::AppSettings,
    sync_history::GitHubSyncActivity,
};

/// The settings the page shows and changes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BackupSettings {
    /// "owner/name", as stored (empty when unset).
    pub repo: String,
    /// "Back up notes".
    pub notes: bool,
    /// "Back up all transcripts".
    pub all_transcripts: bool,
    /// The connected account's login, for display.
    pub login: String,
}

impl BackupSettings {
    pub fn from_settings(settings: &AppSettings) -> Self {
        Self {
            repo: settings.github_repo.clone(),
            notes: settings.github_sync_enabled,
            all_transcripts: settings.github_sync_all_transcripts,
            login: settings.github_account_login.clone(),
        }
    }
}

/// What `github_status` says: whether this build can connect, whether a
/// token is stored, and the login it was stored for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Connection {
    pub configured: bool,
    pub connected: bool,
    pub username: String,
}

/// A sign-in waiting for the user: what the page shows, and the device code
/// that finishes or cancels it (never shown, never logged).
#[derive(Clone, PartialEq, Eq)]
pub struct SignIn {
    pub user_code: String,
    pub verification_uri: String,
    pub device_code: String,
    pub interval: u64,
}

impl std::fmt::Debug for SignIn {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SignIn")
            .field("user_code", &self.user_code)
            .field("verification_uri", &self.verification_uri)
            .field("device_code", &"[not shown]")
            .finish()
    }
}

impl From<GithubDeviceStart> for SignIn {
    fn from(start: GithubDeviceStart) -> Self {
        Self {
            user_code: start.user_code,
            verification_uri: start.verification_uri,
            device_code: start.device_code,
            interval: start.interval_secs,
        }
    }
}

/// One settings change, as the page sends it: the fields that change, by
/// their camelCase names, as the frontend patches them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Patch(pub Vec<(&'static str, serde_json::Value)>);

impl Patch {
    pub fn apply(&self, settings: &mut BackupSettings) {
        for (key, value) in &self.0 {
            match *key {
                "githubRepo" => settings.repo = value.as_str().unwrap_or_default().to_string(),
                "githubSyncEnabled" => settings.notes = value.as_bool().unwrap_or_default(),
                "githubSyncAllTranscripts" => {
                    settings.all_transcripts = value.as_bool().unwrap_or_default()
                }
                _ => {}
            }
        }
    }

    /// `key=value key=value`, as a journal writes it.
    pub fn describe(&self) -> String {
        self.0
            .iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// The engine's commands behind the page. Every call blocks; the page runs
/// the settings and the reads on its job thread and the GitHub work on a
/// thread of its own (`GitHubBackupController`).
pub trait GitHubBackupEngine: Send + Sync + 'static {
    /// `get_settings`.
    fn settings(&self) -> Result<BackupSettings, CommandError>;
    /// `patch_settings`: the stored settings after it.
    fn set(&self, patch: &Patch) -> Result<BackupSettings, CommandError>;
    /// `github_status`.
    fn connection(&self) -> Result<Connection, CommandError>;
    /// `github_sync_activity`: the last backup attempt, any repository.
    fn activity(&self) -> Result<Option<GitHubSyncActivity>, CommandError>;
    /// `github_device_start`: the code to show; opens GitHub's page.
    fn start_sign_in(&self) -> Result<SignIn, CommandError>;
    /// `github_device_poll`: waits for the user, stores the token, and
    /// returns the stored settings (with the login).
    fn finish_sign_in(&self, sign_in: &SignIn) -> Result<BackupSettings, CommandError>;
    /// `github_device_cancel`.
    fn cancel_sign_in(&self, sign_in: &SignIn);
    /// `github_disconnect`: the stored settings after it.
    fn disconnect(&self) -> Result<BackupSettings, CommandError>;
    /// `github_sync_now`.
    fn sync_now(&self) -> Result<SyncReport, CommandError>;
}

/// The real engine's answers: today's commands' own functions.
pub struct CoreGitHubBackup(pub Core);

impl GitHubBackupEngine for CoreGitHubBackup {
    fn settings(&self) -> Result<BackupSettings, CommandError> {
        let settings = self.0.backend().db()?.get_settings()?;
        Ok(BackupSettings::from_settings(&settings))
    }

    fn set(&self, patch: &Patch) -> Result<BackupSettings, CommandError> {
        let map: serde_json::Map<String, serde_json::Value> = patch
            .0
            .iter()
            .map(|(key, value)| (key.to_string(), value.clone()))
            .collect();
        let stored = scribe_core::settings_store::patch_settings_now(&self.0, &map)?;
        Ok(BackupSettings::from_settings(&stored))
    }

    fn connection(&self) -> Result<Connection, CommandError> {
        let status = github_oauth::status(&self.0)?;
        Ok(Connection {
            configured: status.configured,
            connected: status.connected,
            username: status.username,
        })
    }

    fn activity(&self) -> Result<Option<GitHubSyncActivity>, CommandError> {
        self.0.backend().db()?.get_github_sync_activity()
    }

    fn start_sign_in(&self) -> Result<SignIn, CommandError> {
        github_oauth::start_device_flow(&self.0).map(SignIn::from)
    }

    fn finish_sign_in(&self, sign_in: &SignIn) -> Result<BackupSettings, CommandError> {
        let settings =
            github_oauth::finish_device_flow(&self.0, &sign_in.device_code, sign_in.interval)?;
        Ok(BackupSettings::from_settings(&settings))
    }

    fn cancel_sign_in(&self, sign_in: &SignIn) {
        github_oauth::cancel_device_flow(&self.0, &sign_in.device_code);
    }

    fn disconnect(&self) -> Result<BackupSettings, CommandError> {
        let settings = github_oauth::disconnect(&self.0)?;
        Ok(BackupSettings::from_settings(&settings))
    }

    fn sync_now(&self) -> Result<SyncReport, CommandError> {
        note_sync::sync_now(&self.0)
    }
}
