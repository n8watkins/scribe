//! What the GitHub backup page shows, decided as today's `SyncView
//! part="github"` (`app/src/views/Sync.tsx`) and `lib/syncActivity.ts`
//! decide it, with no toolkit in it: which cards show, what the readiness,
//! coverage and last-attempt lines say, when "Sync now" and the switches
//! wait, and how a settings change is saved (`updateSettings` in
//! `app/src/App.tsx`: shown at once, every control waits while it saves, the
//! stored settings come back, a refusal puts the control back and says why
//! on the page's error line).
//!
//! The GitHub work in progress (a sign-in, a disconnect, a backup) is not
//! kept here but in the window's [`super::Network`], which outlives the
//! page; the controller lays it over this model when it hands it out.

use chrono::{DateTime, FixedOffset, Local, TimeZone};
use scribe_core::error::CommandError;
use scribe_core::sync_history::{GitHubSyncActivity, SyncOutcome, SyncSource};

use super::engine::{BackupSettings, Connection, Patch};

/// Today's `commandErrorMessage` for these commands: the message, or the
/// code when there is none (none of its friendly texts is about GitHub).
pub fn error_text(error: &CommandError) -> String {
    if error.message.is_empty() {
        error.code.clone()
    } else {
        error.message.clone()
    }
}

/// `formatCount`: "1 item", "2 items".
pub fn count(n: u32, singular: &str) -> String {
    format!("{n} {singular}{}", if n == 1 { "" } else { "s" })
}

/// What "Sync now" says when it worked.
pub fn synced_text(items: u32, files: u32) -> String {
    format!(
        "Backed up {} into {}.",
        count(items, "item"),
        count(files, "file")
    )
}

/// What Cancel says while a sign-in waits.
pub const CANCELED: &str = "GitHub sign-in canceled.";

/// The Readiness line's state (`backupReadiness`), in the order today's
/// checks it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Readiness {
    /// "Ready to back up"
    Ready,
    /// "Set a valid repository"
    InvalidRepo,
    /// "Choose what to back up"
    NothingSelected,
    /// "Connect GitHub"
    NotConnected,
}

/// The repository field's rule (`repoValid`): "owner/name", each part of
/// letters, digits, `.`, `_` or `-`, after trimming.
pub fn repo_valid(repo: &str) -> bool {
    let ok = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    };
    match repo.trim().split_once('/') {
        Some((owner, name)) => ok(owner) && ok(name),
        None => false,
    }
}

/// `backupCoverage`.
pub fn coverage(settings: &BackupSettings) -> &'static str {
    match (settings.notes, settings.all_transcripts) {
        (true, true) => "Notes and dictations",
        (true, false) => "Notes only",
        (false, true) => "Dictations only",
        (false, false) => "Nothing selected",
    }
}

/// `formatActivity`, the date as `Intl.DateTimeFormat(undefined,
/// { dateStyle: "medium", timeStyle: "short" })` writes it in English:
/// "Dec 8, 2026, 2:38 PM", in `zone`.
pub fn activity_text<Z: TimeZone>(
    activity: Option<&GitHubSyncActivity>,
    repo: &str,
    zone: &Z,
) -> String
where
    Z::Offset: std::fmt::Display,
{
    let Some(activity) = activity.filter(|a| a.repo == repo) else {
        return "Not run for this repository".into();
    };
    let source = match activity.source {
        SyncSource::Automatic => "Automatic",
        SyncSource::Manual => "Manual",
    };
    let when = when(&activity.completed_at.with_timezone(zone));
    match activity.outcome {
        SyncOutcome::Error => format!("{source} backup failed {when}"),
        SyncOutcome::Success => format!(
            "{source}: {}, {} on {when}",
            count(activity.synced_items, "item"),
            count(activity.files_written, "file")
        ),
    }
}

fn when<Z: TimeZone>(at: &DateTime<Z>) -> String
where
    Z::Offset: std::fmt::Display,
{
    at.format("%b %-d, %Y, %-I:%M %p").to_string()
}

/// `syncActivityError`: the last attempt's error, for this repository only.
pub fn activity_error(activity: Option<&GitHubSyncActivity>, repo: &str) -> Option<String> {
    let activity = activity.filter(|a| a.repo == repo && a.outcome == SyncOutcome::Error)?;
    Some(
        activity
            .error_message
            .clone()
            .unwrap_or_else(|| "The last GitHub backup did not complete.".into()),
    )
}

/// A sign-in waiting for the user, as the page shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShownSignIn {
    pub user_code: String,
    pub verification_uri: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitHubBackupModel {
    pub settings: BackupSettings,
    /// `github_status`'s answer; `None` until it came (nothing is connected
    /// and nothing is unavailable then).
    pub connection: Option<Connection>,
    /// The last backup attempt, any repository (`github_sync_activity`).
    pub activity: Option<GitHubSyncActivity>,
    /// A sign-in, a disconnect or a backup is running (`busy`); laid over by
    /// the controller from the window's `Network`.
    pub busy: bool,
    /// The sign-in waiting for the user (`device`); laid over the same way.
    pub sign_in: Option<ShownSignIn>,
    /// The last GitHub action's result or error (`notice`, `error`).
    pub notice: Option<String>,
    pub error: Option<String>,
    /// A settings save is running (`savingSettings`).
    pub saving: bool,
    /// The last refused save (today's `saveError`, with Refresh).
    pub save_error: Option<String>,
    /// The zone times are shown in: the system's, or a fixed one (tests and
    /// pictures).
    pub zone: Option<FixedOffset>,
}

/// A settings save: the change and what to put back if it is refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Save {
    pub patch: Patch,
    pub before: BackupSettings,
}

impl GitHubBackupModel {
    /// A stored token (`status.connected`).
    pub fn connected(&self) -> bool {
        self.connection.as_ref().is_some_and(|c| c.connected)
    }

    /// This build cannot connect (`status.configured === false`).
    pub fn unconfigured(&self) -> bool {
        self.connection.as_ref().is_some_and(|c| !c.configured)
    }

    /// "What to back up" and "Backup status" show.
    pub fn shows_backup(&self) -> bool {
        self.connected() && !self.unconfigured()
    }

    pub fn repo_valid(&self) -> bool {
        repo_valid(&self.settings.repo)
    }

    pub fn backup_selected(&self) -> bool {
        self.settings.notes || self.settings.all_transcripts
    }

    pub fn sync_ready(&self) -> bool {
        self.connected() && self.repo_valid() && self.backup_selected()
    }

    /// "Sync now" can be pressed.
    pub fn can_sync(&self) -> bool {
        !self.busy && self.sync_ready()
    }

    /// The Readiness line (`backupReadiness`); its words are the page's
    /// (`github_backup.slint`).
    pub fn readiness(&self) -> Readiness {
        if self.sync_ready() {
            Readiness::Ready
        } else if !self.repo_valid() {
            Readiness::InvalidRepo
        } else if !self.backup_selected() {
            Readiness::NothingSelected
        } else {
            Readiness::NotConnected
        }
    }

    pub fn coverage(&self) -> &'static str {
        coverage(&self.settings)
    }

    /// The last attempt, if it was for the repository set now.
    pub fn current_activity(&self) -> Option<&GitHubSyncActivity> {
        self.activity
            .as_ref()
            .filter(|a| a.repo == self.settings.repo)
    }

    pub fn activity_failed(&self) -> bool {
        self.current_activity()
            .is_some_and(|a| a.outcome == SyncOutcome::Error)
    }

    /// The "Last backup attempt" line in the page's time zone.
    pub fn activity_text(&self) -> String {
        match &self.zone {
            Some(zone) => activity_text(self.activity.as_ref(), &self.settings.repo, zone),
            None => activity_text(self.activity.as_ref(), &self.settings.repo, &Local),
        }
    }

    pub fn activity_error(&self) -> Option<String> {
        activity_error(self.activity.as_ref(), &self.settings.repo)
    }

    /// The connected account's name (`githubAccountLogin || username`),
    /// empty when there is none; the page then says "Connected", as
    /// today's (`github_backup.slint`).
    pub fn account(&self) -> String {
        if !self.connected() {
            return String::new();
        }
        if !self.settings.login.is_empty() {
            return self.settings.login.clone();
        }
        match &self.connection {
            Some(c) => c.username.clone(),
            None => String::new(),
        }
    }

    /// The switches and the repository field wait (`savingSettings || busy`).
    pub fn controls_wait(&self) -> bool {
        self.saving || self.busy
    }

    /// The stored settings changed elsewhere, or were read. A save that is
    /// running wins: its answer comes next.
    pub fn follow(&mut self, settings: BackupSettings) {
        if !self.saving {
            self.settings = settings;
        }
    }

    /// The repository field lost the focus with `draft` in it (`RepoInput`'s
    /// blur and `onSave`): the save to run, or `None` when nothing changes.
    /// A new repository forgets the last attempt shown; an empty one also
    /// turns both backups off, or the save would be refused.
    pub fn repo_left(&mut self, draft: &str) -> Option<Save> {
        let trimmed = draft.trim();
        if trimmed == self.settings.repo {
            return None;
        }
        if trimmed != self.settings.repo.trim() {
            self.activity = None;
        }
        let wanted = if trimmed.is_empty() {
            vec![
                ("githubRepo", serde_json::Value::from("")),
                ("githubSyncEnabled", false.into()),
                ("githubSyncAllTranscripts", false.into()),
            ]
        } else {
            vec![("githubRepo", serde_json::Value::from(trimmed))]
        };
        self.change(Patch(wanted))
    }

    /// A backup switch was flipped.
    pub fn flip(&mut self, key: &'static str, on: bool) -> Option<Save> {
        self.change(Patch(vec![(key, on.into())]))
    }

    /// `persistSettings`: only what changes is sent; shown at once.
    fn change(&mut self, wanted: Patch) -> Option<Save> {
        if self.saving {
            return None;
        }
        let changed: Vec<(&'static str, serde_json::Value)> = wanted
            .0
            .into_iter()
            .filter(|(key, value)| field(&self.settings, key) != *value)
            .collect();
        if changed.is_empty() {
            return None;
        }
        let mut after = self.settings.clone();
        Patch(changed.clone()).apply(&mut after);
        let before = self.settings.clone();
        self.save_error = None;
        self.saving = true;
        self.settings = after;
        Some(Save {
            patch: Patch(changed),
            before,
        })
    }

    /// The save's answer: the stored settings, or the refusal.
    pub fn saved(&mut self, save: Save, answer: Result<BackupSettings, CommandError>) {
        self.saving = false;
        match answer {
            Ok(stored) => self.settings = stored,
            Err(error) => {
                self.settings = save.before;
                self.save_error = Some(error_text(&error));
            }
        }
    }

    /// A GitHub action starts: its old result and error go.
    pub fn action_started(&mut self) {
        self.notice = None;
        self.error = None;
    }
}

/// `settings[key]` as the patch would send it.
fn field(settings: &BackupSettings, key: &str) -> serde_json::Value {
    match key {
        "githubRepo" => settings.repo.clone().into(),
        "githubSyncEnabled" => settings.notes.into(),
        "githubSyncAllTranscripts" => settings.all_transcripts.into(),
        _ => serde_json::Value::Null,
    }
}
