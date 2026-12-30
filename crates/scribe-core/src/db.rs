use std::collections::HashMap;
use std::path::Path;

use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};

use crate::{
    day_file::Removed,
    device_notes::{can_be_a_note_again, hide_device_notes, mark_note_deleted, Hide},
    error::CommandError,
    github_backup::{Zone, ZonesSeen},
    hotkey_uses::{HotkeyUse, HotkeyUseCount, HotkeyUses},
    import::ImportReport,
    local_day::{created_at_bound, today_bounds},
    models::{ModelRecord, ModelStatus},
    settings::{AppSettings, AudioRetention, RetentionWindows},
    stats::BasicStats,
    sync_history::{GitHubSyncActivity, SyncOutcome},
    text_replace::TextReplacement,
    transcript::{
        metadata_for_text, new_id, newer, Transcript, TranscriptSearchResult, TranscriptSort,
    },
};

const INITIAL_MIGRATION: &str = include_str!("../migrations/001_initial.sql");
const AUDIO_CLIPS_MIGRATION: &str = include_str!("../migrations/002_audio_clips.sql");
const NOTES_MIGRATION: &str = include_str!("../migrations/003_notes.sql");
const NOTE_ANALYSIS_MIGRATION: &str = include_str!("../migrations/004_note_analysis.sql");
const RECORDING_TIMES_MIGRATION: &str = include_str!("../migrations/005_recording_times.sql");
const ASSISTANTS_MIGRATION: &str = include_str!("../migrations/006_assistants.sql");
const DEVICE_NOTES_MIGRATION: &str = include_str!("../migrations/007_device_notes.sql");
const SETTINGS_KEY: &str = "app_settings";
/// Where a corrupt `app_settings` value is preserved before self-healing to
/// defaults. Fixed (not timestamped) so it can never accumulate without bound.
const CORRUPT_SETTINGS_KEY: &str = "app_settings_corrupt";
const LAST_TRANSCRIPT_ID_KEY: &str = "last_transcript_id";
const LAST_TRANSCRIPT_BUFFER_KEY: &str = "last_transcript_buffer";
const GITHUB_SYNC_ACTIVITY_KEY: &str = "github_sync_activity";
/// The last backup that worked, in the same form.
const GITHUB_LAST_SUCCESS_KEY: &str = "github_last_successful_sync";
/// When hotkey uses began to be counted (RFC 3339), written by migration 5.
const HOTKEY_USES_SINCE_KEY: &str = "hotkey_uses_since";
/// How long a read or a write waits for another program that holds the
/// database.
const BUSY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
/// The same for the count of a hotkey.
const COUNT_BUSY_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(250);
/// The entries deleted or edited here that the next sync takes out of the
/// GitHub backup (`day_file::Removed`), as JSON. No text, only hashes.
const GITHUB_REMOVED_KEY: &str = "github_removed_entries";
/// The most entries [`GITHUB_REMOVED_KEY`] holds, for all repositories: past
/// it the oldest go, should a backup that was set up once never sync again.
const GITHUB_REMOVED_LIMIT: usize = 10_000;
/// The repositories this computer was connected to for its backup, the last
/// one last, as JSON. It stays when GitHub is disconnected, and is not there
/// for someone who never used the backup.
const GITHUB_REPOS_KEY: &str = "github_backup_repos";
/// The time zones it backed up in, the last one last, as JSON.
const GITHUB_ZONES_KEY: &str = "github_backup_zones";
/// The most of either that is remembered.
const GITHUB_PLACES_LIMIT: usize = 8;
/// The replacements this computer last put in the GitHub backup, with their
/// repository, as JSON (`note_sync`).
const GITHUB_REPLACEMENTS_KEY: &str = "github_replacements_uploaded";
/// The app version whose "What's new" card was last dismissed (or skipped on
/// a fresh install). Its own key, so whole-settings saves never overwrite it.
const WHATS_NEW_SEEN_KEY: &str = "whats_new_seen_version";
/// The app version in which the macOS and Linux "Scribe is paused" notice was
/// closed (the Tauri app on those systems only). Its own key, like
/// [`WHATS_NEW_SEEN_KEY`].
const PLATFORM_PAUSED_SEEN_KEY: &str = "platform_paused_notice_seen_version";
/// When this database file was made (RFC 3339), written only as a new one is
/// made ([`Database::created_at`]).
const DATABASE_CREATED_KEY: &str = "database_created_at";
/// The settings' names for the two windows.
const HISTORY_WINDOW: &str = "historyRetentionDays";
const NOTES_WINDOW: &str = "notesRetentionDays";
/// And for the two timers of their audio.
const AUDIO_WINDOWS: [&str; 2] = ["historyAudioRetentionDays", "notesAudioRetentionDays"];

/// What a window of some days would delete, or what of a backup it does not
/// hold.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PastWindow {
    /// The dictations (or notes) older than the window.
    pub entries: u32,
    /// The recordings that go with it.
    pub recordings: u32,
}

/// What a restore does with entries older than "Keep dictations for" or
/// "Keep notes for", which the next dictation would delete again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OlderEntries {
    /// A window that restored entries do not fit is set to Forever.
    KeepForever,
    /// The windows stay. Only for a caller that told the person.
    FollowWindow,
}

pub struct Database {
    /// The assistants' tables are read and written in `crate::assistants`.
    pub(crate) conn: Connection,
    /// The folder the database file is in, which holds the backup from
    /// before the native switch (`before_native`); `None` in memory.
    data_dir: Option<std::path::PathBuf>,
}

impl Database {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, CommandError> {
        let path = path.as_ref();
        let conn = Connection::open(path).map_err(CommandError::database)?;
        // Before the schema is made: a file with no tables is a new one.
        let new: bool = conn
            .query_row("SELECT COUNT(*) = 0 FROM sqlite_master", [], |row| {
                row.get(0)
            })
            .map_err(CommandError::database)?;
        apply_migrations(&conn)?;
        let database = Self {
            conn,
            // A bare name (`:memory:` among them) names no folder.
            data_dir: path
                .parent()
                .filter(|folder| !folder.as_os_str().is_empty())
                .map(Path::to_path_buf),
        };
        if new {
            database.upsert_setting(DATABASE_CREATED_KEY, &Utc::now().to_rfc3339())?;
        }
        Ok(database)
    }

    /// When this database was made, for one made by a version that records
    /// it; `None` for an older one. What is in the data folder from before
    /// then belonged to another database (a damaged one moved away), so this
    /// one not knowing it says nothing.
    pub fn created_at(&self) -> Result<Option<DateTime<Utc>>, CommandError> {
        Ok(self
            .get_setting_value(DATABASE_CREATED_KEY)?
            .and_then(|date| DateTime::parse_from_rfc3339(&date).ok())
            .map(|date| date.with_timezone(&Utc)))
    }

    #[cfg(test)]
    pub fn in_memory() -> Result<Self, CommandError> {
        let conn = Connection::open_in_memory().map_err(CommandError::database)?;
        apply_migrations(&conn)?;
        Ok(Self {
            conn,
            data_dir: None,
        })
    }

    /// Dictated text left the history: the backup from before the native
    /// switch holds it too, so it goes as a whole (`before_native`).
    fn history_text_removed(&self) {
        if let Some(data_dir) = &self.data_dir {
            crate::before_native::remove_after_history_change(data_dir);
        }
    }

    /// Rows left the history (deleted, edited, replaced by a restore, or
    /// trimmed by a window): the backup from before the native switch loses
    /// them too, row by row. One file check when there is no backup.
    pub(crate) fn history_rows_removed(&self, rows: crate::before_native::Rows) {
        if let Some(data_dir) = &self.data_dir {
            crate::before_native::remove_rows(data_dir, &rows);
        }
    }

    /// [`Self::history_rows_removed`] for a window's trim, which runs on a
    /// dictation's save: the backup's edit runs on a thread of its own.
    fn history_rows_trimmed(&self, rows: crate::before_native::Rows) {
        if let Some(data_dir) = &self.data_dir {
            crate::before_native::remove_rows_in_background(data_dir, rows);
        }
    }

    pub fn get_settings(&self) -> Result<AppSettings, CommandError> {
        let value: Option<String> = self
            .conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                [SETTINGS_KEY],
                |row| row.get(0),
            )
            .optional()
            .map_err(CommandError::database)?;

        match value {
            Some(value) => match read_settings(&value) {
                Ok(settings) => Ok(settings),
                Err(error) => {
                    // A corrupt or partly unreadable settings value must never
                    // make the app unlaunchable, and one bad field (say an enum
                    // value from a newer build) must not cost the user every
                    // other choice. Keep each field that still reads and holds,
                    // fall back to the default only for the ones that don't
                    // (for the two windows: to keeping everything), back up the
                    // raw value for diagnosis (in the database only: it holds
                    // the user's words, prompts and addresses, and the log is
                    // pasted into bug reports), and persist the repaired
                    // settings so later launches are clean.
                    let (settings, dropped) = lenient_settings(&value);
                    log::error!(
                        "Stored settings could not be read as a whole: {}. Reset {} to defaults (a window that was lost: to Forever), kept the rest, and kept the old value in the database.",
                        error,
                        if dropped.is_empty() {
                            "everything".to_string()
                        } else {
                            dropped.join(", ")
                        }
                    );
                    // A single fixed key (overwritten, not timestamped): if
                    // save_settings below keeps failing across launches, for
                    // example an unwritable DB, this can never accumulate
                    // unbounded backup rows. The row's updated_at records when
                    // it was captured.
                    if let Err(backup_error) = self.upsert_setting(CORRUPT_SETTINGS_KEY, &value) {
                        log::warn!(
                            "Could not back up corrupt settings: {}",
                            backup_error.message
                        );
                    }
                    self.save_settings(&settings)?;
                    Ok(settings)
                }
            },
            None => {
                let mut settings = AppSettings::default();
                // The default windows are for a new install. Entries with no
                // settings mean the settings were lost, and with them what
                // the person chose: nothing is deleted by age then.
                let entries: bool = self
                    .conn
                    .query_row("SELECT EXISTS (SELECT 1 FROM transcripts)", [], |row| {
                        row.get(0)
                    })
                    .map_err(CommandError::database)?;
                if entries {
                    log::warn!("The settings are gone but the history is not; keeping all of it");
                    settings = defaults_that_keep_everything();
                }
                self.save_settings(&settings)?;
                Ok(settings)
            }
        }
    }

    /// From now on every History or note row save fails as a full disk
    /// would; settings (and so the Last Transcript Buffer) still save.
    #[cfg(test)]
    pub(crate) fn fail_transcript_saves(&self) {
        self.conn
            .execute_batch(
                "CREATE TEMP TRIGGER fail_transcript_insert BEFORE INSERT ON transcripts
                 BEGIN SELECT RAISE(ABORT, 'transcript saves fail in this test'); END;",
            )
            .unwrap();
    }

    /// From now on every settings save fails as a full disk would (tests of
    /// the callers' rollback). Reads still work.
    #[cfg(test)]
    pub(crate) fn fail_settings_saves(&self) {
        self.conn
            .execute_batch(
                "CREATE TEMP TRIGGER fail_settings_insert BEFORE INSERT ON settings
                 BEGIN SELECT RAISE(ABORT, 'settings saves fail in this test'); END;
                 CREATE TEMP TRIGGER fail_settings_update BEFORE UPDATE ON settings
                 BEGIN SELECT RAISE(ABORT, 'settings saves fail in this test'); END;",
            )
            .unwrap();
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<(), CommandError> {
        settings
            .validate()
            .map_err(CommandError::invalid_settings)?;

        self.upsert_setting(SETTINGS_KEY, &serde_json::to_string(settings)?)?;
        Ok(())
    }

    /// Saves which shortcuts Paste last audio and Paste last note were given
    /// ([`crate::hotkeys::give_new_keys`]) and leaves the rest of the stored
    /// settings as they are, also what only another version of Scribe knows:
    /// a start alone never takes that away.
    pub fn save_given_keys(&self, settings: &AppSettings) -> Result<(), CommandError> {
        let stored = self.get_setting_value(SETTINGS_KEY)?;
        let mut stored: serde_json::Value = match &stored {
            Some(stored) => serde_json::from_str(stored)?,
            None => return self.save_settings(settings),
        };
        let Some(hotkeys) = stored
            .get_mut("hotkeys")
            .and_then(serde_json::Value::as_object_mut)
        else {
            return self.save_settings(settings);
        };
        let given = &settings.hotkeys;
        hotkeys.insert(
            "pasteLastAudio".into(),
            given.paste_last_audio.clone().into(),
        );
        hotkeys.insert("pasteLastNote".into(), given.paste_last_note.clone().into());
        self.upsert_setting(SETTINGS_KEY, &stored.to_string())
    }

    pub fn save_settings_and_clear_github_activity(
        &mut self,
        settings: &AppSettings,
    ) -> Result<(), CommandError> {
        settings
            .validate()
            .map_err(CommandError::invalid_settings)?;
        let transaction = self.conn.transaction().map_err(CommandError::database)?;
        transaction
            .execute(
                "INSERT INTO settings (key, value, updated_at)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET
                    value = excluded.value,
                    updated_at = excluded.updated_at",
                params![
                    SETTINGS_KEY,
                    serde_json::to_string(settings)?,
                    Utc::now().to_rfc3339()
                ],
            )
            .map_err(CommandError::database)?;
        transaction
            .execute(
                "DELETE FROM settings WHERE key IN (?1, ?2)",
                [GITHUB_SYNC_ACTIVITY_KEY, GITHUB_LAST_SUCCESS_KEY],
            )
            .map_err(CommandError::database)?;
        transaction.commit().map_err(CommandError::database)
    }

    pub fn get_github_sync_activity(&self) -> Result<Option<GitHubSyncActivity>, CommandError> {
        self.sync_activity_under(GITHUB_SYNC_ACTIVITY_KEY)
    }

    fn sync_activity_under(&self, key: &str) -> Result<Option<GitHubSyncActivity>, CommandError> {
        let Some(value) = self.get_setting_value(key)? else {
            return Ok(None);
        };
        match serde_json::from_str(&value) {
            Ok(activity) => Ok(Some(activity)),
            Err(error) => {
                log::warn!(
                    "Ignoring the corrupt GitHub sync activity: {}",
                    CommandError::json_problem(&error)
                );
                Ok(None)
            }
        }
    }

    pub fn save_github_sync_activity(
        &self,
        activity: &GitHubSyncActivity,
    ) -> Result<(), CommandError> {
        let value = serde_json::to_string(activity)?;
        if activity.outcome == SyncOutcome::Success {
            self.upsert_setting(GITHUB_LAST_SUCCESS_KEY, &value)?;
        }
        self.upsert_setting(GITHUB_SYNC_ACTIVITY_KEY, &value)
    }

    /// The last GitHub backup that worked, which stays known when later ones
    /// fail. None until one works with this version.
    pub fn get_last_successful_github_sync(
        &self,
    ) -> Result<Option<GitHubSyncActivity>, CommandError> {
        self.sync_activity_under(GITHUB_LAST_SUCCESS_KEY)
    }

    /// Adds one use of `action` on `day`, the PC's local date. Gives up soon
    /// when another program holds the database: whoever needs it next here
    /// waits for this too, and a count is not worth that.
    pub fn count_hotkey_use(&self, day: NaiveDate, action: HotkeyUse) -> Result<(), CommandError> {
        // The caller has the database to itself, so no one else runs with
        // the short limit.
        self.conn
            .busy_timeout(COUNT_BUSY_TIMEOUT)
            .map_err(CommandError::database)?;
        let counted = self.conn.execute(
            "INSERT INTO hotkey_uses (date, action, uses) VALUES (?1, ?2, 1)
             ON CONFLICT(date, action) DO UPDATE SET uses = uses + 1",
            params![day.to_string(), enum_to_json_string(&action)],
        );
        self.conn
            .busy_timeout(BUSY_TIMEOUT)
            .map_err(CommandError::database)?;
        counted.map_err(CommandError::database)?;
        Ok(())
    }

    /// How often each hotkey was used per day, from `from` on, oldest first.
    pub fn hotkey_uses(&self, from: NaiveDate) -> Result<HotkeyUses, CommandError> {
        let mut statement = self
            .conn
            .prepare(
                "SELECT date, action, uses FROM hotkey_uses
                 WHERE date >= ?1 ORDER BY date, action",
            )
            .map_err(CommandError::database)?;
        let days = statement
            .query_map([from.to_string()], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .map_err(CommandError::database)?
            .collect::<Result<Vec<(String, String, u32)>, _>>()
            .map_err(CommandError::database)?
            .into_iter()
            .filter_map(|(date, action, uses)| {
                Some(HotkeyUseCount {
                    date: date.parse().ok()?,
                    action: optional_enum_from_json(Some(action))?,
                    uses,
                })
            })
            .collect();
        Ok(HotkeyUses {
            counted_since: optional_date(self.get_setting_value(HOTKEY_USES_SINCE_KEY)?),
            days,
        })
    }

    pub fn clear_github_sync_activity(&self) -> Result<(), CommandError> {
        self.conn
            .execute(
                "DELETE FROM settings WHERE key IN (?1, ?2)",
                [GITHUB_SYNC_ACTIVITY_KEY, GITHUB_LAST_SUCCESS_KEY],
            )
            .map_err(CommandError::database)?;
        Ok(())
    }

    /// A list stored as JSON under `key`; an empty one when it cannot be read.
    fn stored_list<T: serde::de::DeserializeOwned>(
        &self,
        key: &str,
    ) -> Result<Option<Vec<T>>, CommandError> {
        let value = self.get_setting_value(key)?;
        Ok(value.map(|value| serde_json::from_str(&value).unwrap_or_default()))
    }

    /// The entries deleted or edited here since they were last taken out of
    /// the GitHub backup.
    pub fn github_removed(&self) -> Result<Vec<Removed>, CommandError> {
        Ok(self.stored_list(GITHUB_REMOVED_KEY)?.unwrap_or_default())
    }

    /// Those of them still to be taken out of `repo`.
    pub fn github_removed_from(&self, repo: &str) -> Result<Vec<Removed>, CommandError> {
        let mut removed = self.github_removed()?;
        removed.retain(|entry| entry.repos.is_empty() || is_among(&entry.repos, repo));
        Ok(removed)
    }

    /// `done` are known not to be in `repo` any more, but for the files of
    /// the days in `days_left`. What was removed since, and what is still in
    /// another repository, stays to do.
    pub fn forget_github_removed(
        &self,
        repo: &str,
        done: &[Removed],
        days_left: &[String],
    ) -> Result<(), CommandError> {
        if done.is_empty() {
            return Ok(());
        }
        let mut counts: HashMap<&Removed, usize> = HashMap::new();
        for entry in done {
            *counts.entry(entry).or_default() += 1;
        }
        let known = self.github_repos()?;
        let mut left = Vec::new();
        for mut entry in self.github_removed()? {
            match counts.get_mut(&entry) {
                Some(count) if *count > 0 => *count -= 1,
                _ => {
                    left.push(entry);
                    continue;
                }
            }
            // Only the files not reached are looked in again: in one that was,
            // the same words at another place would be another entry.
            let unreached = |day: &str| days_left.iter().any(|left| left == day);
            if let Some(mut rest) = entry.only_on(unreached) {
                rest.repos = vec![repo.to_string()];
                left.push(rest);
            }
            if entry.repos.is_empty() {
                entry.repos.clone_from(&known);
            }
            entry.repos.retain(|other| !same_repo(other, repo));
            if !entry.repos.is_empty() {
                left.push(entry);
            }
        }
        self.upsert_setting(GITHUB_REMOVED_KEY, &serde_json::to_string(&left)?)
    }

    /// The repositories this computer was ever connected to, as far as it
    /// knows. Before it kept the list, the one its replacements went to.
    fn github_repos(&self) -> Result<Vec<String>, CommandError> {
        let mut repos = match self.stored_list(GITHUB_REPOS_KEY)? {
            Some(repos) => repos,
            None => {
                let uploaded = self.uploaded_replacements()?;
                uploaded.map(|(repo, _)| repo).into_iter().collect()
            }
        };
        let now = self.get_settings()?.github_repo;
        if !now.trim().is_empty() && !is_among(&repos, &now) {
            repos.push(now);
        }
        Ok(repos)
    }

    /// Remembers that the backup goes to `repo`, for what is deleted once it
    /// is disconnected. What was deleted before is looked for there too: it
    /// can be the old repository under a new name, or a copy of it.
    pub fn remember_github_repo(&self, repo: &str) -> Result<(), CommandError> {
        let stored: Option<Vec<String>> = self.stored_list(GITHUB_REPOS_KEY)?;
        let last = stored.as_ref().and_then(|repos| repos.last());
        if repo.trim().is_empty() || last.is_some_and(|last| last == repo) {
            return Ok(());
        }
        let mut repos = self.github_repos()?;
        if !stored.is_some_and(|stored| is_among(&stored, repo)) {
            let mut removed = self.github_removed()?;
            for entry in &mut removed {
                // None named is every one, this one included.
                if !entry.repos.is_empty() && !is_among(&entry.repos, repo) {
                    entry.repos.push(repo.to_string());
                }
            }
            if !removed.is_empty() {
                self.upsert_setting(GITHUB_REMOVED_KEY, &serde_json::to_string(&removed)?)?;
            }
        }
        repos.retain(|other| !same_repo(other, repo));
        repos.push(repo.to_string());
        let extra = repos.len().saturating_sub(GITHUB_PLACES_LIMIT);
        repos.drain(..extra);
        self.upsert_setting(GITHUB_REPOS_KEY, &serde_json::to_string(&repos)?)
    }

    /// Remembers the time zone the PC is in: the files of a backup that
    /// begins are named and timed by it.
    pub fn remember_github_zone(&self) -> Result<(), CommandError> {
        let here = Zone::here();
        let mut zones: Vec<Zone> = self.stored_list(GITHUB_ZONES_KEY)?.unwrap_or_default();
        if zones.last() == Some(&here) {
            return Ok(());
        }
        zones.retain(|zone| *zone != here);
        zones.push(here);
        let extra = zones.len().saturating_sub(GITHUB_PLACES_LIMIT);
        zones.drain(..extra);
        self.upsert_setting(GITHUB_ZONES_KEY, &serde_json::to_string(&zones)?)
    }

    /// The time zones the backup's files may have been written in.
    fn github_zones(&self) -> Result<ZonesSeen, CommandError> {
        let mut statement = self
            .conn
            .prepare(
                "SELECT utc_offset_minutes, MAX(created_at) FROM transcripts
                 WHERE utc_offset_minutes IS NOT NULL GROUP BY utc_offset_minutes",
            )
            .map_err(CommandError::database)?;
        let recorded_at = statement
            .query_map([], |row| Ok((row.get(0)?, optional_date(row.get(1)?))))
            .map_err(CommandError::database)?
            .collect::<Result<Vec<(i32, Option<DateTime<Utc>>)>, _>>()
            .map_err(CommandError::database)?
            .into_iter()
            .filter_map(|(offset, at)| Some((offset, at?)))
            .collect();
        Ok(ZonesSeen {
            backed_up_in: self.stored_list(GITHUB_ZONES_KEY)?.unwrap_or_default(),
            recorded_at,
        })
    }

    /// The person deleted `items`, or replaced their words: this version of
    /// them leaves the GitHub backup too at the next sync, also when GitHub is
    /// disconnected now and connected again later. Nothing is noted for
    /// someone who never connected a repository. Entries that go by age or
    /// with "Clear history" are not noted here: the backup is there to
    /// outlive them. Nor is a note still held from the backup
    /// ([`Self::save_held_note`]).
    pub(crate) fn leaves_github_too(&self, items: &[Transcript]) -> Result<(), CommandError> {
        if items.is_empty() || self.github_repos()?.is_empty() {
            return Ok(());
        }
        let mut removed = self.github_removed()?;
        let zones = self.github_zones()?;
        for item in items {
            if !self.is_held(&item.id, Utc::now())? {
                removed.extend(crate::github_backup::removal_of(item, &zones));
            }
        }
        let extra = removed.len().saturating_sub(GITHUB_REMOVED_LIMIT);
        removed.drain(..extra);
        self.upsert_setting(GITHUB_REMOVED_KEY, &serde_json::to_string(&removed)?)
    }

    /// The replacements this computer last uploaded to `repo`; none when it
    /// never did.
    pub fn github_replacements(&self, repo: &str) -> Result<Vec<TextReplacement>, CommandError> {
        Ok(self
            .uploaded_replacements()?
            .filter(|(stored_repo, _)| stored_repo == repo)
            .map(|(_, rows)| rows)
            .unwrap_or_default())
    }

    /// The replacements last uploaded, and the repository they went to.
    fn uploaded_replacements(
        &self,
    ) -> Result<Option<(String, Vec<TextReplacement>)>, CommandError> {
        let value = self.get_setting_value(GITHUB_REPLACEMENTS_KEY)?;
        Ok(value.and_then(|value| serde_json::from_str(&value).ok()))
    }

    pub fn save_github_replacements(
        &self,
        repo: &str,
        rows: &[TextReplacement],
    ) -> Result<(), CommandError> {
        self.upsert_setting(
            GITHUB_REPLACEMENTS_KEY,
            &serde_json::to_string(&(repo, rows))?,
        )
    }

    pub fn list_recent_transcripts(&self, limit: u32) -> Result<Vec<Transcript>, CommandError> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, text, created_at, duration_ms, word_count, character_count,
                        model_id, language, output_mode, paste_method, transcription_latency_ms,
                        audio_path, is_note, analysis, analysis_model, analysis_created_at,
                        started_at, stopped_at, utc_offset_minutes, origin, saved_by
                 FROM transcripts
                 ORDER BY created_at DESC
                 LIMIT ?1",
            )
            .map_err(CommandError::database)?;

        let rows = stmt
            .query_map([limit], transcript_from_row)
            .map_err(CommandError::database)?;

        rows.collect::<Result<Vec<_>, _>>()
            .map_err(CommandError::database)
    }

    /// Searches the history with optional full-text (`LIKE`), notes-only,
    /// created_at date-range (RFC3339; `from` inclusive, `to` exclusive), and
    /// sort, paginated by `limit`/`offset`. All user-supplied values are passed
    /// as bound params; only the fixed WHERE fragments and the constant ORDER BY
    /// column list are interpolated, so user text can never reach the SQL string.
    // This mirrors the public search contract and keeps all optional filters
    // explicit at call sites.
    #[allow(clippy::too_many_arguments)]
    pub fn search_transcripts(
        &self,
        query: Option<&str>,
        notes_only: bool,
        from: Option<&str>,
        to: Option<&str>,
        sort: TranscriptSort,
        limit: u32,
        offset: u32,
    ) -> Result<TranscriptSearchResult, CommandError> {
        use rusqlite::types::ToSql;

        let normalized_query = query.map(str::trim).filter(|query| !query.is_empty());
        let normalized_from = from.map(str::trim).filter(|value| !value.is_empty());
        let normalized_to = to.map(str::trim).filter(|value| !value.is_empty());

        // Build the shared WHERE clause and its bound params in lockstep so the
        // COUNT and the page query agree on the filter (the page query then
        // appends LIMIT/OFFSET params after these).
        let mut conditions: Vec<String> = Vec::new();
        let mut filter_params: Vec<Box<dyn ToSql>> = Vec::new();

        if let Some(query) = normalized_query {
            conditions.push("text LIKE ? ESCAPE '\\'".to_string());
            filter_params.push(Box::new(format!("%{}%", escape_like_query(query))));
        }
        if notes_only {
            conditions.push("is_note = 1".to_string());
        }
        // created_at is an RFC3339 UTC string; lexicographic compares match
        // chronological order for that format, so plain string bounds work.
        // The lower bound is inclusive (`>=`); the upper bound is EXCLUSIVE
        // (`<`) so callers pass the next local-day midnight as a clean
        // half-open end (this also avoids dropping rows whose fractional-second
        // width differs from the bound's).
        if let Some(from) = normalized_from {
            conditions.push("created_at >= ?".to_string());
            filter_params.push(Box::new(from.to_string()));
        }
        if let Some(to) = normalized_to {
            conditions.push("created_at < ?".to_string());
            filter_params.push(Box::new(to.to_string()));
        }

        let where_clause = if conditions.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", conditions.join(" AND "))
        };

        let count_sql = format!("SELECT COUNT(*) FROM transcripts {}", where_clause);
        let filter_refs: Vec<&dyn ToSql> = filter_params.iter().map(|p| p.as_ref()).collect();
        let total: i64 = self
            .conn
            .query_row(&count_sql, filter_refs.as_slice(), |row| row.get(0))
            .map_err(CommandError::database)?;

        let page_sql = format!(
            "SELECT id, text, created_at, duration_ms, word_count, character_count,
                    model_id, language, output_mode, paste_method, transcription_latency_ms,
                    audio_path, is_note, analysis, analysis_model, analysis_created_at,
                    started_at, stopped_at, utc_offset_minutes, origin, saved_by
             FROM transcripts
             {}
             ORDER BY {}
             LIMIT ? OFFSET ?",
            where_clause,
            sort.order_by_clause()
        );

        // The page query reuses the filter params, then limit + offset.
        let mut page_params = filter_params;
        page_params.push(Box::new(limit));
        page_params.push(Box::new(offset));
        let page_refs: Vec<&dyn ToSql> = page_params.iter().map(|p| p.as_ref()).collect();

        let mut stmt = self
            .conn
            .prepare(&page_sql)
            .map_err(CommandError::database)?;
        let rows = stmt
            .query_map(page_refs.as_slice(), transcript_from_row)
            .map_err(CommandError::database)?;
        let transcripts = rows
            .collect::<Result<Vec<_>, _>>()
            .map_err(CommandError::database)?;

        Ok(TranscriptSearchResult {
            transcripts,
            total: total.max(0) as u32,
            limit,
            offset,
        })
    }

    /// Fetches DICTATION transcripts only (`is_note = 0`), newest-first,
    /// paginated by `limit`/`offset`. The mirror of the `notes_only` path on
    /// `search_transcripts`, used by the all-transcripts GitHub backup (notes
    /// sync via the separate notes log, so they are excluded here).
    pub fn search_dictation_transcripts(
        &self,
        limit: u32,
        offset: u32,
    ) -> Result<TranscriptSearchResult, CommandError> {
        let total: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM transcripts WHERE COALESCE(is_note, 0) = 0",
                [],
                |row| row.get(0),
            )
            .map_err(CommandError::database)?;

        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, text, created_at, duration_ms, word_count, character_count,
                        model_id, language, output_mode, paste_method, transcription_latency_ms,
                        audio_path, is_note, analysis, analysis_model, analysis_created_at,
                        started_at, stopped_at, utc_offset_minutes, origin, saved_by
                 FROM transcripts
                 WHERE COALESCE(is_note, 0) = 0
                 ORDER BY created_at DESC
                 LIMIT ?1 OFFSET ?2",
            )
            .map_err(CommandError::database)?;
        let rows = stmt
            .query_map([limit, offset], transcript_from_row)
            .map_err(CommandError::database)?;
        let transcripts = rows
            .collect::<Result<Vec<_>, _>>()
            .map_err(CommandError::database)?;

        Ok(TranscriptSearchResult {
            transcripts,
            total: total.max(0) as u32,
            limit,
            offset,
        })
    }

    /// Loads the given transcripts, orders them oldest-first by `created_at`,
    /// and joins their text with `separator`. Ids that don't resolve are
    /// skipped; an empty result (no id resolved) is an error.
    pub fn combine_transcripts(
        &self,
        ids: &[String],
        separator: &str,
    ) -> Result<String, CommandError> {
        let mut found: Vec<Transcript> = Vec::new();
        for id in ids {
            if let Some(transcript) = self.get_transcript_by_id(id)? {
                found.push(transcript);
            }
        }

        if found.is_empty() {
            return Err(CommandError::new(
                "transcript_not_found",
                "None of the selected transcripts could be found in local history.",
            ));
        }

        found.sort_by_key(|transcript| transcript.created_at);
        let merged = found
            .iter()
            .map(|transcript| transcript.text.as_str())
            .collect::<Vec<_>>()
            .join(separator);
        Ok(merged)
    }

    pub fn get_last_transcript(&self) -> Result<Option<Transcript>, CommandError> {
        if let Some(value) = self.get_setting_value(LAST_TRANSCRIPT_BUFFER_KEY)? {
            if !value.trim().is_empty() {
                let transcript = serde_json::from_str(&value)?;
                return Ok(Some(transcript));
            }
        }

        let Some(id) = self.get_setting_value(LAST_TRANSCRIPT_ID_KEY)? else {
            return Ok(None);
        };

        if id.trim().is_empty() {
            return Ok(None);
        }

        self.get_transcript_by_id(&id)
    }

    /// The last thing recorded that is still here, a dictation or a note
    /// ([`Transcript::was_recorded`]): the newest in History, or the Last
    /// Transcript Buffer's when that is newer, as with "Keep history" off.
    pub(crate) fn last_recorded(&self) -> Result<Option<Transcript>, CommandError> {
        let saved =
            self.newest("duration_ms IS NOT NULL AND (origin IS NULL OR origin = 'spoken')")?;
        let buffer = self.buffer_transcript()?.filter(Transcript::was_recorded);
        // The buffer is a copy: the entry may have been edited since, or have
        // lost its audio.
        let buffer = match buffer {
            Some(last) => self.get_transcript_by_id(&last.id)?.or(Some(last)),
            None => None,
        };
        Ok(newer(saved, buffer))
    }

    /// The last note taken on this PC. Not one an assistant saved, nor one
    /// from another device: the user asks for their own words, and must not
    /// paste somebody else's unseen.
    pub(crate) fn last_note(&self) -> Result<Option<Transcript>, CommandError> {
        self.newest("is_note = 1 AND origin IS NOT 'assistant'")
    }

    /// The newest entry of History that `which` names.
    fn newest(&self, which: &str) -> Result<Option<Transcript>, CommandError> {
        self.conn
            .query_row(
                &format!(
                    "SELECT id, text, created_at, duration_ms, word_count, character_count,
                            model_id, language, output_mode, paste_method, transcription_latency_ms,
                            audio_path, is_note, analysis, analysis_model, analysis_created_at,
                            started_at, stopped_at, utc_offset_minutes, origin, saved_by
                     FROM transcripts
                     WHERE {which}
                     ORDER BY created_at DESC
                     LIMIT 1"
                ),
                [],
                transcript_from_row,
            )
            .optional()
            .map_err(CommandError::database)
    }

    pub fn clear_last_transcript(&self) -> Result<(), CommandError> {
        self.clear_last_transcript_buffer()?;
        self.history_text_removed();
        Ok(())
    }

    /// [`Self::clear_last_transcript`], unless the last transcript was made
    /// after the user agreed to it at `confirmed`.
    pub fn clear_last_transcript_confirmed(
        &self,
        confirmed: DateTime<Utc>,
    ) -> Result<(), CommandError> {
        match self.buffer_transcript()? {
            Some(last) if made_since(last.created_at, confirmed) => Ok(()),
            _ => self.clear_last_transcript(),
        }
    }

    /// The buffer's clip, text and id cleared, without touching the backup
    /// from before the native switch (the window's trim reaches it itself).
    fn clear_last_transcript_buffer(&self) -> Result<(), CommandError> {
        self.remove_buffer_only_clip()?;
        self.upsert_setting(LAST_TRANSCRIPT_BUFFER_KEY, "")?;
        self.upsert_setting(LAST_TRANSCRIPT_ID_KEY, "")?;
        Ok(())
    }

    /// A clip referenced only by the Last Transcript Buffer (its dictation
    /// was never written to history) has no other owner, so it must be
    /// removed before the buffer stops referencing it. Clips that also live
    /// in the transcripts table are left for the history deletion paths.
    fn remove_buffer_only_clip(&self) -> Result<(), CommandError> {
        let Some(value) = self.get_setting_value(LAST_TRANSCRIPT_BUFFER_KEY)? else {
            return Ok(());
        };
        if value.trim().is_empty() {
            return Ok(());
        }
        let Ok(buffer) = serde_json::from_str::<Transcript>(&value) else {
            return Ok(());
        };
        let Some(path) = buffer.audio_path else {
            return Ok(());
        };
        if self.get_transcript_by_id(&buffer.id)?.is_none() {
            remove_clip_files([path]);
        }
        Ok(())
    }

    #[allow(dead_code)]
    /// Saves a note transcript to history only: notes never replace the Last
    /// Transcript Buffer (Ctrl+Alt+V should keep pasting the last dictation),
    /// and they are saved even with history disabled - taking a note is an
    /// explicit ask to keep it.
    pub fn save_note_transcript(&self, transcript: &Transcript) -> Result<(), CommandError> {
        self.insert_transcript(transcript)
    }

    /// [`Self::save_note_transcript`] for a note an assistant saved, which
    /// goes to the GitHub backup only from `backup_after` on: a deleted note
    /// stays in the repository's history, so there is time to undo it first.
    pub(crate) fn save_held_note(
        &self,
        note: &Transcript,
        backup_after: DateTime<Utc>,
    ) -> Result<(), CommandError> {
        self.insert_held_transcript(note, Some(backup_after))
    }

    /// The notes the GitHub backup may have when it is `now`, newest first.
    /// One that was held until now no longer is, from here on: it may be on
    /// GitHub, so deleting it has to reach there too.
    pub fn notes_for_backup(&self, now: DateTime<Utc>) -> Result<Vec<Transcript>, CommandError> {
        let now = now.to_rfc3339();
        let waited: bool = self
            .conn
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM transcripts WHERE backup_after <= ?1)",
                [&now],
                |row| row.get(0),
            )
            .map_err(CommandError::database)?;
        // Asked first: an update that changes nothing still waits for others
        // to be done writing.
        if waited {
            self.conn
                .execute(
                    "UPDATE transcripts SET backup_after = NULL WHERE backup_after <= ?1",
                    [&now],
                )
                .map_err(CommandError::database)?;
        }
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, text, created_at, duration_ms, word_count, character_count,
                        model_id, language, output_mode, paste_method, transcription_latency_ms,
                        audio_path, is_note, analysis, analysis_model, analysis_created_at,
                        started_at, stopped_at, utc_offset_minutes, origin, saved_by
                 FROM transcripts
                 WHERE is_note = 1 AND backup_after IS NULL
                 ORDER BY created_at DESC
                 LIMIT 100000",
            )
            .map_err(CommandError::database)?;
        let rows = stmt
            .query_map([], transcript_from_row)
            .map_err(CommandError::database)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(CommandError::database)
    }

    /// When the notes still held from the GitHub backup may go there, the
    /// earliest first.
    pub fn held_backup_times(&self) -> Result<Vec<DateTime<Utc>>, CommandError> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT DISTINCT backup_after FROM transcripts
                 WHERE backup_after IS NOT NULL ORDER BY backup_after",
            )
            .map_err(CommandError::database)?;
        let rows = stmt
            .query_map([], |row| row.get(0).map(optional_date))
            .map_err(CommandError::database)?;
        let times = rows
            .collect::<Result<Vec<_>, _>>()
            .map_err(CommandError::database)?;
        Ok(times.into_iter().flatten().collect())
    }

    /// Whether the note with this id is held from the GitHub backup at `now`,
    /// so GitHub never had it.
    fn is_held(&self, id: &str, now: DateTime<Utc>) -> Result<bool, CommandError> {
        self.conn
            .query_row(
                "SELECT COALESCE(backup_after > ?2, 0) FROM transcripts WHERE id = ?1",
                [id, &now.to_rfc3339()],
                |row| row.get(0),
            )
            .optional()
            .map(|held| held.unwrap_or(false))
            .map_err(CommandError::database)
    }

    pub fn save_last_transcript(&self, transcript: &Transcript) -> Result<(), CommandError> {
        self.save_last_transcript_with_history(transcript, true)
    }

    pub fn save_last_transcript_with_history(
        &self,
        transcript: &Transcript,
        history_enabled: bool,
    ) -> Result<(), CommandError> {
        if transcript.text.trim().is_empty() {
            return Ok(());
        }

        self.remove_buffer_only_clip()?;
        self.upsert_setting(
            LAST_TRANSCRIPT_BUFFER_KEY,
            &serde_json::to_string(transcript)?,
        )?;
        if history_enabled {
            self.insert_transcript(transcript)?;
            // The dictation is saved: deleting what is past its window can
            // wait for the next one, so it failing fails nothing.
            let trimmed = self
                .get_settings()
                .and_then(|settings| self.enforce_retention(&settings.retention_windows()));
            if let Err(error) = trimmed {
                log::warn!("Old entries could not be deleted. {}", error.message);
            }
        }
        self.upsert_setting(LAST_TRANSCRIPT_ID_KEY, &transcript.id)?;
        Ok(())
    }

    /// The dictations, or the notes, that `windows` would delete now, and
    /// the recordings of them that would go.
    pub(crate) fn past(
        &self,
        notes: bool,
        windows: &RetentionWindows,
    ) -> Result<PastWindow, CommandError> {
        let (text, audio) = if notes {
            (windows.notes, windows.note_audio)
        } else {
            (windows.dictations, windows.dictation_audio)
        };
        Ok(PastWindow {
            entries: self.count_past(notes, false, text)?,
            recordings: self.count_past(notes, true, audio)?,
        })
    }

    /// The dictations or notes older than `window`: all of them, or only
    /// those with a recording.
    fn count_past(
        &self,
        notes: bool,
        with_recording: bool,
        window: Option<u16>,
    ) -> Result<u32, CommandError> {
        let Some(days) = window else {
            return Ok(0);
        };
        self.conn
            .query_row(
                "SELECT COUNT(*) FROM transcripts
                 WHERE created_at < ?1 AND COALESCE(is_note, 0) = ?2
                   AND (audio_path IS NOT NULL OR NOT ?3)",
                params![window_start(days).to_rfc3339(), notes, with_recording],
                |row| row.get(0),
            )
            .map_err(CommandError::database)
    }

    pub fn count_existing_transcripts(
        &self,
        transcripts: &[Transcript],
    ) -> Result<u32, CommandError> {
        let mut statement = self
            .conn
            .prepare("SELECT 1 FROM transcripts WHERE id = ?1 LIMIT 1")
            .map_err(CommandError::database)?;
        let mut count = 0_u32;
        for transcript in transcripts {
            let exists = statement
                .query_row([&transcript.id], |_| Ok(()))
                .optional()
                .map_err(CommandError::database)?
                .is_some();
            count += u32::from(exists);
        }
        Ok(count)
    }

    /// Restores prepared transcripts in one transaction. Existing ids are
    /// skipped by default. Explicit replacement updates transcript metadata
    /// while preserving any local audio path already attached to that row.
    ///
    /// Restored entries older than the person's window would go again at the
    /// next dictation, so that window becomes Forever; a caller that asked
    /// the person uses [`Self::restore_transcripts_with`].
    pub fn restore_transcripts(
        &mut self,
        transcripts: &[Transcript],
        replace_existing: bool,
    ) -> Result<ImportReport, CommandError> {
        self.restore_transcripts_with(transcripts, replace_existing, OlderEntries::KeepForever)
    }

    /// [`Self::restore_transcripts`], doing with older entries as `older`
    /// says.
    pub fn restore_transcripts_with(
        &mut self,
        transcripts: &[Transcript],
        replace_existing: bool,
        older: OlderEntries,
    ) -> Result<ImportReport, CommandError> {
        let mut settings = self.get_settings()?;
        // Saved below only with a window that became Forever, which is about
        // text: audio is kept no longer than before.
        settings.keep_audio_windows();
        let mut widened = false;
        let transaction = self.conn.transaction().map_err(CommandError::database)?;
        let mut imported = 0_u32;
        let mut skipped = 0_u32;
        let mut replaced = 0_u32;
        let mut replaced_ids = Vec::new();
        let mut replaced_entries = Vec::new();

        for transcript in transcripts {
            let exists = transaction
                .query_row(
                    "SELECT 1 FROM transcripts WHERE id = ?1 LIMIT 1",
                    [&transcript.id],
                    |_| Ok(()),
                )
                .optional()
                .map_err(CommandError::database)?
                .is_some();
            if exists && !replace_existing {
                skipped += 1;
                continue;
            }
            let window = if transcript.is_note {
                &mut settings.notes_retention_days
            } else {
                &mut settings.history_retention_days
            };
            if older == OlderEntries::KeepForever && past_window(transcript, *window) {
                *window = None;
                widened = true;
            }

            if exists {
                let before = transaction
                    .query_row(
                        "SELECT id, text, created_at, duration_ms, word_count, character_count,
                                model_id, language, output_mode, paste_method, transcription_latency_ms,
                                audio_path, is_note, analysis, analysis_model, analysis_created_at,
                                started_at, stopped_at, utc_offset_minutes, origin, saved_by
                         FROM transcripts
                         WHERE id = ?1",
                        [&transcript.id],
                        transcript_from_row,
                    )
                    .map_err(CommandError::database)?;
                if before.text != transcript.text
                    || before.created_at != transcript.created_at
                    || before.is_note != transcript.is_note
                {
                    replaced_entries.push(before);
                }
                write_restored_transcript(&transaction, transcript, true)
                    .map_err(CommandError::database)?;
                replaced += 1;
                replaced_ids.push(transcript.id.clone());
            } else {
                write_restored_transcript(&transaction, transcript, false)
                    .map_err(CommandError::database)?;
                imported += 1;
            }
        }

        // With the entries or not at all: there is no moment in which a
        // dictation could delete them.
        if widened {
            transaction
                .execute(
                    "UPDATE settings SET value = ?2, updated_at = ?3 WHERE key = ?1",
                    params![
                        SETTINGS_KEY,
                        serde_json::to_string(&settings)?,
                        Utc::now().to_rfc3339()
                    ],
                )
                .map_err(CommandError::database)?;
        }
        transaction.commit().map_err(CommandError::database)?;
        if widened {
            log::info!("Restored entries older than their window; it is Forever now");
        }
        // Replaced entries' old text must not stay in the backup.
        if !replaced_ids.is_empty() {
            self.history_rows_removed(crate::before_native::Rows::Ids(replaced_ids));
        }
        // Nor in the one on GitHub. The restore is done: a note that cannot
        // be made leaves the old words there, and fails nothing here.
        if let Err(error) = self.leaves_github_too(&replaced_entries) {
            log::warn!(
                "Replaced entries stay in the GitHub backup: {}",
                error.message
            );
        }
        Ok(ImportReport {
            imported,
            skipped,
            replaced,
        })
    }

    pub fn list_model_records(&self) -> Result<Vec<ModelRecord>, CommandError> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, name, filename, local_path, size_bytes, status, checksum, selected, downloaded_at
                 FROM models",
            )
            .map_err(CommandError::database)?;

        let rows = stmt
            .query_map([], model_record_from_row)
            .map_err(CommandError::database)?;

        rows.collect::<Result<Vec<_>, _>>()
            .map_err(CommandError::database)
    }

    pub fn get_model_record(&self, id: &str) -> Result<Option<ModelRecord>, CommandError> {
        self.conn
            .query_row(
                "SELECT id, name, filename, local_path, size_bytes, status, checksum, selected, downloaded_at
                 FROM models
                 WHERE id = ?1",
                [id],
                model_record_from_row,
            )
            .optional()
            .map_err(CommandError::database)
    }

    pub fn upsert_model_record(&self, record: &ModelRecord) -> Result<(), CommandError> {
        self.conn
            .execute(
                "INSERT INTO models (
                    id, name, filename, local_path, size_bytes, status, checksum, selected, downloaded_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(id) DO UPDATE SET
                    name = excluded.name,
                    filename = excluded.filename,
                    local_path = excluded.local_path,
                    size_bytes = excluded.size_bytes,
                    status = excluded.status,
                    checksum = excluded.checksum,
                    selected = excluded.selected,
                    downloaded_at = excluded.downloaded_at",
                params![
                    &record.id,
                    &record.name,
                    &record.filename,
                    &record.local_path,
                    record.size_bytes.map(|value| value as i64),
                    record.status.as_db_value(),
                    &record.checksum,
                    record.selected as i64,
                    record.downloaded_at.as_ref().map(|date| date.to_rfc3339()),
                ],
            )
            .map_err(CommandError::database)?;

        Ok(())
    }

    pub fn mark_model_selected(&self, selected_model_id: &str) -> Result<(), CommandError> {
        self.conn
            .execute("UPDATE models SET selected = 0 WHERE selected != 0", [])
            .map_err(CommandError::database)?;
        self.conn
            .execute(
                "UPDATE models SET selected = 1, status = ?2 WHERE id = ?1",
                params![selected_model_id, ModelStatus::Selected.as_db_value()],
            )
            .map_err(CommandError::database)?;
        Ok(())
    }

    /// Home's numbers. "Today" is the computer's local day. Notes an
    /// assistant saved are not the person's words and are not counted.
    pub fn get_basic_stats(&self) -> Result<BasicStats, CommandError> {
        self.basic_stats_at(Utc::now(), &chrono::Local)
    }

    /// [`Self::get_basic_stats`] when it is `now` on a computer in `zone`.
    fn basic_stats_at<Tz: TimeZone>(
        &self,
        now: DateTime<Utc>,
        zone: &Tz,
    ) -> Result<BasicStats, CommandError> {
        let (from, to) = today_bounds(now, zone);

        let (words_today, dictations_today, recording_today, latency_today): (
            Option<i64>,
            Option<i64>,
            Option<i64>,
            Option<i64>,
        ) = self
            .conn
            .query_row(
                "SELECT
                    SUM(word_count),
                    COUNT(*),
                    SUM(COALESCE(duration_ms, 0)),
                    SUM(COALESCE(transcription_latency_ms, 0))
                 FROM transcripts
                 WHERE created_at >= ?1 AND created_at < ?2 AND origin IS NOT 'assistant'",
                [created_at_bound(from), created_at_bound(to)],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .map_err(CommandError::database)?;

        let total_words: Option<i64> = self
            .conn
            .query_row(
                "SELECT SUM(word_count) FROM transcripts WHERE origin IS NOT 'assistant'",
                [],
                |row| row.get(0),
            )
            .map_err(CommandError::database)?;

        let most_used_model: Option<String> = self
            .conn
            .query_row(
                "SELECT model_id
                 FROM transcripts
                 WHERE model_id IS NOT NULL AND model_id != ''
                 GROUP BY model_id
                 ORDER BY COUNT(*) DESC, MAX(created_at) DESC
                 LIMIT 1",
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(CommandError::database)?;

        let words_today = words_today.unwrap_or_default() as u32;
        let dictations_today = dictations_today.unwrap_or_default() as u32;

        let average_wpm = if recording_today.unwrap_or_default() > 0 {
            Some((words_today as f64) / (recording_today.unwrap_or_default() as f64 / 60_000.0))
        } else {
            None
        };

        Ok(BasicStats {
            words_today,
            dictations_today,
            average_wpm,
            average_transcription_latency_ms: average_for(latency_today, dictations_today),
            average_recording_duration_ms: average_for(recording_today, dictations_today),
            most_used_model,
            total_words_transcribed: total_words.unwrap_or_default() as u64,
        })
    }

    fn insert_transcript(&self, transcript: &Transcript) -> Result<(), CommandError> {
        self.insert_held_transcript(transcript, None)
    }

    /// Saves an entry that the GitHub backup leaves alone until
    /// `backup_after`, when there is one.
    fn insert_held_transcript(
        &self,
        transcript: &Transcript,
        backup_after: Option<DateTime<Utc>>,
    ) -> Result<(), CommandError> {
        self.conn
            .execute(
                "INSERT OR REPLACE INTO transcripts (
                    id, text, created_at, duration_ms, word_count, character_count,
                    model_id, language, output_mode, paste_method, transcription_latency_ms,
                    audio_path, is_note, analysis, analysis_model, analysis_created_at,
                    started_at, stopped_at, utc_offset_minutes, origin, saved_by,
                    backup_after
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
                           ?17, ?18, ?19, ?20, ?21, ?22)",
                params![
                    transcript.id,
                    transcript.text,
                    transcript.created_at.to_rfc3339(),
                    transcript.duration_ms,
                    transcript.word_count,
                    transcript.character_count,
                    transcript.model_id,
                    transcript.language,
                    transcript.output_mode.as_ref().map(enum_to_json_string),
                    transcript.paste_method.as_ref().map(enum_to_json_string),
                    transcript.transcription_latency_ms,
                    transcript.audio_path,
                    transcript.is_note,
                    transcript.analysis,
                    transcript.analysis_model,
                    transcript
                        .analysis_created_at
                        .as_ref()
                        .map(|date| date.to_rfc3339()),
                    transcript.started_at.map(|date| date.to_rfc3339()),
                    transcript.stopped_at.map(|date| date.to_rfc3339()),
                    transcript.utc_offset_minutes,
                    transcript.origin.as_ref().map(enum_to_json_string),
                    transcript.saved_by,
                    backup_after.map(|time| time.to_rfc3339()),
                ],
            )
            .map_err(CommandError::database)?;

        Ok(())
    }

    pub fn get_transcript_by_id(&self, id: &str) -> Result<Option<Transcript>, CommandError> {
        self.conn
            .query_row(
                "SELECT id, text, created_at, duration_ms, word_count, character_count,
                        model_id, language, output_mode, paste_method, transcription_latency_ms,
                        audio_path, is_note, analysis, analysis_model, analysis_created_at,
                        started_at, stopped_at, utc_offset_minutes, origin, saved_by
                 FROM transcripts
                 WHERE id = ?1",
                [id],
                transcript_from_row,
            )
            .optional()
            .map_err(CommandError::database)
    }

    pub fn update_transcript(&self, id: &str, text: &str) -> Result<Transcript, CommandError> {
        let text = text.trim();
        if text.is_empty() {
            return Err(CommandError::new(
                "empty_transcript",
                "Transcript text cannot be empty.",
            ));
        }

        let Some(mut transcript) = self.get_transcript_by_id(id)? else {
            return Err(transcript_not_found(id));
        };

        if transcript.text.trim() != text {
            self.leaves_github_too(std::slice::from_ref(&transcript))?;
        }
        let metadata = metadata_for_text(text);
        transcript.text = text.to_string();
        transcript.word_count = metadata.word_count;
        transcript.character_count = metadata.character_count;

        self.conn
            .execute(
                "UPDATE transcripts
                 SET text = ?2, word_count = ?3, character_count = ?4
                 WHERE id = ?1",
                params![
                    id,
                    &transcript.text,
                    transcript.word_count,
                    transcript.character_count
                ],
            )
            .map_err(CommandError::database)?;
        // The old text must not stay in the backup: its row goes there.
        self.history_rows_removed(crate::before_native::Rows::Ids(vec![id.to_string()]));

        Ok(transcript)
    }

    /// Stores (or replaces) the local-LLM analysis of a transcript and
    /// returns the updated row.
    pub fn save_note_analysis(
        &self,
        id: &str,
        analysis: &str,
        model: &str,
    ) -> Result<Transcript, CommandError> {
        let updated = self
            .conn
            .execute(
                "UPDATE transcripts
                 SET analysis = ?2, analysis_model = ?3, analysis_created_at = ?4
                 WHERE id = ?1",
                params![id, analysis, model, Utc::now().to_rfc3339()],
            )
            .map_err(CommandError::database)?;
        if updated == 0 {
            return Err(transcript_not_found(id));
        }
        self.get_transcript_by_id(id)?
            .ok_or_else(|| transcript_not_found(id))
    }

    /// Makes the entry a note, or a dictation, and answers it as it is then.
    /// Its text, times, audio and summary stay. Nothing is deleted here, also
    /// when the other kind's timers are past; they run with the next save.
    ///
    /// In the GitHub backup it leaves the files of the kind it was. To the
    /// user's other devices a note that becomes a dictation is a deleted note.
    /// Once they were told so, that id is never a note's again
    /// (docs/NOTE-SYNC.md), so the entry gets a new one if it becomes a note
    /// once more.
    pub fn set_kind(&self, id: &str, note: bool) -> Result<Transcript, CommandError> {
        // One transaction, as in `delete_transcript`.
        let transaction = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)
            .map_err(CommandError::database)?;
        let mut entry = self
            .get_transcript_by_id(id)?
            .ok_or_else(|| transcript_not_found(id))?;
        if entry.is_note == note {
            return Ok(entry);
        }
        self.leaves_github_too(std::slice::from_ref(&entry))?;
        if entry.is_note {
            mark_note_deleted(&transaction, &entry).map_err(CommandError::database)?;
        } else if !can_be_a_note_again(&transaction, id).map_err(CommandError::database)? {
            entry.id = new_id();
            self.id_changed(id, &entry.id)?;
        }
        entry.is_note = note;
        // The user has seen a note that waited for them (`save_held_note`).
        transaction
            .execute(
                "UPDATE transcripts SET id = ?2, is_note = ?3, backup_after = NULL WHERE id = ?1",
                params![id, entry.id, note],
            )
            .map_err(CommandError::database)?;
        transaction.commit().map_err(CommandError::database)?;
        if !note {
            // As a note it could outlive the dictations' timer in there.
            self.history_rows_removed(crate::before_native::Rows::Ids(vec![id.to_string()]));
        }
        Ok(entry)
    }

    /// What names the entry `old` by its id names `new` instead: the Last
    /// Transcript Buffer, and what assistants did and suggested.
    fn id_changed(&self, old: &str, new: &str) -> Result<(), CommandError> {
        if let Some(mut last) = self.buffer_transcript()?.filter(|last| last.id == old) {
            last.id = new.to_string();
            self.upsert_setting(LAST_TRANSCRIPT_BUFFER_KEY, &serde_json::to_string(&last)?)?;
        }
        if self.get_setting_value(LAST_TRANSCRIPT_ID_KEY)?.as_deref() == Some(old) {
            self.upsert_setting(LAST_TRANSCRIPT_ID_KEY, new)?;
        }
        self.conn
            .execute(
                "UPDATE assistant_activity SET note_id = ?2 WHERE note_id = ?1",
                [old, new],
            )
            .map_err(CommandError::database)?;
        // As they stand in the list, quoted.
        let quoted = [old, new].map(|id| serde_json::json!(id).to_string());
        self.conn
            .execute(
                "UPDATE suggestions SET transcript_ids = REPLACE(transcript_ids, ?1, ?2)
                 WHERE INSTR(transcript_ids, ?1) > 0",
                quoted,
            )
            .map_err(CommandError::database)?;
        Ok(())
    }

    pub fn delete_transcript(&self, id: &str) -> Result<(), CommandError> {
        // One transaction: a note that is gone here without its mark would
        // stay on the user's other devices.
        let transaction = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)
            .map_err(CommandError::database)?;
        if let Some(transcript) = self.get_transcript_by_id(id)? {
            self.leaves_github_too(std::slice::from_ref(&transcript))?;
            if transcript.is_note {
                mark_note_deleted(&transaction, &transcript).map_err(CommandError::database)?;
            }
        }
        let clips = self.clip_paths(
            "SELECT audio_path FROM transcripts WHERE id = ?1 AND audio_path IS NOT NULL",
            [id],
        )?;
        self.conn
            .execute("DELETE FROM transcripts WHERE id = ?1", [id])
            .map_err(CommandError::database)?;
        transaction.commit().map_err(CommandError::database)?;
        remove_clip_files(clips);
        self.history_rows_removed(crate::before_native::Rows::Ids(vec![id.to_string()]));
        Ok(())
    }

    /// Clears dictation transcripts only. Notes (`is_note = 1`) are deliberate
    /// saves and are preserved — matching the confirmation copy and the
    /// separate Notes view; use `clear_notes` to delete those.
    pub fn clear_transcript_history(&self) -> Result<(), CommandError> {
        self.clear_confirmed(false, Utc::now())
    }

    /// Clears notes only (`is_note = 1`), leaving dictation transcripts intact.
    /// The ones from other devices go too, on this PC only.
    pub fn clear_notes(&self) -> Result<(), CommandError> {
        self.clear_confirmed(true, Utc::now())
    }

    /// Clears the notes or the dictations as the user agreed to it at
    /// `confirmed`: one made since then stays ([`made_since`]).
    pub fn clear_confirmed(
        &self,
        notes: bool,
        confirmed: DateTime<Utc>,
    ) -> Result<(), CommandError> {
        // `created_at` is RFC 3339 in UTC, so it compares as text.
        const CLEARED: &str = "COALESCE(is_note, 0) = ?1 \
             AND NOT (created_at > ?2 AND created_at <= ?3)";
        let (confirmed, now) = (confirmed.to_rfc3339(), Utc::now().to_rfc3339());
        let clips = self.clip_paths(
            &format!(
                "SELECT audio_path FROM transcripts \
                 WHERE audio_path IS NOT NULL AND {CLEARED}"
            ),
            params![notes, confirmed, now],
        )?;
        run_in_transaction(&self.conn, |conn| {
            conn.execute(
                &format!("DELETE FROM transcripts WHERE {CLEARED}"),
                params![notes, confirmed, now],
            )?;
            if notes {
                hide_device_notes(conn, Hide::AllButBetween(&confirmed, &now))?;
            }
            Ok(())
        })?;
        remove_clip_files(clips);
        self.history_text_removed();
        Ok(())
    }

    /// Takes the recording away from these entries, which keep their text,
    /// and says how many had one. An entry that is only the last transcript
    /// counts too.
    pub fn delete_audio(&self, ids: &[String]) -> Result<usize, CommandError> {
        let last = self.buffer_transcript()?.map(|last| last.id);
        let mut removed = 0;
        for id in ids {
            let is_last = last.as_ref() == Some(id);
            removed += self.remove_audio("id = ?1", &[id], is_last)?;
        }
        Ok(removed)
    }

    /// Takes the recording away from every dictation, or from every note, as
    /// the user agreed to it at `confirmed`: one made since then keeps its
    /// own ([`Self::clear_confirmed`]), and so does every entry of the other
    /// kind.
    pub fn delete_all_audio_confirmed(
        &self,
        notes: bool,
        confirmed: DateTime<Utc>,
    ) -> Result<usize, CommandError> {
        // The buffer is a dictation, unless a restore made its entry a note.
        let is_last = match self.buffer_transcript()? {
            Some(last) if !made_since(last.created_at, confirmed) => {
                !notes
                    || self
                        .get_transcript_by_id(&last.id)?
                        .map_or(last.is_note, |entry| entry.is_note)
            }
            _ => false,
        };
        self.remove_audio(
            "COALESCE(is_note, 0) = ?1 AND NOT (created_at > ?2 AND created_at <= ?3)",
            &[&notes, &confirmed.to_rfc3339(), &Utc::now().to_rfc3339()],
            is_last,
        )
    }

    /// Clears the recordings of the entries `which` names, and with
    /// `and_last` that of the Last Transcript Buffer, then deletes the files.
    /// The backup from before the native switch is left alone: it holds text
    /// and no audio.
    fn remove_audio(
        &self,
        which: &str,
        params: &[&dyn rusqlite::ToSql],
        and_last: bool,
    ) -> Result<usize, CommandError> {
        let mut clips = self.clip_paths(
            &format!(
                "SELECT audio_path FROM transcripts WHERE audio_path IS NOT NULL AND ({which})"
            ),
            params,
        )?;
        if !clips.is_empty() {
            self.conn
                .execute(
                    &format!(
                        "UPDATE transcripts SET audio_path = NULL \
                         WHERE audio_path IS NOT NULL AND ({which})"
                    ),
                    params,
                )
                .map_err(CommandError::database)?;
        }
        if let Some(mut last) = self.buffer_transcript()?.filter(|_| and_last) {
            if let Some(path) = last.audio_path.take() {
                self.upsert_setting(LAST_TRANSCRIPT_BUFFER_KEY, &serde_json::to_string(&last)?)?;
                // The buffer is a copy: a restore may have made its entry a
                // note or given it another date, and then the clip stays.
                let kept = self
                    .get_transcript_by_id(&last.id)?
                    .is_some_and(|entry| entry.audio_path.as_ref() == Some(&path));
                if !kept && !clips.contains(&path) {
                    clips.push(path);
                }
            }
        }
        let removed = clips.len();
        remove_clip_files(clips);
        Ok(removed)
    }

    /// Deletes what is past its window: dictations, notes, and the audio of
    /// those whose text stays. Each has its turn even when one before it
    /// fails; the first error is the answer.
    pub fn enforce_retention(&self, windows: &RetentionWindows) -> Result<(), CommandError> {
        [
            self.enforce_history_retention(windows.dictations),
            self.enforce_notes_retention(windows.notes),
            self.enforce_audio_retention(false, windows.dictation_audio),
            self.enforce_audio_retention(true, windows.note_audio),
        ]
        .into_iter()
        .collect()
    }

    /// Takes the recordings away from dictations, or from notes, older than
    /// `window`. The text stays.
    fn enforce_audio_retention(
        &self,
        notes: bool,
        window: Option<u16>,
    ) -> Result<(), CommandError> {
        let Some(days) = window else {
            return Ok(());
        };
        let cutoff = window_start(days);
        // The buffer only ever holds a dictation.
        let last_too = !notes
            && self
                .buffer_transcript()?
                .is_some_and(|last| last.created_at < cutoff);
        self.remove_audio(
            "created_at < ?1 AND COALESCE(is_note, 0) = ?2",
            &[&cutoff.to_rfc3339(), &notes],
            last_too,
        )?;
        Ok(())
    }

    /// Deletes dictations older than `retention_days`, text and audio. Notes
    /// and their audio have windows of their own ([`Self::enforce_retention`]).
    pub(crate) fn enforce_history_retention(
        &self,
        retention_days: Option<u16>,
    ) -> Result<(), CommandError> {
        let Some(retention_days) = retention_days else {
            return Ok(());
        };

        let cutoff_time = window_start(retention_days);
        let cutoff = cutoff_time.to_rfc3339();

        // The Last Transcript Buffer holds a copy of the newest dictation, so
        // its text must not outlive that dictation's retention window.
        let buffer_expired = self
            .buffer_transcript()?
            .is_some_and(|buffer| buffer.created_at < cutoff_time);
        if buffer_expired {
            // The window's own clearing: the backup is trimmed below, not
            // removed whole as "Last transcript" does.
            self.clear_last_transcript_buffer()?;
        }

        // Notes (is_note = 1) are deliberate saves and are never auto-pruned;
        // retention only ages out ordinary dictation transcripts.
        let clips = self.clip_paths(
            "SELECT audio_path FROM transcripts \
             WHERE created_at < ?1 AND audio_path IS NOT NULL AND COALESCE(is_note, 0) = 0",
            [&cutoff],
        )?;
        let removed = self
            .conn
            .execute(
                "DELETE FROM transcripts WHERE created_at < ?1 AND COALESCE(is_note, 0) = 0",
                [&cutoff],
            )
            .map_err(CommandError::database)?;
        remove_clip_files(clips);
        // The backup's rows are the history's (every other removal reaches
        // it too), so it can only hold text older than the window when the
        // history just lost some: then it is trimmed the same way.
        if removed > 0 || buffer_expired {
            self.history_rows_trimmed(crate::before_native::Rows::DictationsBefore(cutoff_time));
        }
        Ok(())
    }

    /// Auto-prunes saved notes (`is_note = 1`) older than `retention_days`,
    /// the notes counterpart to `enforce_history_retention`. Notes default to
    /// no retention (kept forever); this is a no-op unless the user opted into
    /// a notes window. The two retentions never touch each other's rows. Notes
    /// from other devices leave this PC by the same window.
    pub fn enforce_notes_retention(&self, retention_days: Option<u16>) -> Result<(), CommandError> {
        let Some(retention_days) = retention_days else {
            return Ok(());
        };

        let cutoff_time = window_start(retention_days);
        let cutoff = cutoff_time.to_rfc3339();
        let clips = self.clip_paths(
            "SELECT audio_path FROM transcripts \
             WHERE created_at < ?1 AND audio_path IS NOT NULL AND is_note = 1",
            [&cutoff],
        )?;
        let removed = self
            .conn
            .execute(
                "DELETE FROM transcripts WHERE created_at < ?1 AND is_note = 1",
                [&cutoff],
            )
            .map_err(CommandError::database)?;
        hide_device_notes(&self.conn, Hide::Before(&cutoff)).map_err(CommandError::database)?;
        remove_clip_files(clips);
        if removed > 0 {
            self.history_rows_trimmed(crate::before_native::Rows::NotesBefore(cutoff_time));
        }
        Ok(())
    }

    /// Every audio clip the database still points at: transcript and note
    /// clips plus the Last Transcript Buffer's clip.
    pub fn referenced_clip_paths(&self) -> Result<Vec<String>, CommandError> {
        let mut paths = self.clip_paths(
            "SELECT audio_path FROM transcripts WHERE audio_path IS NOT NULL",
            [],
        )?;
        if let Some(buffer) = self.buffer_transcript()? {
            paths.extend(buffer.audio_path);
        }
        Ok(paths)
    }

    /// The recordings the database points at, each with whether it is a
    /// note's: the entries' first, then the Last Transcript Buffer's, which
    /// is a dictation's and usually one of them again.
    pub(crate) fn recordings(&self) -> Result<Vec<(String, bool)>, CommandError> {
        let mut statement = self
            .conn
            .prepare("SELECT audio_path, is_note FROM transcripts WHERE audio_path IS NOT NULL")
            .map_err(CommandError::database)?;
        let mut recordings = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .and_then(Iterator::collect::<rusqlite::Result<Vec<_>>>)
            .map_err(CommandError::database)?;
        if let Some(buffer) = self.buffer_transcript()? {
            recordings.extend(buffer.audio_path.map(|path| (path, false)));
        }
        Ok(recordings)
    }

    /// Where the recording of each of `ids` is, in their order: None for one
    /// without a recording and for one that is gone.
    pub(crate) fn recording_paths(
        &self,
        ids: &[String],
    ) -> Result<Vec<Option<String>>, CommandError> {
        let buffer = self.buffer_transcript()?;
        let mut statement = self
            .conn
            .prepare("SELECT audio_path FROM transcripts WHERE id = ?1")
            .map_err(CommandError::database)?;
        ids.iter()
            .map(|id| {
                let saved: Option<Option<String>> = statement
                    .query_row([id], |row| row.get(0))
                    .optional()
                    .map_err(CommandError::database)?;
                Ok(saved.unwrap_or_else(|| {
                    let last = buffer.as_ref().filter(|last| last.id == *id)?;
                    last.audio_path.clone()
                }))
            })
            .collect()
    }

    /// The entries that still have a recording: History's, the notes' and
    /// the Last Transcript Buffer's.
    pub fn ids_with_recordings(&self) -> Result<Vec<String>, CommandError> {
        let mut ids = self.clip_paths(
            "SELECT id FROM transcripts WHERE audio_path IS NOT NULL",
            [],
        )?;
        if let Some(buffer) = self.buffer_transcript()? {
            ids.extend(buffer.audio_path.is_some().then_some(buffer.id));
        }
        Ok(ids)
    }

    /// Every file path the database stores: downloaded model files and all
    /// referenced audio clips.
    pub fn stored_file_paths(&self) -> Result<Vec<String>, CommandError> {
        let mut paths = self.clip_paths(
            "SELECT local_path FROM models WHERE local_path IS NOT NULL",
            [],
        )?;
        paths.extend(self.referenced_clip_paths()?);
        Ok(paths)
    }

    /// Points every stored reference to the file `old` at `new`: model rows,
    /// transcript clips and the Last Transcript Buffer. Returns how many
    /// references changed.
    pub fn replace_stored_path(&self, old: &str, new: &str) -> Result<usize, CommandError> {
        let mut changed = self
            .conn
            .execute(
                "UPDATE models SET local_path = ?2 WHERE local_path = ?1",
                [old, new],
            )
            .map_err(CommandError::database)?;
        changed += self
            .conn
            .execute(
                "UPDATE transcripts SET audio_path = ?2 WHERE audio_path = ?1",
                [old, new],
            )
            .map_err(CommandError::database)?;
        if let Some(mut buffer) = self.buffer_transcript()? {
            if buffer.audio_path.as_deref() == Some(old) {
                buffer.audio_path = Some(new.to_string());
                self.upsert_setting(LAST_TRANSCRIPT_BUFFER_KEY, &serde_json::to_string(&buffer)?)?;
                changed += 1;
            }
        }
        Ok(changed)
    }

    /// Drops every reference to the clip `path` (transcripts and the Last
    /// Transcript Buffer): for a clip that was never saved.
    pub fn forget_clip(&self, path: &str) -> Result<(), CommandError> {
        self.conn
            .execute(
                "UPDATE transcripts SET audio_path = NULL WHERE audio_path = ?1",
                [path],
            )
            .map_err(CommandError::database)?;
        if let Some(mut buffer) = self.buffer_transcript()? {
            if buffer.audio_path.as_deref() == Some(path) {
                buffer.audio_path = None;
                self.upsert_setting(LAST_TRANSCRIPT_BUFFER_KEY, &serde_json::to_string(&buffer)?)?;
            }
        }
        Ok(())
    }

    /// The clip paths in `clips_dir` that transcripts created before
    /// `created_before` point at (History and the Last Transcript Buffer),
    /// each once: the references a kill between a transcript's save and its
    /// clip's move may have left pointing at nothing. A file outside
    /// `clips_dir`, and a transcript created since (another Scribe sharing
    /// the folder may be moving its clip), are left out. Reads only: the
    /// caller checks the files without holding the database.
    pub fn clip_references_before(
        &self,
        clips_dir: &Path,
        created_before: DateTime<Utc>,
    ) -> Result<Vec<String>, CommandError> {
        // created_at is an RFC3339 UTC string: compared as text, in order.
        let mut paths = self.clip_paths(
            "SELECT audio_path FROM transcripts
             WHERE audio_path IS NOT NULL AND created_at < ?1",
            [created_before.to_rfc3339()],
        )?;
        if let Some(buffer) = self.buffer_transcript()? {
            if buffer.created_at < created_before {
                paths.extend(buffer.audio_path);
            }
        }
        paths.retain(|path| Path::new(path).parent() == Some(clips_dir));
        paths.sort();
        paths.dedup();
        Ok(paths)
    }

    /// Rebuilds the database file so space freed by deletions is returned to
    /// the disk and no deleted text survives in the file.
    pub fn vacuum(&self) -> Result<(), CommandError> {
        self.conn
            .execute_batch("VACUUM")
            .map_err(CommandError::database)
    }

    /// The Last Transcript Buffer as stored, if any and readable.
    pub(crate) fn buffer_transcript(&self) -> Result<Option<Transcript>, CommandError> {
        let Some(value) = self.get_setting_value(LAST_TRANSCRIPT_BUFFER_KEY)? else {
            return Ok(None);
        };
        if value.trim().is_empty() {
            return Ok(None);
        }
        Ok(serde_json::from_str::<Transcript>(&value).ok())
    }

    /// Audio-clip paths matched by `sql` (which must select exactly the
    /// audio_path column), collected before their rows are deleted.
    fn clip_paths<P: rusqlite::Params>(
        &self,
        sql: &str,
        params: P,
    ) -> Result<Vec<String>, CommandError> {
        let mut stmt = self.conn.prepare(sql).map_err(CommandError::database)?;
        let rows = stmt
            .query_map(params, |row| row.get(0))
            .map_err(CommandError::database)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(CommandError::database)
    }

    pub fn whats_new_seen_version(&self) -> Result<Option<String>, CommandError> {
        self.get_setting_value(WHATS_NEW_SEEN_KEY)
    }

    pub fn set_whats_new_seen_version(&self, version: &str) -> Result<(), CommandError> {
        self.upsert_setting(WHATS_NEW_SEEN_KEY, version)
    }

    /// The version in which the "Scribe for macOS and Linux is paused"
    /// notice was closed, or `None` while it has never been closed.
    pub fn platform_paused_notice_seen_version(&self) -> Result<Option<String>, CommandError> {
        self.get_setting_value(PLATFORM_PAUSED_SEEN_KEY)
    }

    pub fn set_platform_paused_notice_seen_version(
        &self,
        version: &str,
    ) -> Result<(), CommandError> {
        self.upsert_setting(PLATFORM_PAUSED_SEEN_KEY, version)
    }

    /// True once settings have been saved at least once (any install that
    /// has been used), false on a fresh install that still runs on defaults.
    pub fn has_saved_settings(&self) -> Result<bool, CommandError> {
        Ok(self.get_setting_value(SETTINGS_KEY)?.is_some())
    }

    fn get_setting_value(&self, key: &str) -> Result<Option<String>, CommandError> {
        self.conn
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .optional()
            .map_err(CommandError::database)
    }

    fn upsert_setting(&self, key: &str, value: &str) -> Result<(), CommandError> {
        self.conn
            .execute(
                "INSERT INTO settings (key, value, updated_at)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET
                    value = excluded.value,
                    updated_at = excluded.updated_at",
                params![key, value, Utc::now().to_rfc3339()],
            )
            .map_err(CommandError::database)?;

        Ok(())
    }
}

/// The schema version this build writes, stored in `PRAGMA user_version`.
/// Versions 1 to 4 are the four files in `migrations/`; a later migration gets
/// the next number and an entry in [`LATER_MIGRATIONS`].
const SCHEMA_VERSION: i32 = 7;

/// Migrations after the version-4 baseline, as `(version, sql)`. Each runs in
/// its own transaction together with the `user_version` bump, so an
/// interrupted migration rolls back and runs again on the next launch.
const LATER_MIGRATIONS: &[(i32, &str)] = &[
    (5, RECORDING_TIMES_MIGRATION),
    (6, ASSISTANTS_MIGRATION),
    (7, DEVICE_NOTES_MIGRATION),
];

/// Brings the database up to [`SCHEMA_VERSION`].
///
/// Databases from before versioning have `user_version` 0 and any subset of
/// the columns from migrations 2 to 4 (an interrupted multi-statement
/// migration could leave some added and some missing), so the baseline checks
/// each column instead of trusting an error message, adds only what is
/// missing, and stamps version 4, all in one transaction. Several Scribes may
/// open the file at once ([`upgrade_to`]).
fn apply_migrations(conn: &Connection) -> Result<(), CommandError> {
    // WAL keeps readers and the writer from blocking each other and survives a
    // crash mid-write; secure_delete overwrites deleted rows so cleared text
    // does not linger in free pages. Both are per-connection or persistent
    // settings that are safe to repeat on every open. In-memory databases
    // report "memory" for the journal mode, which is fine.
    conn.pragma_update(None, "journal_mode", "WAL")
        .map_err(CommandError::database)?;
    conn.pragma_update(None, "secure_delete", "ON")
        .map_err(CommandError::database)?;
    conn.busy_timeout(BUSY_TIMEOUT)
        .map_err(CommandError::database)?;

    let version = schema_version(conn).map_err(CommandError::database)?;
    if version > SCHEMA_VERSION {
        // A newer Scribe wrote this database and the user went back to an older
        // build. Leave the schema alone rather than guess.
        log::warn!(
            "Database schema version {} is newer than this build ({}); opening it as is",
            version,
            SCHEMA_VERSION
        );
        return Ok(());
    }

    upgrade_to(conn, 4, |tx| {
        tx.execute_batch(INITIAL_MIGRATION)?;
        for migration in [
            AUDIO_CLIPS_MIGRATION,
            NOTES_MIGRATION,
            NOTE_ANALYSIS_MIGRATION,
        ] {
            for (table, column, statement) in add_column_statements(migration) {
                if !has_column(tx, table, column)? {
                    tx.execute_batch(statement)?;
                }
            }
        }
        Ok(())
    })?;
    for (target, sql) in LATER_MIGRATIONS {
        upgrade_to(conn, *target, |tx| tx.execute_batch(sql))?;
    }
    Ok(())
}

fn schema_version(conn: &Connection) -> rusqlite::Result<i32> {
    conn.pragma_query_value(None, "user_version", |row| row.get(0))
}

/// Does `work` and stamps version `target`, unless the database is there
/// already. A database that is up to date is not written to.
fn upgrade_to(
    conn: &Connection,
    target: i32,
    work: impl FnOnce(&Connection) -> rusqlite::Result<()>,
) -> Result<(), CommandError> {
    if schema_version(conn).map_err(CommandError::database)? >= target {
        return Ok(());
    }
    let mut upgraded_from = None;
    run_in_transaction(conn, |tx| {
        // Read again now that no one else can write: another Scribe that
        // opened the file at the same time may have done this step.
        let version = schema_version(tx)?;
        if version >= target {
            return Ok(());
        }
        work(tx)?;
        tx.pragma_update(None, "user_version", target)?;
        upgraded_from = Some(version);
        Ok(())
    })?;
    if let Some(version) = upgraded_from.filter(|version| *version > 0) {
        log::info!("Upgraded database schema from version {version} to {target}");
    }
    Ok(())
}

fn run_in_transaction(
    conn: &Connection,
    work: impl FnOnce(&Connection) -> rusqlite::Result<()>,
) -> Result<(), CommandError> {
    conn.execute_batch("BEGIN IMMEDIATE")
        .map_err(CommandError::database)?;
    match work(conn) {
        Ok(()) => conn.execute_batch("COMMIT").map_err(CommandError::database),
        Err(error) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(CommandError::database(error))
        }
    }
}

/// Splits a migration made of `ALTER TABLE <table> ADD COLUMN <column> ...;`
/// statements into `(table, column, statement)` triples.
fn add_column_statements(migration: &str) -> Vec<(&str, &str, &str)> {
    migration
        .split(';')
        .map(str::trim)
        .filter(|statement| !statement.is_empty())
        .filter_map(|statement| {
            let words: Vec<&str> = statement.split_whitespace().collect();
            match words.as_slice() {
                ["ALTER", "TABLE", table, "ADD", "COLUMN", column, ..] => {
                    Some((*table, *column, statement))
                }
                _ => None,
            }
        })
        .collect()
}

fn has_column(conn: &Connection, table: &str, column: &str) -> rusqlite::Result<bool> {
    let mut statement = conn.prepare(&format!("PRAGMA table_info({})", table))?;
    let names = statement.query_map([], |row| row.get::<_, String>(1))?;
    for name in names {
        if name? == column {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The first moment inside a window of `days`: what is older is past it.
pub(crate) fn window_start(days: u16) -> DateTime<Utc> {
    Utc::now() - chrono::Duration::days(i64::from(days))
}

/// Whether `transcript` is older than `window` keeps entries for.
pub fn past_window(transcript: &Transcript, window: Option<u16>) -> bool {
    window.is_some_and(|days| transcript.created_at < window_start(days))
}

/// The stored settings, when they read as a whole, hold together
/// (`AppSettings::validate`) and say how long dictations are kept. Else why
/// not, for the log.
fn read_settings(raw: &str) -> Result<AppSettings, String> {
    let settings: AppSettings =
        serde_json::from_str(raw).map_err(|error| CommandError::json_problem(&error))?;
    settings.validate().map_err(|error| error.to_string())?;
    // Every version saves it, so one that is missing was lost; reading it as
    // whatever a new install gets could delete by a choice nobody made. (The
    // value is written by serde, which puts a name in quotes and nothing
    // before the colon.) The audio timers may be missing: the settings are
    // then from before them (`AudioRetention::WithHistory`).
    if !raw.contains(&format!("\"{HISTORY_WINDOW}\"")) {
        return Err(format!("{HISTORY_WINDOW} is missing"));
    }
    Ok(settings)
}

/// The default settings where the stored ones cannot be read: with the
/// windows set to keep everything, since what the person chose is not known.
fn defaults_that_keep_everything() -> AppSettings {
    AppSettings {
        history_retention_days: None,
        notes_retention_days: None,
        history_audio_retention_days: AudioRetention::Forever,
        notes_audio_retention_days: AudioRetention::Forever,
        ..AppSettings::default()
    }
}

/// Reads stored settings field by field, keeping every field that deserializes
/// and holds (`AppSettings::validate`), and dropping the ones that don't.
/// Returns the settings, which always validate, and the names of the dropped
/// fields (`hotkeys.toggleDictation` for a nested one).
///
/// Fields absent from the stored value keep their serde defaults exactly as a
/// normal read would (so `defaultsVersion` stays 0 when missing and the
/// one-time defaults migrations still run). A value that is not a JSON object
/// at all falls back to full defaults. A window that is missing or was dropped
/// keeps everything, never a new install's default: an unreadable setting must
/// not start deleting the history. The same goes for an audio timer that was
/// dropped; a missing one follows the dictations' window.
fn lenient_settings(raw: &str) -> (AppSettings, Vec<String>) {
    use serde_json::{Map, Value};

    let Ok(Value::Object(stored)) = serde_json::from_str::<Value>(raw) else {
        return (defaults_that_keep_everything(), Vec::new());
    };
    let reads = |object: &Map<String, Value>| {
        serde_json::from_value::<AppSettings>(Value::Object(object.clone())).is_ok()
    };
    let defaults = serde_json::to_value(AppSettings::default()).unwrap_or(Value::Null);

    let mut kept = Map::new();
    let mut dropped = Vec::new();
    for (key, value) in stored {
        let single = Map::from_iter([(key.clone(), value.clone())]);
        if reads(&single) {
            kept.insert(key, value);
            continue;
        }
        // A nested object (hotkeys, the custom theme) may have just one bad
        // member: rebuild it on top of its defaults, keeping each member that
        // reads.
        if let (Value::Object(members), Some(Value::Object(base))) = (&value, defaults.get(&key)) {
            let mut repaired = base.clone();
            for (member, member_value) in members {
                let mut candidate = repaired.clone();
                candidate.insert(member.clone(), member_value.clone());
                let probe = Map::from_iter([(key.clone(), Value::Object(candidate.clone()))]);
                if reads(&probe) {
                    repaired = candidate;
                } else {
                    dropped.push(format!("{}.{}", key, member));
                }
            }
            let probe = Map::from_iter([(key.clone(), Value::Object(repaired.clone()))]);
            if reads(&probe) {
                kept.insert(key, Value::Object(repaired));
                continue;
            }
        }
        dropped.push(key);
    }
    // What reads may still not hold (a number only a newer version allows),
    // on its own or with the others: each field is added back only while the
    // whole does.
    let whole = |object: &Map<String, Value>| {
        serde_json::from_value::<AppSettings>(Value::Object(object.clone()))
            .ok()
            .filter(|settings| settings.validate().is_ok())
    };
    if whole(&kept).is_none() {
        let mut holds = Map::new();
        for (key, value) in kept {
            holds.insert(key.clone(), value);
            if whole(&holds).is_none() {
                holds.remove(&key);
                dropped.push(key);
            }
        }
        kept = holds;
    }
    for window in [HISTORY_WINDOW, NOTES_WINDOW] {
        if !kept.contains_key(window) {
            kept.insert(window.to_string(), Value::Null);
            if window == HISTORY_WINDOW && !dropped.iter().any(|name| name == window) {
                dropped.push(window.to_string());
            }
        }
    }
    // An audio timer that was there and could not be read keeps everything
    // too. One that is simply missing is from before they existed, and
    // follows the dictations' window.
    for window in AUDIO_WINDOWS {
        if dropped.iter().any(|name| name == window) {
            kept.insert(window.to_string(), Value::Null);
        }
    }
    let settings = whole(&kept).unwrap_or_else(defaults_that_keep_everything);
    (settings, dropped)
}

/// Removes saved clip files for transcripts that are being deleted. A clip
/// that is already gone is not an error.
fn remove_clip_files(paths: impl IntoIterator<Item = String>) {
    for path in paths {
        let _ = std::fs::remove_file(path);
    }
}

fn transcript_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Transcript> {
    let created_at: String = row.get(2)?;

    Ok(Transcript {
        id: row.get(0)?,
        text: row.get(1)?,
        created_at: DateTime::parse_from_rfc3339(&created_at)
            .map(|date| date.with_timezone(&Utc))
            .unwrap_or_else(|_| {
                NaiveDate::from_ymd_opt(1970, 1, 1)
                    .unwrap()
                    .and_hms_opt(0, 0, 0)
                    .unwrap()
                    .and_utc()
            }),
        duration_ms: row.get(3)?,
        word_count: row.get(4)?,
        character_count: row.get(5)?,
        model_id: row.get(6)?,
        language: row.get(7)?,
        output_mode: optional_enum_from_json(row.get(8)?),
        paste_method: optional_enum_from_json(row.get(9)?),
        transcription_latency_ms: row.get(10)?,
        audio_path: row.get(11)?,
        is_note: row.get::<_, Option<bool>>(12)?.unwrap_or(false),
        analysis: row.get(13)?,
        analysis_model: row.get(14)?,
        analysis_created_at: optional_date(row.get(15)?),
        started_at: optional_date(row.get(16)?),
        stopped_at: optional_date(row.get(17)?),
        utc_offset_minutes: row.get(18)?,
        origin: optional_enum_from_json(row.get(19)?),
        saved_by: row.get(20)?,
    })
}

/// GitHub takes `Alice/Notes` and `alice/notes` for one repository.
fn same_repo(one: &str, other: &str) -> bool {
    one.trim().eq_ignore_ascii_case(other.trim())
}

fn is_among(repos: &[String], repo: &str) -> bool {
    repos.iter().any(|other| same_repo(other, repo))
}

pub(crate) fn optional_date(value: Option<String>) -> Option<DateTime<Utc>> {
    let date = DateTime::parse_from_rfc3339(&value?).ok()?;
    Some(date.with_timezone(&Utc))
}

fn write_restored_transcript(
    connection: &Connection,
    transcript: &Transcript,
    replace: bool,
) -> rusqlite::Result<usize> {
    // A backup from before Scribe kept recording times has none: the entry
    // here keeps its own. All three or none, never some of each.
    let times = transcript.recording_times();
    let sql = if replace {
        "UPDATE transcripts SET
            text = ?2, created_at = ?3, duration_ms = ?4,
            word_count = ?5, character_count = ?6, model_id = ?7,
            language = ?8, output_mode = ?9, paste_method = ?10,
            transcription_latency_ms = ?11, is_note = ?12,
            analysis = ?13, analysis_model = ?14,
            analysis_created_at = ?15,
            started_at = COALESCE(?16, started_at),
            stopped_at = COALESCE(?17, stopped_at),
            utc_offset_minutes = COALESCE(?18, utc_offset_minutes),
            origin = COALESCE(?19, origin),
            saved_by = COALESCE(?20, saved_by)
         WHERE id = ?1"
    } else {
        "INSERT INTO transcripts (
            id, text, created_at, duration_ms, word_count,
            character_count, model_id, language, output_mode,
            paste_method, transcription_latency_ms, audio_path,
            is_note, analysis, analysis_model, analysis_created_at,
            started_at, stopped_at, utc_offset_minutes, origin, saved_by
         ) VALUES (
            ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11,
            NULL, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20
         )"
    };
    connection.execute(
        sql,
        params![
            &transcript.id,
            &transcript.text,
            transcript.created_at.to_rfc3339(),
            transcript.duration_ms,
            transcript.word_count,
            transcript.character_count,
            transcript.model_id.as_deref(),
            transcript.language.as_deref(),
            transcript.output_mode.as_ref().map(enum_to_json_string),
            transcript.paste_method.as_ref().map(enum_to_json_string),
            transcript.transcription_latency_ms,
            transcript.is_note,
            transcript.analysis.as_deref(),
            transcript.analysis_model.as_deref(),
            transcript
                .analysis_created_at
                .as_ref()
                .map(|date| date.to_rfc3339()),
            times.map(|times| times.started_at.to_rfc3339()),
            times.map(|times| times.stopped_at.to_rfc3339()),
            times.map(|times| times.utc_offset_minutes),
            transcript.origin.as_ref().map(enum_to_json_string),
            transcript.saved_by.as_deref(),
        ],
    )
}

fn model_record_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ModelRecord> {
    let status: String = row.get(5)?;
    let downloaded_at: Option<String> = row.get(8)?;

    Ok(ModelRecord {
        id: row.get(0)?,
        name: row.get(1)?,
        filename: row.get(2)?,
        local_path: row.get(3)?,
        size_bytes: row
            .get::<_, Option<i64>>(4)?
            .map(|value| value.max(0) as u64),
        status: ModelStatus::from_db_value(&status),
        checksum: row.get(6)?,
        selected: row.get::<_, i64>(7)? != 0,
        downloaded_at: downloaded_at.and_then(|date| {
            DateTime::parse_from_rfc3339(&date)
                .ok()
                .map(|date| date.with_timezone(&Utc))
        }),
    })
}

fn enum_to_json_string<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(ToOwned::to_owned))
        .unwrap_or_default()
}

pub(crate) fn optional_enum_from_json<T>(value: Option<String>) -> Option<T>
where
    T: serde::de::DeserializeOwned,
{
    value.and_then(|value| serde_json::from_value(serde_json::Value::String(value)).ok())
}

pub(crate) fn escape_like_query(query: &str) -> String {
    query
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

/// Whether something dated `at` was made after the user agreed to a clear at
/// `confirmed`, so the clear must leave it. A date still to come is a
/// mistaken clock's or an imported entry's, not a new dictation's: a clear
/// takes those too.
pub(crate) fn made_since(at: DateTime<Utc>, confirmed: DateTime<Utc>) -> bool {
    at > confirmed && at <= Utc::now()
}

fn transcript_not_found(id: &str) -> CommandError {
    CommandError::new(
        "transcript_not_found",
        format!("Transcript {} was not found in local history.", id),
    )
}

fn average_for(total: Option<i64>, count: u32) -> Option<f64> {
    if count == 0 {
        None
    } else {
        Some(total.unwrap_or_default() as f64 / count as f64)
    }
}

/// The error for a transcript whose audio clip is gone or was never saved.
pub fn transcript_audio_missing() -> CommandError {
    CommandError::new(
        "transcript_audio_missing",
        "No audio clip is available for this transcript. It may have been deleted, or the dictation was recorded while clip saving was off.",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync_history::SyncSource;
    use crate::transcript::Transcript;
    use crate::transcript::TranscriptOrigin;
    use chrono::Duration;

    fn transcript_with_text(text: &str) -> Transcript {
        Transcript::new_last_buffer(
            text,
            Some(1200),
            Some("small.en-q5_1".to_string()),
            Some("en".to_string()),
        )
        .unwrap()
    }

    /// The macOS and Linux paused notice remembers the version it was
    /// closed in, under its own key, so saving settings never clears it.
    #[test]
    fn platform_paused_notice_is_remembered_apart_from_settings() {
        let db = Database::in_memory().unwrap();
        assert_eq!(db.platform_paused_notice_seen_version().unwrap(), None);
        db.set_platform_paused_notice_seen_version("0.20.1")
            .unwrap();
        db.save_settings(&AppSettings::default()).unwrap();
        assert_eq!(
            db.platform_paused_notice_seen_version().unwrap().as_deref(),
            Some("0.20.1")
        );
        assert_eq!(db.whats_new_seen_version().unwrap(), None);
    }

    #[test]
    fn github_sync_activity_round_trips_and_corruption_is_non_fatal() {
        let db = Database::in_memory().unwrap();
        let activity = GitHubSyncActivity {
            completed_at: Utc::now(),
            outcome: SyncOutcome::Error,
            source: SyncSource::Automatic,
            repo: "alice/notes".into(),
            synced_items: 2,
            files_written: 1,
            error_code: Some("github_sync_failed".into()),
            error_message: Some("Network unavailable".into()),
        };

        db.save_github_sync_activity(&activity).unwrap();
        assert_eq!(db.get_github_sync_activity().unwrap(), Some(activity));

        db.clear_github_sync_activity().unwrap();
        assert_eq!(db.get_github_sync_activity().unwrap(), None);

        db.upsert_setting(GITHUB_SYNC_ACTIVITY_KEY, "not json")
            .unwrap();
        assert_eq!(db.get_github_sync_activity().unwrap(), None);
    }

    #[test]
    fn restore_skips_conflicts_and_inserts_new_rows_atomically() {
        let mut db = Database::in_memory().unwrap();
        let existing = transcript_with_text("local copy");
        db.save_last_transcript(&existing).unwrap();
        let mut conflicting = existing.clone();
        conflicting.text = "backup copy".into();
        let new = transcript_with_text("new from backup");

        assert_eq!(
            db.count_existing_transcripts(&[conflicting.clone(), new.clone()])
                .unwrap(),
            1
        );
        let report = db
            .restore_transcripts(&[conflicting, new.clone()], false)
            .unwrap();

        assert_eq!(
            report,
            ImportReport {
                imported: 1,
                skipped: 1,
                replaced: 0,
            }
        );
        assert_eq!(
            db.get_transcript_by_id(&existing.id).unwrap(),
            Some(existing)
        );
        assert_eq!(db.get_transcript_by_id(&new.id).unwrap(), Some(new));
    }

    #[test]
    fn explicit_restore_replacement_preserves_local_audio() {
        let mut db = Database::in_memory().unwrap();
        let mut existing = transcript_with_text("local copy");
        existing.audio_path = Some("C:\\local\\clip.wav".into());
        db.save_last_transcript(&existing).unwrap();
        let mut replacement = existing.clone();
        replacement.text = "backup copy".into();
        replacement.audio_path = None;

        let report = db.restore_transcripts(&[replacement], true).unwrap();
        let restored = db.get_transcript_by_id(&existing.id).unwrap().unwrap();

        assert_eq!(report.imported, 0);
        assert_eq!(report.replaced, 1);
        assert_eq!(restored.text, "backup copy");
        assert_eq!(restored.audio_path, existing.audio_path);
    }

    #[test]
    fn notes_only_search_filters_regular_transcripts() {
        let db = Database::in_memory().unwrap();
        db.save_last_transcript(&transcript_with_text("regular dictation"))
            .unwrap();
        let mut note = transcript_with_text("note to self");
        note.is_note = true;
        db.save_last_transcript(&note).unwrap();

        let notes = db
            .search_transcripts(None, true, None, None, TranscriptSort::default(), 10, 0)
            .unwrap();
        assert_eq!(notes.total, 1);
        assert_eq!(notes.transcripts[0].text, "note to self");
        assert!(notes.transcripts[0].is_note);

        let all = db
            .search_transcripts(None, false, None, None, TranscriptSort::default(), 10, 0)
            .unwrap();
        assert_eq!(all.total, 2);

        let queried = db
            .search_transcripts(
                Some("note"),
                true,
                None,
                None,
                TranscriptSort::default(),
                10,
                0,
            )
            .unwrap();
        assert_eq!(queried.total, 1);
    }

    #[test]
    fn dictation_only_search_excludes_notes() {
        let db = Database::in_memory().unwrap();
        db.save_last_transcript(&transcript_with_text("regular dictation"))
            .unwrap();
        let mut note = transcript_with_text("note to self");
        note.is_note = true;
        db.save_last_transcript(&note).unwrap();

        let dictations = db.search_dictation_transcripts(10, 0).unwrap();
        assert_eq!(dictations.total, 1);
        assert_eq!(dictations.transcripts[0].text, "regular dictation");
        assert!(!dictations.transcripts[0].is_note);
    }

    #[test]
    fn clearing_and_retention_preserve_notes() {
        let db = Database::in_memory().unwrap();
        db.save_last_transcript(&transcript_with_text("regular dictation"))
            .unwrap();
        let mut note = transcript_with_text("note to self");
        note.is_note = true;
        db.save_last_transcript(&note).unwrap();

        // Clearing transcript history removes the dictation row but keeps the note.
        db.clear_transcript_history().unwrap();
        let remaining = db
            .search_transcripts(None, false, None, None, TranscriptSort::default(), 10, 0)
            .unwrap();
        assert_eq!(
            remaining.total, 1,
            "note must survive clear_transcript_history"
        );
        assert!(remaining.transcripts[0].is_note);

        // clear_notes then removes the note.
        db.clear_notes().unwrap();
        let after = db
            .search_transcripts(None, false, None, None, TranscriptSort::default(), 10, 0)
            .unwrap();
        assert_eq!(after.total, 0);
    }

    /// Clearing the history, the notes or the last transcript takes the
    /// whole backup from before the native switch with it (it holds that
    /// text too).
    #[test]
    fn clearing_removes_the_whole_backup_from_before_the_native_switch() {
        use crate::before_native::{FOLDER, STATE_FILE};
        type Action = Box<dyn Fn(&Database)>;
        let actions: Vec<(&str, Action)> = vec![
            (
                "clear history",
                Box::new(|db: &Database| db.clear_transcript_history().unwrap()),
            ),
            (
                "clear notes",
                Box::new(|db: &Database| db.clear_notes().unwrap()),
            ),
            (
                "clear the last transcript",
                Box::new(|db: &Database| db.clear_last_transcript().unwrap()),
            ),
        ];
        for (name, action) in actions {
            let dir = tempfile::tempdir().unwrap();
            let db = Database::open(dir.path().join("scribe.sqlite3")).unwrap();
            let copy = dir.path().join(FOLDER).join("scribe.sqlite3");
            std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
            std::fs::write(&copy, b"a copy").unwrap();
            // Windows that remove nothing leave it alone.
            db.enforce_history_retention(Some(30)).unwrap();
            db.enforce_notes_retention(Some(30)).unwrap();
            crate::before_native::settle();
            assert!(copy.exists(), "{name}: an empty trim removed it");
            action(&db);
            assert!(!copy.exists(), "{name}");
            assert!(!dir.path().join(FOLDER).exists(), "{name}");
            let state = std::fs::read_to_string(dir.path().join(STATE_FILE)).unwrap();
            assert!(state.contains("removed"), "{name}: {state}");
        }
        // A database that names no folder touches none.
        let db = Database::in_memory().unwrap();
        db.clear_transcript_history().unwrap();
    }

    /// A data folder as the switch leaves it: a database with a dictation
    /// from 45 days ago and one from 5 days ago (the newer is the last
    /// transcript), and the backup taken of it.
    fn switched() -> (tempfile::TempDir, Database, Transcript, Transcript) {
        let dir = tempfile::tempdir().unwrap();
        let db = keeping_everything(dir.path());
        let mut old = transcript_with_text("forty five days old secret words");
        old.created_at = Utc::now() - Duration::days(45);
        db.save_last_transcript(&old).unwrap();
        let mut new = transcript_with_text("five days old kept words");
        new.created_at = Utc::now() - Duration::days(5);
        db.save_last_transcript(&new).unwrap();
        assert_eq!(
            crate::before_native::at_start(dir.path(), "0.21.0", std::time::SystemTime::now()),
            crate::before_native::Outcome::Taken
        );
        (dir, db, old, new)
    }

    /// A database whose windows keep everything, so a save does not trim
    /// the old rows a test sets up (the tests trim with a window of their
    /// own).
    fn keeping_everything(dir: &Path) -> Database {
        let db = Database::open(dir.join("scribe.sqlite3")).unwrap();
        let settings = AppSettings {
            history_retention_days: None,
            notes_retention_days: None,
            ..AppSettings::default()
        };
        db.save_settings(&settings).unwrap();
        db
    }

    fn copy_of(dir: &Path) -> std::path::PathBuf {
        dir.join(crate::before_native::FOLDER)
            .join("scribe.sqlite3")
    }

    /// The texts in the backup, after checking it is one sound file.
    fn copy_texts(dir: &Path) -> Vec<String> {
        let copy = copy_of(dir);
        for suffix in ["-wal", "-shm", "-journal"] {
            let mut name = copy.as_os_str().to_owned();
            name.push(suffix);
            assert!(
                !std::path::PathBuf::from(name).exists(),
                "{suffix} beside the copy"
            );
        }
        let conn =
            Connection::open_with_flags(&copy, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let check: String = conn
            .query_row("PRAGMA quick_check", [], |row| row.get(0))
            .unwrap();
        assert_eq!(check, "ok");
        let mut statement = conn
            .prepare("SELECT text FROM transcripts ORDER BY created_at")
            .unwrap();
        let texts = statement
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        texts
    }

    /// Whether `text` is anywhere in the backup's bytes (free pages too).
    fn copy_holds(dir: &Path, text: &str) -> bool {
        let bytes = std::fs::read(copy_of(dir)).unwrap();
        bytes
            .windows(text.len())
            .any(|window| window == text.as_bytes())
    }

    /// The history window's trim trims the backup the same way: with a
    /// 30-day window it keeps the newer dictation and loses the older, whose
    /// text is gone from the file's bytes, and it stays one sound file that
    /// is still kept.
    #[test]
    fn the_history_window_trims_the_backup_row_by_row() {
        let (dir, db, old, new) = switched();
        assert!(copy_holds(dir.path(), &old.text));
        db.enforce_history_retention(Some(30)).unwrap();
        crate::before_native::settle();
        assert_eq!(copy_texts(dir.path()), std::slice::from_ref(&new.text));
        assert!(!copy_holds(dir.path(), &old.text));
        assert!(crate::before_native::info(dir.path()).is_some());
        // A trim that removes nothing more leaves the file as it is.
        let before = std::fs::read(copy_of(dir.path())).unwrap();
        db.enforce_history_retention(Some(30)).unwrap();
        crate::before_native::settle();
        assert_eq!(std::fs::read(copy_of(dir.path())).unwrap(), before);
    }

    #[test]
    fn the_notes_window_trims_the_backups_notes() {
        let dir = tempfile::tempdir().unwrap();
        let db = keeping_everything(dir.path());
        let mut old = transcript_with_text("an old private note");
        old.is_note = true;
        old.created_at = Utc::now() - Duration::days(45);
        db.save_last_transcript(&old).unwrap();
        let mut new = transcript_with_text("a recent note");
        new.is_note = true;
        db.save_last_transcript(&new).unwrap();
        crate::before_native::at_start(dir.path(), "0.21.0", std::time::SystemTime::now());
        db.enforce_notes_retention(Some(30)).unwrap();
        crate::before_native::settle();
        assert_eq!(copy_texts(dir.path()), std::slice::from_ref(&new.text));
        assert!(!copy_holds(dir.path(), &old.text));
    }

    /// Deleting one entry, editing one, and a restore that replaces one each
    /// take that entry out of the backup, text and all (the last transcript
    /// buffer's copy too); the rest stays.
    #[test]
    fn deleting_editing_or_replacing_an_entry_takes_it_out_of_the_backup() {
        // Delete.
        let (dir, db, old, new) = switched();
        db.delete_transcript(&new.id).unwrap();
        assert_eq!(copy_texts(dir.path()), std::slice::from_ref(&old.text));
        assert!(!copy_holds(dir.path(), &new.text));

        // Edit: the old text goes, and the new text is never added.
        let (dir, db, old, new) = switched();
        db.update_transcript(&old.id, "edited words").unwrap();
        assert_eq!(copy_texts(dir.path()), std::slice::from_ref(&new.text));
        assert!(!copy_holds(dir.path(), &old.text));
        assert!(!copy_holds(dir.path(), "edited words"));

        // A restore that replaces the newer entry.
        let (dir, mut db, old, new) = switched();
        let mut restored = new.clone();
        restored.text = "restored words".into();
        let report = db.restore_transcripts(&[restored], true).unwrap();
        assert_eq!(report.replaced, 1);
        assert_eq!(copy_texts(dir.path()), std::slice::from_ref(&old.text));
        assert!(!copy_holds(dir.path(), &new.text));
        // One that only adds leaves the backup as it is.
        let before = std::fs::read(copy_of(dir.path())).unwrap();
        let added = transcript_with_text("an added entry");
        db.restore_transcripts(&[added], true).unwrap();
        assert_eq!(std::fs::read(copy_of(dir.path())).unwrap(), before);
    }

    /// A backup that cannot be edited is removed whole, and "removed" is
    /// recorded: privacy before keeping it.
    #[test]
    fn a_backup_that_cannot_be_edited_is_removed_whole() {
        let (dir, db, _, new) = switched();
        std::fs::write(copy_of(dir.path()), b"no longer a database").unwrap();
        db.delete_transcript(&new.id).unwrap();
        assert!(!copy_of(dir.path()).exists());
        assert!(!dir.path().join(crate::before_native::FOLDER).exists());
        let state =
            std::fs::read_to_string(dir.path().join(crate::before_native::STATE_FILE)).unwrap();
        assert!(state.contains("removed"), "{state}");
    }

    /// With no backup, the history's removals write nothing for it.
    #[test]
    fn no_backup_means_no_file_is_made() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(dir.path().join("scribe.sqlite3")).unwrap();
        let mut old = transcript_with_text("old");
        old.created_at = Utc::now() - Duration::days(45);
        db.save_last_transcript(&old).unwrap();
        let one = transcript_with_text("one");
        db.save_last_transcript(&one).unwrap();
        db.update_transcript(&one.id, "two").unwrap();
        db.delete_transcript(&one.id).unwrap();
        db.enforce_history_retention(Some(30)).unwrap();
        crate::before_native::settle();
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| !name.starts_with("scribe.sqlite3"))
            .collect();
        assert!(names.is_empty(), "{names:?}");
    }

    #[test]
    fn history_retention_clears_an_expired_last_transcript_buffer() {
        let db = Database::in_memory().unwrap();
        let mut old = transcript_with_text("months-old dictation");
        old.created_at = Utc::now() - Duration::days(45);
        db.save_last_transcript_with_history(&old, false).unwrap();
        assert!(db.get_last_transcript().unwrap().is_some());

        db.enforce_history_retention(Some(30)).unwrap();
        assert!(
            db.get_last_transcript().unwrap().is_none(),
            "an expired dictation must not stay pasteable from the buffer"
        );

        let fresh = transcript_with_text("fresh dictation");
        db.save_last_transcript_with_history(&fresh, false).unwrap();
        db.enforce_history_retention(Some(30)).unwrap();
        assert_eq!(db.get_last_transcript().unwrap().unwrap().id, fresh.id);
    }

    #[test]
    fn notes_retention_prunes_old_notes_and_spares_transcripts() {
        let db = Database::in_memory().unwrap();

        // An old note, an old dictation transcript, and a fresh note. Save all
        // three first, then back-date the two "old" rows directly — back-dating
        // before the last save would let that save's transcript-retention sweep
        // purge the aged transcript prematurely, were a window set.
        let mut old_note = transcript_with_text("old note");
        old_note.is_note = true;
        db.save_last_transcript(&old_note).unwrap();
        let old_tx = transcript_with_text("old transcript");
        db.save_last_transcript(&old_tx).unwrap();
        let mut fresh_note = transcript_with_text("fresh note");
        fresh_note.is_note = true;
        db.save_last_transcript(&fresh_note).unwrap();
        for id in [&old_note.id, &old_tx.id] {
            db.conn
                .execute(
                    "UPDATE transcripts SET created_at = ?2 WHERE id = ?1",
                    params![id, (Utc::now() - Duration::days(45)).to_rfc3339()],
                )
                .unwrap();
        }

        // Notes retention removes only the aged note; the aged transcript stays.
        db.enforce_notes_retention(Some(30)).unwrap();
        let notes = db
            .search_transcripts(None, true, None, None, TranscriptSort::default(), 10, 0)
            .unwrap();
        assert_eq!(notes.total, 1, "only the fresh note should remain");
        assert_eq!(notes.transcripts[0].id, fresh_note.id);
        assert!(
            db.get_transcript_by_id(&old_tx.id).unwrap().is_some(),
            "notes retention must not touch dictation transcripts"
        );

        // Transcript retention is the mirror: it removes the aged transcript and
        // leaves notes (even ones older than its window) intact.
        db.enforce_history_retention(Some(30)).unwrap();
        assert!(db.get_transcript_by_id(&old_tx.id).unwrap().is_none());
        assert!(db.get_transcript_by_id(&fresh_note.id).unwrap().is_some());
    }

    #[test]
    fn note_analysis_round_trips_and_replaces() {
        let db = Database::in_memory().unwrap();
        let mut note = transcript_with_text("remember to file taxes");
        note.is_note = true;
        db.save_last_transcript(&note).unwrap();

        let saved = db
            .save_note_analysis(&note.id, "Summary.\n- File taxes", "qwen2.5-7b")
            .unwrap();
        assert_eq!(saved.analysis.as_deref(), Some("Summary.\n- File taxes"));
        assert_eq!(saved.analysis_model.as_deref(), Some("qwen2.5-7b"));
        assert!(saved.analysis_created_at.is_some());

        // Re-running replaces the stored analysis.
        let replaced = db
            .save_note_analysis(&note.id, "New summary.", "llama-3.1-8b")
            .unwrap();
        assert_eq!(replaced.analysis.as_deref(), Some("New summary."));
        assert_eq!(replaced.analysis_model.as_deref(), Some("llama-3.1-8b"));

        // The analysis comes back through the search path too.
        let result = db
            .search_transcripts(None, true, None, None, TranscriptSort::default(), 10, 0)
            .unwrap();
        assert_eq!(
            result.transcripts[0].analysis.as_deref(),
            Some("New summary.")
        );

        assert!(db.save_note_analysis("tx_missing", "x", "y").is_err());
    }

    /// The candidates for the start-up repair are the clips in the clips
    /// folder of transcripts made before the cut-off (History and the Last
    /// Transcript Buffer), each once; a path outside the folder and a newer
    /// transcript are left out. Forgetting one clears it in both places
    /// and leaves the others, and no file is touched.
    #[test]
    fn clip_references_before_lists_only_older_clips_in_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let clips = dir.path().join("clips");
        std::fs::create_dir_all(&clips).unwrap();
        let db = Database::in_memory().unwrap();
        let with_clip = |text: &str, path: std::path::PathBuf, age_minutes: i64| {
            let mut transcript = transcript_with_text(text);
            transcript.created_at = Utc::now() - Duration::minutes(age_minutes);
            transcript.audio_path = Some(path.to_string_lossy().into_owned());
            transcript
        };
        let missing = with_clip("missing", clips.join("missing.wav"), 10);
        let present_path = clips.join("present.wav");
        std::fs::write(&present_path, b"RIFF").unwrap();
        let present = with_clip("present", present_path.clone(), 10);
        let outside = with_clip("outside", dir.path().join("elsewhere.wav"), 10);
        let newer = with_clip("newer", clips.join("moving.wav"), 0);
        for transcript in [&present, &outside, &newer] {
            db.save_last_transcript(transcript).unwrap();
        }
        // The missing one last: it is the Last Transcript Buffer too.
        db.save_last_transcript(&missing).unwrap();

        let cut_off = Utc::now() - Duration::minutes(5);
        let mut expected = vec![
            missing.audio_path.clone().unwrap(),
            present.audio_path.clone().unwrap(),
        ];
        expected.sort();
        assert_eq!(
            db.clip_references_before(&clips, cut_off).unwrap(),
            expected
        );
        db.forget_clip(missing.audio_path.as_deref().unwrap())
            .unwrap();

        let audio = |transcript: &Transcript| {
            db.get_transcript_by_id(&transcript.id)
                .unwrap()
                .unwrap()
                .audio_path
        };
        assert_eq!(audio(&missing), None);
        assert_eq!(db.get_last_transcript().unwrap().unwrap().audio_path, None);
        assert_eq!(audio(&present), present.audio_path);
        assert_eq!(audio(&outside), outside.audio_path);
        assert_eq!(audio(&newer), newer.audio_path);
        assert!(present_path.is_file());
    }

    /// A transcript plus a real on-disk clip file (the transcript id keeps
    /// the path unique across parallel tests).
    fn transcript_with_clip(text: &str) -> (Transcript, std::path::PathBuf) {
        let mut transcript = transcript_with_text(text);
        let clip_path = std::env::temp_dir().join(format!("{}.wav", transcript.id));
        std::fs::write(&clip_path, b"RIFF").unwrap();
        transcript.audio_path = Some(clip_path.to_string_lossy().into_owned());
        (transcript, clip_path)
    }

    fn user_version(conn: &Connection) -> i32 {
        conn.pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap()
    }

    fn transcript_columns(conn: &Connection) -> Vec<String> {
        let mut statement = conn.prepare("PRAGMA table_info(transcripts)").unwrap();
        let names = statement
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        names
    }

    /// Builds a database file the way an older Scribe left it: migrations up
    /// to `applied` (1 to 4) run with no user_version, plus optionally only the
    /// first statement of 004, as an interrupted batch would leave it.
    fn historic_db(path: &Path, applied: usize, partial_004: bool) {
        let conn = Connection::open(path).unwrap();
        let migrations = [
            INITIAL_MIGRATION,
            AUDIO_CLIPS_MIGRATION,
            NOTES_MIGRATION,
            NOTE_ANALYSIS_MIGRATION,
        ];
        for migration in &migrations[..applied] {
            conn.execute_batch(migration).unwrap();
        }
        if partial_004 {
            conn.execute_batch("ALTER TABLE transcripts ADD COLUMN analysis TEXT;")
                .unwrap();
        }
        conn.execute(
            "INSERT INTO transcripts (id, text, created_at, word_count, character_count) \
             VALUES ('old', 'kept text', '2026-06-12T00:00:00+00:00', 2, 9)",
            [],
        )
        .unwrap();
        assert_eq!(user_version(&conn), 0);
    }

    #[test]
    fn opens_databases_at_every_historic_schema_shape() {
        let cases = [(1, false), (2, false), (3, false), (3, true), (4, false)];
        for (applied, partial) in cases {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("scribe.sqlite3");
            historic_db(&path, applied, partial);

            let db = Database::open(&path).unwrap();

            assert_eq!(
                user_version(&db.conn),
                SCHEMA_VERSION,
                "case {applied}/{partial}"
            );
            for column in [
                "audio_path",
                "is_note",
                "analysis",
                "analysis_model",
                "analysis_created_at",
                "started_at",
                "stopped_at",
                "utc_offset_minutes",
                "origin",
                "saved_by",
                "backup_after",
            ] {
                assert!(
                    transcript_columns(&db.conn)
                        .iter()
                        .any(|name| name == column),
                    "case {applied}/{partial} is missing {column}"
                );
            }
            let kept = db.get_transcript_by_id("old").unwrap().unwrap();
            assert_eq!(kept.text, "kept text");
            // When it was recorded is not known, and never made up.
            assert_eq!(kept.started_at, None);
            assert_eq!(kept.origin, None);
            drop(db);
            // Reopening a current database is a no-op.
            let db = Database::open(&path).unwrap();
            assert_eq!(user_version(&db.conn), SCHEMA_VERSION);
        }
    }

    fn with_times(text: &str) -> Transcript {
        let mut entry = Transcript::new_last_buffer(text, Some(2_000), None, None).unwrap();
        entry.started_at = Some("2026-07-01T06:30:00.250Z".parse().unwrap());
        entry.stopped_at = Some("2026-07-01T06:30:02.250Z".parse().unwrap());
        entry.utc_offset_minutes = Some(-420);
        entry.origin = Some(TranscriptOrigin::Spoken);
        entry
    }

    #[test]
    fn recording_times_survive_every_read_an_export_and_a_restore() {
        let db = Database::in_memory().unwrap();
        let entry = with_times("hello");
        db.save_last_transcript(&entry).unwrap();
        let entries = [
            db.get_transcript_by_id(&entry.id).unwrap().unwrap(),
            db.list_recent_transcripts(1).unwrap().remove(0),
            db.search_transcripts(None, false, None, None, TranscriptSort::NewestFirst, 1, 0)
                .unwrap()
                .transcripts
                .remove(0),
            db.search_dictation_transcripts(1, 0)
                .unwrap()
                .transcripts
                .remove(0),
            db.get_last_transcript().unwrap().unwrap(),
        ];
        for read in &entries {
            assert_eq!(*read, entry);
        }

        let exported = crate::export::to_json(&entries[..1]);
        let restored = crate::import::prepare_json(exported.as_bytes()).unwrap();
        let mut other = Database::in_memory().unwrap();
        other
            .restore_transcripts(&restored.transcripts, false)
            .unwrap();
        assert_eq!(
            other.get_transcript_by_id(&entry.id).unwrap(),
            Some(entry.clone())
        );

        // An export from before Scribe kept the times does not clear them.
        let mut older = entry.clone();
        older.started_at = None;
        older.stopped_at = None;
        older.utc_offset_minutes = None;
        older.origin = None;
        other.restore_transcripts(&[older], true).unwrap();
        assert_eq!(other.get_transcript_by_id(&entry.id).unwrap(), Some(entry));
    }

    #[test]
    fn a_restore_takes_the_recording_times_together_or_not_at_all() {
        let entry = with_times("hello");
        let mut elsewhere = entry.clone();
        elsewhere.started_at = Some("2026-07-02T09:00:00Z".parse().unwrap());
        elsewhere.stopped_at = Some("2026-07-02T09:00:05Z".parse().unwrap());
        elsewhere.utc_offset_minutes = Some(120);
        let times =
            |entry: &Transcript| (entry.started_at, entry.stopped_at, entry.utc_offset_minutes);

        let restore = |backup: &Transcript, replace: bool| {
            let mut db = Database::in_memory().unwrap();
            if replace {
                db.save_last_transcript(&entry).unwrap();
            }
            db.restore_transcripts(std::slice::from_ref(backup), replace)
                .unwrap();
            times(&db.get_transcript_by_id(&entry.id).unwrap().unwrap())
        };
        for replace in [true, false] {
            assert_eq!(restore(&elsewhere, replace), times(&elsewhere));
        }
        for missing in ["start", "stop", "offset"] {
            let mut partial = elsewhere.clone();
            match missing {
                "start" => partial.started_at = None,
                "stop" => partial.stopped_at = None,
                _ => partial.utc_offset_minutes = None,
            }
            assert_eq!(restore(&partial, true), times(&entry), "no {missing}");
            assert_eq!(restore(&partial, false), (None, None, None), "no {missing}");
        }
    }

    #[test]
    fn a_version_4_history_opens_with_every_entry_and_begins_counting() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scribe.sqlite3");
        historic_db(&path, 4, false);
        Connection::open(&path)
            .unwrap()
            .pragma_update(None, "user_version", 4)
            .unwrap();

        let db = Database::open(&path).unwrap();

        assert_eq!(user_version(&db.conn), SCHEMA_VERSION);
        assert!(db.get_transcript_by_id("old").unwrap().is_some());
        let uses = db.hotkey_uses(NaiveDate::MIN).unwrap();
        assert!(uses.days.is_empty());
        let since = uses.counted_since.unwrap();
        assert!((Utc::now() - since).num_minutes() < 5, "{since}");
        // An older Scribe on this file (a downgrade) names its own columns.
        db.conn
            .execute(
                "INSERT INTO transcripts (id, text, created_at, word_count, character_count)
                 VALUES ('older', 'text', '2026-07-01T00:00:00+00:00', 1, 4)",
                [],
            )
            .unwrap();
        assert!(db.get_transcript_by_id("older").unwrap().is_some());
        drop(db);
        let db = Database::open(&path).unwrap();
        assert_eq!(
            db.hotkey_uses(NaiveDate::MIN).unwrap().counted_since,
            Some(since)
        );
    }

    /// The history a version 5 Scribe leaves at `path`, with one entry that
    /// has everything version 5 keeps.
    fn version_5_history(path: &Path) -> Transcript {
        historic_db(path, 4, false);
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(RECORDING_TIMES_MIGRATION).unwrap();
        conn.pragma_update(None, "user_version", 5).unwrap();
        let entry = with_times("said on version 5");
        version_5_insert(&conn, &entry);
        entry
    }

    /// Saves an entry with the statement of version 5.
    fn version_5_insert(conn: &Connection, entry: &Transcript) {
        conn.execute(
            "INSERT INTO transcripts (
                id, text, created_at, duration_ms, word_count, character_count,
                model_id, language, output_mode, paste_method, transcription_latency_ms,
                audio_path, is_note, analysis, analysis_model, analysis_created_at,
                started_at, stopped_at, utc_offset_minutes, origin
             )
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, NULL, NULL, NULL, NULL, NULL, ?7, NULL, NULL,
                     NULL, ?8, ?9, ?10, 'spoken')",
            params![
                entry.id,
                entry.text,
                entry.created_at.to_rfc3339(),
                entry.duration_ms.map(|ms| ms as i64),
                entry.word_count,
                entry.character_count,
                entry.is_note,
                entry.started_at.map(|time| time.to_rfc3339()),
                entry.stopped_at.map(|time| time.to_rfc3339()),
                entry.utc_offset_minutes,
            ],
        )
        .unwrap();
    }

    #[test]
    fn a_version_5_history_opens_with_every_entry() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scribe.sqlite3");
        let entry = version_5_history(&path);

        let db = Database::open(&path).unwrap();

        assert_eq!(user_version(&db.conn), SCHEMA_VERSION);
        assert_eq!(db.get_transcript_by_id(&entry.id).unwrap(), Some(entry));
        let old = db.get_transcript_by_id("old").unwrap().unwrap();
        assert_eq!((old.text.as_str(), old.saved_by), ("kept text", None));
        assert!(db.held_backup_times().unwrap().is_empty());
        assert!(db.assistants().unwrap().is_empty());
        let suggestions: i64 = db
            .conn
            .query_row("SELECT COUNT(*) FROM suggestions", [], |row| row.get(0))
            .unwrap();
        assert_eq!(suggestions, 0);
    }

    /// Going back from version 6 to 5: version 5 leaves the schema alone and
    /// names its own columns, so its statements work, and nothing version 6
    /// keeps is lost for the next update.
    #[test]
    fn a_version_5_scribe_works_on_this_history() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scribe.sqlite3");
        let entry = version_5_history(&path);
        let held = "2026-12-28T12:10:00Z".parse().unwrap();
        let mut note = transcript_with_text("an assistant's note");
        note.is_note = true;
        note.origin = Some(TranscriptOrigin::Assistant);
        note.saved_by = Some("Claude".into());
        let db = Database::open(&path).unwrap();
        db.save_held_note(&note, held).unwrap();
        let (assistant, key) = db.add_assistant("Claude", Utc::now()).unwrap();
        drop(db);

        let conn = Connection::open(&path).unwrap();
        let during = with_times("said after going back");
        version_5_insert(&conn, &during);
        let mut read = conn
            .prepare(
                "SELECT id, text, created_at, duration_ms, word_count, character_count,
                        model_id, language, output_mode, paste_method, transcription_latency_ms,
                        audio_path, is_note, analysis, analysis_model, analysis_created_at,
                        started_at, stopped_at, utc_offset_minutes, origin
                 FROM transcripts ORDER BY created_at DESC",
            )
            .unwrap();
        assert_eq!(read.column_count(), 20);
        let ids: Vec<String> = read
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(ids.len(), 4);
        drop(read);
        conn.execute(
            "UPDATE transcripts SET text = 'edited there' WHERE id = ?1",
            [&note.id],
        )
        .unwrap();
        conn.execute("DELETE FROM transcripts WHERE id = 'old'", [])
            .unwrap();
        drop(conn);

        let db = Database::open(&path).unwrap();
        assert_eq!(db.get_transcript_by_id(&entry.id).unwrap(), Some(entry));
        assert_eq!(db.get_transcript_by_id(&during.id).unwrap(), Some(during));
        assert_eq!(db.get_transcript_by_id("old").unwrap(), None);
        let back = db.get_transcript_by_id(&note.id).unwrap().unwrap();
        assert_eq!(back.text, "edited there");
        assert_eq!(back.saved_by.as_deref(), Some("Claude"));
        assert_eq!(db.held_backup_times().unwrap(), [held]);
        assert_eq!(db.assistant_by_key(&key).unwrap(), Some(assistant));
    }

    /// The history a version 6 Scribe leaves at `path`, with a note and an
    /// assistant.
    fn version_6_history(path: &Path) -> Transcript {
        let mut note = version_5_history(path);
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(ASSISTANTS_MIGRATION).unwrap();
        conn.pragma_update(None, "user_version", 6).unwrap();
        conn.execute_batch(
            "UPDATE transcripts SET is_note = 1, saved_by = 'Claude' WHERE id <> 'old';
             INSERT INTO assistants (id, name, dictations, notes, created_at)
             VALUES ('a', 'Claude', 'today', 'today', '2026-12-01T00:00:00+00:00');",
        )
        .unwrap();
        note.is_note = true;
        note.saved_by = Some("Claude".into());
        note
    }

    /// A note of the phone, as it is brought in.
    fn note_from_the_phone(id: &str, made: DateTime<Utc>) -> crate::note_file::NoteEntry {
        crate::note_file::NoteEntry {
            id: id.into(),
            made,
            offset: Some(0),
            rev: 1,
            from: Some(TranscriptOrigin::Spoken),
            saved_by: None,
            started: None,
            stopped: None,
            text: "said on the phone".into(),
            summary: None,
        }
    }

    fn bring_in_from_the_phone(db: &mut Database, notes: Vec<crate::note_file::NoteEntry>) {
        let file = crate::device_notes::FileHere {
            path: "notes/phone-7hd2mw4c/2026-12/2026-12-28.md".into(),
            sha: "a".into(),
        };
        let expected = notes.len() as u32;
        let notes = crate::note_file::DayNotes {
            notes,
            ..Default::default()
        };
        assert_eq!(db.bring_in(&file, &notes).unwrap().new, expected);
    }

    fn device_note_states(conn: &Connection) -> Vec<String> {
        conn.prepare("SELECT state FROM device_notes ORDER BY id")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    #[test]
    fn a_version_6_history_opens_with_every_entry() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scribe.sqlite3");
        let note = version_6_history(&path);

        let db = Database::open(&path).unwrap();

        assert_eq!(user_version(&db.conn), SCHEMA_VERSION);
        assert_eq!(
            db.get_transcript_by_id(&note.id).unwrap(),
            Some(note.clone())
        );
        assert_eq!(db.assistants().unwrap().len(), 1);
        assert_eq!(db.note_device().unwrap(), None);
        // The view begins with the columns every read of an entry names.
        let mut view = db
            .conn
            .prepare("SELECT * FROM all_entries ORDER BY created_at DESC")
            .unwrap();
        assert_eq!(view.column_count(), 22);
        let entries: Vec<_> = view
            .query_map([], transcript_from_row)
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(entries, db.list_recent_transcripts(10).unwrap());
    }

    /// Going back from version 7 to 6: its backup, its age limit and its
    /// statistics name `transcripts`, so none of them sees a note of another
    /// device, and none of those is lost for the next update.
    #[test]
    fn a_version_6_scribe_works_on_this_history() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scribe.sqlite3");
        let own = version_6_history(&path);
        let mut db = Database::open(&path).unwrap();
        let long_ago = Utc::now() - Duration::days(400);
        let old = note_from_the_phone("tx_phone_old", long_ago);
        bring_in_from_the_phone(
            &mut db,
            vec![old, note_from_the_phone("tx_phone_new", Utc::now())],
        );
        db.delete_transcript("old").unwrap();
        drop(db);

        // The statements of version 6.
        let conn = Connection::open(&path).unwrap();
        let ids = |sql: &str| -> Vec<String> {
            conn.prepare(sql)
                .unwrap()
                .query_map([], |row| row.get(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        };
        let backup = "SELECT id, text, created_at, duration_ms, word_count, character_count,
                             model_id, language, output_mode, paste_method,
                             transcription_latency_ms, audio_path, is_note, analysis,
                             analysis_model, analysis_created_at, started_at, stopped_at,
                             utc_offset_minutes, origin, saved_by
                      FROM transcripts
                      WHERE is_note = 1 AND backup_after IS NULL
                      ORDER BY created_at DESC
                      LIMIT 100000";
        assert_eq!(ids(backup), [own.id.as_str()]);
        assert_eq!(ids("SELECT id FROM transcripts"), [own.id.as_str()]);
        let words = "SELECT SUM(word_count) FROM transcripts WHERE origin IS NOT 'assistant'";
        let words: u32 = conn.query_row(words, [], |row| row.get(0)).unwrap();
        assert_eq!(words, own.word_count);
        let year_ago = (Utc::now() - Duration::days(365)).to_rfc3339();
        conn.execute(
            "DELETE FROM transcripts WHERE created_at < ?1 AND is_note = 1",
            [&year_ago],
        )
        .unwrap();
        let mut during = with_times("said after going back");
        during.is_note = true;
        version_5_insert(&conn, &during);
        conn.execute("DELETE FROM transcripts WHERE id = ?1", [&own.id])
            .unwrap();
        conn.execute_batch("VACUUM").unwrap();
        assert_eq!(device_note_states(&conn), ["shown", "shown"]);
        drop(conn);

        let db = Database::open(&path).unwrap();
        assert_eq!(db.get_transcript_by_id(&own.id).unwrap(), None);
        assert_eq!(db.notes_for_backup(Utc::now()).unwrap(), [during]);
        assert_eq!(device_note_states(&db.conn), ["shown", "shown"]);
    }

    /// The same places in this version.
    #[test]
    fn notes_of_other_devices_are_not_uploaded_counted_or_listed_as_own() {
        let mut db = Database::in_memory().unwrap();
        let mut own = transcript_with_text("my own words");
        own.is_note = true;
        db.save_note_transcript(&own).unwrap();
        let stats = |db: &Database| serde_json::to_value(db.get_basic_stats().unwrap()).unwrap();
        let before = stats(&db);
        let notes = (0..3).map(|at| note_from_the_phone(&format!("tx_{at}"), Utc::now()));
        bring_in_from_the_phone(&mut db, notes.collect());

        assert_eq!(stats(&db), before);
        assert_eq!(db.notes_for_backup(Utc::now()).unwrap(), [own.clone()]);
        assert_eq!(db.list_recent_transcripts(10).unwrap(), [own]);
        let shown: u32 = db
            .conn
            .query_row("SELECT COUNT(*) FROM all_entries", [], |row| row.get(0))
            .unwrap();
        assert_eq!(shown, 4);
        // Saving a dictation applies "Keep notes for".
        let mut settings = db.get_settings().unwrap();
        settings.notes_retention_days = Some(7);
        db.save_settings(&settings).unwrap();
        db.conn
            .execute(
                "UPDATE device_notes SET created_at = '2026-01-01T00:00:00+00:00' WHERE id = 'tx_0'",
                [],
            )
            .unwrap();
        db.save_last_transcript(&transcript_with_text("said"))
            .unwrap();
        assert_eq!(device_note_states(&db.conn), ["hidden", "shown", "shown"]);
    }

    #[test]
    fn who_saved_a_note_survives_an_export_and_a_restore() {
        let mut db = Database::in_memory().unwrap();
        let mut note = transcript_with_text("an assistant's note");
        note.is_note = true;
        note.origin = Some(TranscriptOrigin::Assistant);
        note.saved_by = Some("Claude".into());
        let exported = crate::export::to_json(std::slice::from_ref(&note));
        let restore = |db: &mut Database, json: &str| {
            let restored = crate::import::prepare_json(json.as_bytes()).unwrap();
            db.restore_transcripts(&restored.transcripts, true).unwrap();
        };
        restore(&mut db, &exported);
        let read = |db: &Database| db.get_transcript_by_id(&note.id).unwrap().unwrap();
        assert_eq!(read(&db), note);
        // It was restored by the person: nothing holds it from the backup.
        assert_eq!(db.notes_for_backup(Utc::now()).unwrap(), [note.clone()]);

        // An export from before there were assistants has no such field, and
        // clears nothing.
        let mut older: serde_json::Value = serde_json::from_str(&exported).unwrap();
        let mut left_out = 0;
        let entries = match &mut older {
            serde_json::Value::Array(entries) => entries,
            other => other["transcripts"].as_array_mut().unwrap(),
        };
        for entry in entries {
            let entry = entry.as_object_mut().unwrap();
            left_out += usize::from(entry.remove("savedBy").is_some());
            entry.remove("origin");
        }
        assert_eq!(left_out, 1);
        restore(&mut db, &older.to_string());
        assert_eq!(read(&db), note);
        let mut empty = Database::in_memory().unwrap();
        restore(&mut empty, &older.to_string());
        assert_eq!(read(&empty).saved_by, None);
    }

    /// Up to its time a held note is neither collected nor, once deleted, to
    /// be removed from GitHub; from then on it is like any other, whatever
    /// the clock says later.
    #[test]
    fn a_held_note_is_collected_from_its_time_on() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scribe.sqlite3");
        let mut db = Database::open(&path).unwrap();
        let mut settings = db.get_settings().unwrap();
        settings.github_repo = "alice/notes".into();
        db.save_settings(&settings).unwrap();
        let held = Utc::now() + Duration::minutes(10);
        let note = |text: &str| {
            let mut note = transcript_with_text(text);
            note.is_note = true;
            note
        };
        let (own, undone, kept) = (note("my own"), note("undone"), note("kept"));
        db.save_note_transcript(&own).unwrap();
        db.save_held_note(&undone, held).unwrap();
        db.save_held_note(&kept, held).unwrap();
        db.save_last_transcript(&transcript_with_text("a dictation"))
            .unwrap();
        let ids = |db: &Database, now| -> Vec<String> {
            let notes = db.notes_for_backup(now).unwrap();
            notes.into_iter().map(|note| note.id).collect()
        };
        let just_before = held - Duration::milliseconds(1);
        for reopened in [false, true] {
            if reopened {
                db = Database::open(&path).unwrap();
            }
            assert_eq!(ids(&db, Utc::now()), [own.id.as_str()]);
            assert_eq!(ids(&db, just_before), [own.id.as_str()]);
            assert_eq!(db.held_backup_times().unwrap(), [held]);
        }
        // Editing one that is held says nothing to GitHub either.
        db.update_transcript(&undone.id, "changed").unwrap();
        db.delete_transcript(&undone.id).unwrap();
        assert!(db.github_removed().unwrap().is_empty());

        assert_eq!(ids(&db, held).len(), 2);
        assert!(db.held_backup_times().unwrap().is_empty());
        assert_eq!(ids(&db, just_before).len(), 2, "the clock was set back");
        db.delete_transcript(&kept.id).unwrap();
        assert_eq!(db.github_removed().unwrap().len(), 1);
    }

    #[test]
    fn homes_numbers_leave_out_what_assistants_saved() {
        let db = Database::in_memory().unwrap();
        let mut own = transcript_with_text("one two three");
        own.duration_ms = Some(60_000);
        let mut note = transcript_with_text("four five");
        note.is_note = true;
        db.save_last_transcript(&own).unwrap();
        db.save_note_transcript(&note).unwrap();
        let before = db.get_basic_stats().unwrap();
        assert_eq!(before.total_words_transcribed, 5);
        assert_eq!((before.words_today, before.dictations_today), (5, 2));

        let mut saved = transcript_with_text("not the person's own words");
        saved.is_note = true;
        saved.origin = Some(TranscriptOrigin::Assistant);
        saved.saved_by = Some("Claude".into());
        db.save_held_note(&saved, Utc::now()).unwrap();
        assert_eq!(db.get_basic_stats().unwrap(), before);
    }

    #[test]
    fn hotkey_uses_add_up_per_day_and_hotkey() {
        let db = Database::in_memory().unwrap();
        let day = |day| NaiveDate::from_ymd_opt(2026, 7, day).unwrap();
        for (date, action) in [
            (2, HotkeyUse::HoldToTalk),
            (1, HotkeyUse::HoldToTalk),
            (2, HotkeyUse::PasteLastTranscript),
            (2, HotkeyUse::HoldToTalk),
        ] {
            db.count_hotkey_use(day(date), action).unwrap();
        }
        let counted = |from| -> Vec<_> {
            let uses = db.hotkey_uses(day(from)).unwrap();
            let days = uses.days.into_iter();
            days.map(|day| (day.date, day.action, day.uses)).collect()
        };
        let second = [
            (day(2), HotkeyUse::HoldToTalk, 2),
            (day(2), HotkeyUse::PasteLastTranscript, 1),
        ];
        assert_eq!(counted(2), second);
        assert_eq!(counted(1)[0], (day(1), HotkeyUse::HoldToTalk, 1));
        assert_eq!(counted(1)[1..], second);
    }

    /// Two Scribes can start on the same history right after an update.
    #[test]
    fn a_history_opened_several_times_at_once_is_upgraded_once() {
        for from in [0, 4, 5, 6].repeat(3) {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("scribe.sqlite3");
            historic_db(&path, 4, false);
            let conn = Connection::open(&path).unwrap();
            conn.pragma_update(None, "journal_mode", "WAL").unwrap();
            if from >= 5 {
                conn.execute_batch(RECORDING_TIMES_MIGRATION).unwrap();
            }
            if from == 6 {
                conn.execute_batch(ASSISTANTS_MIGRATION).unwrap();
            }
            conn.pragma_update(None, "user_version", from).unwrap();

            let together = std::sync::Barrier::new(6);
            let opened: Vec<_> = std::thread::scope(|scope| {
                let open = || {
                    together.wait();
                    Database::open(&path).map_err(|error| error.message)
                };
                let threads: Vec<_> = (0..6).map(|_| scope.spawn(open)).collect();
                threads
                    .into_iter()
                    .map(|thread| thread.join().unwrap())
                    .collect()
            });
            for db in opened {
                let db = db.unwrap_or_else(|error| panic!("from version {from}: {error}"));
                assert_eq!(user_version(&db.conn), SCHEMA_VERSION);
                assert!(db.get_transcript_by_id("old").unwrap().is_some());
            }
        }
    }

    #[test]
    fn a_hotkey_count_gives_up_soon_and_only_the_count_does() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scribe.sqlite3");
        let db = Database::open(&path).unwrap();
        let limit = || -> i64 {
            db.conn
                .pragma_query_value(None, "busy_timeout", |row| row.get(0))
                .unwrap()
        };
        let day = NaiveDate::from_ymd_opt(2026, 7, 1).unwrap();
        let other = Connection::open(&path).unwrap();
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        let began = std::time::Instant::now();
        assert!(db.count_hotkey_use(day, HotkeyUse::HoldToTalk).is_err());
        assert!(began.elapsed() < BUSY_TIMEOUT / 2, "{:?}", began.elapsed());
        assert_eq!(limit(), 5_000);

        drop(other);
        db.count_hotkey_use(day, HotkeyUse::HoldToTalk).unwrap();
        assert_eq!(limit(), 5_000);
        assert_eq!(db.hotkey_uses(day).unwrap().days[0].uses, 1);
    }

    #[test]
    fn the_last_backup_that_worked_outlives_a_failed_one() {
        let mut db = Database::in_memory().unwrap();
        let worked = GitHubSyncActivity {
            completed_at: "2026-07-01T06:30:00Z".parse().unwrap(),
            outcome: SyncOutcome::Success,
            source: SyncSource::Automatic,
            repo: "alice/notes".into(),
            synced_items: 2,
            files_written: 1,
            error_code: None,
            error_message: None,
        };
        let failed = GitHubSyncActivity {
            completed_at: "2026-07-02T06:30:00Z".parse().unwrap(),
            outcome: SyncOutcome::Error,
            ..worked.clone()
        };
        db.save_github_sync_activity(&failed).unwrap();
        assert_eq!(db.get_last_successful_github_sync().unwrap(), None);
        db.save_github_sync_activity(&worked).unwrap();
        db.save_github_sync_activity(&failed).unwrap();
        assert_eq!(db.get_github_sync_activity().unwrap(), Some(failed));
        assert_eq!(db.get_last_successful_github_sync().unwrap(), Some(worked));

        // Another repository, or none, has had no backup.
        db.save_settings_and_clear_github_activity(&AppSettings::default())
            .unwrap();
        assert_eq!(db.get_last_successful_github_sync().unwrap(), None);
    }

    #[test]
    fn file_databases_use_wal_and_secure_delete() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(dir.path().join("scribe.sqlite3")).unwrap();
        let mode: String = db
            .conn
            .pragma_query_value(None, "journal_mode", |row| row.get(0))
            .unwrap();
        let secure: i64 = db
            .conn
            .pragma_query_value(None, "secure_delete", |row| row.get(0))
            .unwrap();
        assert_eq!(mode.to_lowercase(), "wal");
        assert_eq!(secure, 1);
    }

    #[test]
    fn a_newer_schema_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scribe.sqlite3");
        drop(Database::open(&path).unwrap());
        Connection::open(&path)
            .unwrap()
            .pragma_update(None, "user_version", SCHEMA_VERSION + 1)
            .unwrap();

        let db = Database::open(&path).unwrap();

        assert_eq!(user_version(&db.conn), SCHEMA_VERSION + 1);
    }

    #[test]
    fn add_column_statements_cover_every_migration_column() {
        let all: Vec<_> = [
            AUDIO_CLIPS_MIGRATION,
            NOTES_MIGRATION,
            NOTE_ANALYSIS_MIGRATION,
        ]
        .iter()
        .flat_map(|migration| add_column_statements(migration))
        .map(|(table, column, _)| format!("{table}.{column}"))
        .collect();
        assert_eq!(
            all,
            [
                "transcripts.audio_path",
                "transcripts.is_note",
                "transcripts.analysis",
                "transcripts.analysis_model",
                "transcripts.analysis_created_at"
            ]
        );
    }

    #[test]
    fn retention_expires_note_audio_but_keeps_the_note() {
        let dir = tempfile::tempdir().unwrap();
        let clip = dir.path().join("note.wav");
        std::fs::write(&clip, b"audio").unwrap();
        let db = Database::in_memory().unwrap();
        let mut note = Transcript::new_last_buffer("an old note", None, None, None).unwrap();
        note.is_note = true;
        note.audio_path = Some(clip.to_string_lossy().into_owned());
        note.created_at = Utc::now() - chrono::Duration::days(45);
        db.save_note_transcript(&note).unwrap();

        db.enforce_history_retention(Some(30)).unwrap();
        assert!(clip.exists(), "the dictations' text window leaves notes");
        db.enforce_retention(&RetentionWindows {
            dictations: Some(30),
            notes: None,
            dictation_audio: Some(30),
            note_audio: Some(30),
        })
        .unwrap();

        let kept = db.get_transcript_by_id(&note.id).unwrap().unwrap();
        assert_eq!(kept.text, "an old note");
        assert_eq!(kept.audio_path, None);
        assert!(!clip.exists());
    }

    #[test]
    fn replace_stored_path_updates_models_transcripts_and_buffer() {
        let db = Database::in_memory().unwrap();
        let mut transcript = Transcript::new_last_buffer("hello", None, None, None).unwrap();
        transcript.audio_path = Some(r"C:\old\clips\a.wav".to_string());
        db.save_last_transcript(&transcript).unwrap();

        let changed = db
            .replace_stored_path(r"C:\old\clips\a.wav", r"C:\new\clips\a.wav")
            .unwrap();

        assert_eq!(changed, 2, "the history row and the buffer");
        assert_eq!(
            db.referenced_clip_paths().unwrap(),
            vec![r"C:\new\clips\a.wav".to_string(); 2]
        );
    }

    #[test]
    fn one_bad_setting_keeps_the_rest() {
        let db = Database::in_memory().unwrap();
        let custom = AppSettings {
            history_retention_days: Some(90),
            theme: "ocean".to_string(),
            ..AppSettings::default()
        };
        let mut stored = serde_json::to_value(&custom).unwrap();
        stored["outputMode"] = serde_json::json!("teleport");
        stored["hotkeys"]["toggleDictation"] = serde_json::json!(42);
        db.upsert_setting(SETTINGS_KEY, &stored.to_string())
            .unwrap();

        let recovered = db.get_settings().unwrap();

        assert_eq!(recovered.history_retention_days, Some(90));
        assert_eq!(recovered.theme, "ocean");
        assert_eq!(recovered.output_mode, AppSettings::default().output_mode);
        assert_eq!(
            recovered.hotkeys.toggle_dictation,
            AppSettings::default().hotkeys.toggle_dictation
        );
        assert_eq!(
            recovered.hotkeys.hold_to_talk, custom.hotkeys.hold_to_talk,
            "the other hotkeys survive"
        );
        // The repaired value is persisted, so the next load reads cleanly.
        assert_eq!(db.get_settings().unwrap(), recovered);
    }

    #[test]
    fn the_given_keys_are_saved_beside_what_another_version_stored() {
        let db = Database::in_memory().unwrap();
        let mut stored = serde_json::to_value(AppSettings::default()).unwrap();
        stored["fromAnotherVersion"] = serde_json::json!("kept");
        stored["hotkeys"]["alsoFromIt"] = serde_json::json!("kept");
        let hotkeys = stored["hotkeys"].as_object_mut().unwrap();
        hotkeys.remove("pasteLastAudio");
        hotkeys.remove("pasteLastNote");
        db.upsert_setting(SETTINGS_KEY, &stored.to_string())
            .unwrap();

        let mut settings = db.get_settings().unwrap();
        settings.hotkeys.paste_last_audio = Some("Ctrl+Alt+A".into());
        settings.hotkeys.paste_last_note = Some(String::new());
        db.save_given_keys(&settings).unwrap();

        assert_eq!(db.get_settings().unwrap(), settings);
        stored["hotkeys"]["pasteLastAudio"] = serde_json::json!("Ctrl+Alt+A");
        stored["hotkeys"]["pasteLastNote"] = serde_json::json!("");
        let now = db.get_setting_value(SETTINGS_KEY).unwrap().unwrap();
        let now: serde_json::Value = serde_json::from_str(&now).unwrap();
        assert_eq!(now, stored);
    }

    #[test]
    fn lenient_settings_keeps_missing_fields_at_their_serde_defaults() {
        let (settings, dropped) =
            lenient_settings(r#"{"historyRetentionDays": 7, "outputMode": 5}"#);
        assert_eq!(settings.history_retention_days, Some(7));
        assert_eq!(
            settings.defaults_version, 0,
            "one-time migrations still run"
        );
        assert_eq!(dropped, vec!["outputMode".to_string()]);
    }

    #[test]
    fn corrupt_settings_self_heal_to_defaults_and_are_backed_up() {
        let db = Database::in_memory().unwrap();

        // Simulate a truncated / hand-edited / partially-written settings row
        // that no longer deserializes into AppSettings.
        db.upsert_setting(SETTINGS_KEY, "{ this is not valid settings json")
            .unwrap();

        // get_settings must NOT propagate an error (which at startup would
        // abort setup() and panic) — it self-heals to defaults instead.
        let recovered = db.get_settings().unwrap();
        assert_eq!(recovered, defaults_that_keep_everything());

        // The corrupt value is preserved under a timestamped backup key.
        let backup_count: i64 = db
            .conn
            .query_row(
                "SELECT COUNT(*) FROM settings WHERE key = 'app_settings_corrupt'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(backup_count, 1);

        // The main row now holds valid (default) settings, so a second load is
        // stable and never re-triggers recovery.
        assert_eq!(db.get_settings().unwrap(), defaults_that_keep_everything());
        let backup_count_after: i64 = db
            .conn
            .query_row(
                "SELECT COUNT(*) FROM settings WHERE key = 'app_settings_corrupt'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(backup_count_after, 1);
    }

    /// The settings hold the words list, the prompts, the AI address and
    /// account names. A value that cannot be read is kept in the database,
    /// never written to the log, not even as part of the parser's error.
    #[test]
    fn unreadable_settings_are_not_written_to_the_log() {
        crate::test_log::start();
        let db = Database::in_memory().unwrap();
        for value in [
            r#"{"historyRetentionDays": "walrus-text", "vocabularyPrompt": "walrus-words"}"#,
            r#""walrus-whole""#,
        ] {
            db.upsert_setting(SETTINGS_KEY, value).unwrap();
            db.get_settings().unwrap();
            db.upsert_setting(GITHUB_SYNC_ACTIVITY_KEY, value).unwrap();
            db.get_github_sync_activity().unwrap();
        }
        assert_eq!(crate::test_log::lines_with("walrus"), Vec::<String>::new());
        assert!(!crate::test_log::lines_with("Stored settings could not be read").is_empty());
        assert!(!crate::test_log::lines_with("corrupt GitHub sync activity").is_empty());
    }

    /// A database with "Forever" and eleven dictations, ten of them old,
    /// its settings then changed by `edit`: what the next start reads as the
    /// window, and how many dictations it leaves.
    fn window_after(edit: &str) -> (Option<u16>, u32) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scribe.sqlite3");
        {
            let db = Database::open(&path).unwrap();
            db.save_settings(&AppSettings {
                history_retention_days: None,
                ..AppSettings::default()
            })
            .unwrap();
            for age in 0..11 {
                let mut old = transcript_with_text("words");
                old.created_at = Utc::now() - Duration::days(age * 40);
                db.save_last_transcript(&old).unwrap();
            }
            db.conn.execute_batch(edit).unwrap();
        }
        let db = Database::open(&path).unwrap();
        let days = db.get_settings().unwrap().history_retention_days;
        db.enforce_history_retention(days).unwrap();
        (days, db.search_dictation_transcripts(1, 0).unwrap().total)
    }

    /// Settings that cannot be read, in part or at all, never turn "Forever"
    /// into a number of days, which would delete the history at the same
    /// start.
    #[test]
    fn a_window_that_cannot_be_read_keeps_everything() {
        for (what, edit) in [
            ("nothing wrong", "SELECT 1"),
            (
                "one choice from a newer version",
                "UPDATE settings SET value = json_set(value, '$.pillDisplayMode', 'later') WHERE key = 'app_settings'",
            ),
            (
                "a choice and a number from a newer version",
                "UPDATE settings SET value = json_set(value, '$.pillDisplayMode', 'later', '$.unloadModelAfterMinutes', 30) WHERE key = 'app_settings'",
            ),
            (
                "a window from a newer version",
                "UPDATE settings SET value = json_set(value, '$.historyRetentionDays', 3) WHERE key = 'app_settings'",
            ),
            (
                "a window that is no number",
                "UPDATE settings SET value = json_set(value, '$.historyRetentionDays', 'a while') WHERE key = 'app_settings'",
            ),
            (
                "no window",
                "UPDATE settings SET value = json_remove(value, '$.historyRetentionDays') WHERE key = 'app_settings'",
            ),
            (
                "not settings at all",
                "UPDATE settings SET value = '{ broken' WHERE key = 'app_settings'",
            ),
            ("no settings", "DELETE FROM settings WHERE key = 'app_settings'"),
        ] {
            assert_eq!(window_after(edit), (None, 11), "{what}");
        }
    }

    /// A new install keeps the text forever and the audio for 30 days, at the
    /// first start and at the next one, which reads what the first stored.
    #[test]
    fn a_new_install_keeps_text_forever_and_audio_for_30_days() {
        let db = Database::in_memory().unwrap();
        for _ in 0..2 {
            assert_eq!(
                db.get_settings().unwrap().retention_windows(),
                RetentionWindows {
                    dictations: None,
                    notes: None,
                    dictation_audio: Some(30),
                    note_audio: Some(30),
                }
            );
        }
    }

    /// An audio timer that is there but cannot be read keeps the audio, and
    /// so do lost settings. One that is missing is from before the timers and
    /// follows the dictations' window, also after a repair of something else.
    #[test]
    fn an_audio_timer_that_cannot_be_read_keeps_the_audio() {
        let audio_after = |edit: &str| {
            let db = Database::in_memory().unwrap();
            db.save_settings(&AppSettings {
                history_retention_days: Some(90),
                ..AppSettings::default()
            })
            .unwrap();
            db.save_note_transcript(&transcript_with_text("words"))
                .unwrap();
            db.conn.execute_batch(edit).unwrap();
            let settings = db.get_settings().unwrap();
            assert_eq!(settings, db.get_settings().unwrap(), "stored so");
            (
                settings.history_retention_days,
                settings.history_audio_retention_days,
            )
        };
        let set = |change: &str| {
            format!("UPDATE settings SET value = {change} WHERE key = 'app_settings'")
        };
        for (edit, expected) in [
            (
                "SELECT 1".to_string(),
                (Some(90), AudioRetention::Days(30)),
            ),
            (
                set("json_set(value, '$.historyAudioRetentionDays', 'later')"),
                (Some(90), AudioRetention::Forever),
            ),
            (
                set("json_set(value, '$.historyAudioRetentionDays', 3)"),
                (Some(90), AudioRetention::Forever),
            ),
            (
                set("json_remove(value, '$.historyAudioRetentionDays')"),
                (Some(90), AudioRetention::WithHistory),
            ),
            (
                set("json_set(json_remove(value, '$.historyAudioRetentionDays'), '$.pillDisplayMode', 'later')"),
                (Some(90), AudioRetention::WithHistory),
            ),
            (set("'{ broken'"), (None, AudioRetention::Forever)),
            (
                "DELETE FROM settings WHERE key = 'app_settings'".to_string(),
                (None, AudioRetention::Forever),
            ),
        ] {
            assert_eq!(audio_after(&edit), expected, "{edit}");
        }
    }

    /// What is left of an old and a new dictation and note under `windows`:
    /// for each, in that order, whether its text and its audio are there.
    /// The old ones are 45 days old, the new ones 5.
    fn left_under(settings: &AppSettings) -> [(bool, bool); 4] {
        let dir = tempfile::tempdir().unwrap();
        let db = keeping_everything(dir.path());
        let entries = [(false, 45), (false, 5), (true, 45), (true, 5)].map(|(is_note, age)| {
            let mut entry = transcript_with_text("words");
            let clip = dir.path().join(format!("{}.wav", entry.id));
            std::fs::write(&clip, b"RIFF").unwrap();
            entry.is_note = is_note;
            entry.created_at = Utc::now() - Duration::days(age);
            entry.audio_path = Some(clip.to_string_lossy().into_owned());
            db.save_note_transcript(&entry).unwrap();
            (entry.id, clip)
        });
        db.save_settings(settings).unwrap();
        db.enforce_retention(&settings.retention_windows()).unwrap();
        entries.map(|(id, clip)| {
            let entry = db.get_transcript_by_id(&id).unwrap();
            let points = entry
                .as_ref()
                .is_some_and(|entry| entry.audio_path.is_some());
            assert_eq!(points, clip.exists(), "the entry and the file agree");
            (entry.is_some(), points)
        })
    }

    /// Each of the four timers deletes its own and nothing else, and no audio
    /// outlives its text.
    #[test]
    fn each_timer_deletes_only_its_own() {
        use AudioRetention::{Days, Forever, WithHistory};
        const ALL: (bool, bool) = (true, true);
        const TEXT: (bool, bool) = (true, false);
        const NOTHING: (bool, bool) = (false, false);
        for (history, history_audio, notes, notes_audio, left) in [
            (None, Forever, None, Forever, [ALL, ALL, ALL, ALL]),
            // The audio of one kind at a time; every text stays.
            (None, Days(30), None, Forever, [TEXT, ALL, ALL, ALL]),
            (None, Forever, None, Days(30), [ALL, ALL, TEXT, ALL]),
            (None, Days(30), None, Days(30), [TEXT, ALL, TEXT, ALL]),
            // Text takes its audio along, however long that was to stay.
            (Some(30), Forever, None, Forever, [NOTHING, ALL, ALL, ALL]),
            (Some(30), Days(365), None, Forever, [NOTHING, ALL, ALL, ALL]),
            (None, Forever, Some(30), Forever, [ALL, ALL, NOTHING, ALL]),
            // A window nothing is past.
            (Some(90), Days(90), Some(90), Days(90), [ALL, ALL, ALL, ALL]),
            // Settings from before the timers: as those versions did.
            (
                Some(30),
                WithHistory,
                None,
                WithHistory,
                [NOTHING, ALL, TEXT, ALL],
            ),
            (None, WithHistory, None, WithHistory, [ALL, ALL, ALL, ALL]),
            (
                None,
                WithHistory,
                Some(30),
                WithHistory,
                [ALL, ALL, NOTHING, ALL],
            ),
        ] {
            let settings = AppSettings {
                history_retention_days: history,
                history_audio_retention_days: history_audio,
                notes_retention_days: notes,
                notes_audio_retention_days: notes_audio,
                ..AppSettings::default()
            };
            assert_eq!(
                left_under(&settings),
                left,
                "{history:?} {history_audio:?} {notes:?} {notes_audio:?}"
            );
        }
    }

    /// An older version writes the settings back without the audio timers.
    /// What was chosen is gone then, and the audio follows the dictations'
    /// window, as that version had it: never sooner.
    #[test]
    fn settings_an_older_version_wrote_back_delete_no_sooner_than_it_did() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scribe.sqlite3");
        let clip = dir.path().join("a.wav");
        std::fs::write(&clip, b"RIFF").unwrap();
        let mut entry = transcript_with_text("words");
        entry.created_at = Utc::now() - Duration::days(45);
        entry.audio_path = Some(clip.to_string_lossy().into_owned());
        {
            // A new install: text forever, audio 30 days.
            let db = Database::open(&path).unwrap();
            db.get_settings().unwrap();
            db.save_note_transcript(&entry).unwrap();
            db.conn
                .execute_batch(
                    "UPDATE settings SET value = json_remove(value,
                         '$.historyAudioRetentionDays', '$.notesAudioRetentionDays')
                     WHERE key = 'app_settings'",
                )
                .unwrap();
        }
        let db = Database::open(&path).unwrap();
        let settings = db.get_settings().unwrap();
        db.enforce_retention(&settings.retention_windows()).unwrap();
        db.save_last_transcript(&transcript_with_text("next"))
            .unwrap();
        assert!(clip.exists());
        // It is still not a choice once this version has saved the settings.
        db.save_settings(&settings).unwrap();
        assert_eq!(
            db.get_settings().unwrap().history_audio_retention_days,
            AudioRetention::WithHistory
        );
    }

    /// The next dictation applies the audio timer too, and the last
    /// transcript's copy never keeps pointing at audio that is gone.
    #[test]
    fn a_save_applies_the_audio_timers_and_the_last_transcript_loses_its_audio() {
        // Every start reads the settings, which stores a new install's.
        let db = Database::in_memory().unwrap();
        db.get_settings().unwrap();
        let (mut old, clip) = transcript_with_clip("old words");
        old.created_at = Utc::now() - Duration::days(45);
        // The save itself is past the timer already.
        db.save_last_transcript(&old).unwrap();
        assert!(!clip.exists());
        let last = db.get_last_transcript().unwrap().unwrap();
        assert_eq!((last.id, last.audio_path), (old.id.clone(), None));
        let entry = db.get_transcript_by_id(&old.id).unwrap().unwrap();
        assert_eq!(entry.text, "old words");
        assert_eq!(entry.audio_path, None);

        // With History off it is only the last transcript, whose text the
        // text's own window keeps.
        let db = Database::in_memory().unwrap();
        let (mut old, clip) = transcript_with_clip("only the last");
        old.created_at = Utc::now() - Duration::days(45);
        db.save_last_transcript_with_history(&old, false).unwrap();
        assert!(clip.exists());
        db.enforce_retention(&db.get_settings().unwrap().retention_windows())
            .unwrap();
        assert!(!clip.exists());
        let last = db.get_last_transcript().unwrap().unwrap();
        assert_eq!((last.text, last.audio_path), (old.text, None));
    }

    /// One that fails does not stop the others.
    #[test]
    fn a_text_trim_that_fails_leaves_the_audio_its_turn() {
        let db = Database::in_memory().unwrap();
        let (mut note, clip) = transcript_with_clip("a note");
        note.is_note = true;
        note.created_at = Utc::now() - Duration::days(45);
        db.save_note_transcript(&note).unwrap();
        let mut old = transcript_with_text("an old dictation");
        old.created_at = Utc::now() - Duration::days(45);
        db.save_note_transcript(&old).unwrap();
        db.conn
            .execute_batch(
                "CREATE TEMP TRIGGER full BEFORE DELETE ON transcripts
                 BEGIN SELECT RAISE(ABORT, 'full'); END;",
            )
            .unwrap();
        let windows = RetentionWindows {
            dictations: Some(30),
            notes: None,
            dictation_audio: Some(30),
            note_audio: Some(30),
        };
        assert!(db.enforce_retention(&windows).is_err());
        assert!(!clip.exists());
        assert!(db.get_transcript_by_id(&old.id).unwrap().is_some());
    }

    /// Deleting only the audio leaves the text, every other entry and the
    /// backup from before the native switch as they are.
    #[test]
    fn deleting_the_audio_keeps_the_text_and_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let db = keeping_everything(dir.path());
        let save = |text: &str, is_note: bool| {
            let mut entry = transcript_with_text(text);
            let clip = dir.path().join(format!("{}.wav", entry.id));
            std::fs::write(&clip, b"RIFF").unwrap();
            entry.is_note = is_note;
            entry.audio_path = Some(clip.to_string_lossy().into_owned());
            if is_note {
                db.save_note_transcript(&entry).unwrap();
            } else {
                db.save_last_transcript(&entry).unwrap();
            }
            (entry.id, clip)
        };
        let (kept, kept_clip) = save("kept", false);
        let (note, note_clip) = save("a note", true);
        let (last, last_clip) = save("the last", false);
        crate::before_native::at_start(dir.path(), "0.21.0", std::time::SystemTime::now());
        let copy = std::fs::read(copy_of(dir.path())).unwrap();

        let ids = [note.clone(), last.clone(), "unknown".to_string()];
        assert_eq!(db.delete_audio(&ids).unwrap(), 2);
        assert!(!note_clip.exists() && !last_clip.exists());
        assert!(kept_clip.exists());
        for (id, text, audio) in [
            (&kept, "kept", true),
            (&note, "a note", false),
            (&last, "the last", false),
        ] {
            let entry = db.get_transcript_by_id(id).unwrap().unwrap();
            assert_eq!(entry.text, text);
            assert_eq!(entry.audio_path.is_some(), audio, "{text}");
        }
        let buffer = db.get_last_transcript().unwrap().unwrap();
        assert_eq!((buffer.id, buffer.audio_path), (last, None));
        assert_eq!(std::fs::read(copy_of(dir.path())).unwrap(), copy);
        // Nothing left to delete.
        assert_eq!(db.delete_audio(&ids).unwrap(), 0);
    }

    /// The audio of every dictation there was at the confirm; not the notes',
    /// and not that of one made since.
    #[test]
    fn deleting_all_dictation_audio_leaves_notes_and_what_came_after() {
        let db = Database::in_memory().unwrap();
        let (old, old_clip) = transcript_with_clip("before");
        let (mut note, note_clip) = transcript_with_clip("a note");
        note.is_note = true;
        db.save_last_transcript(&old).unwrap();
        db.save_note_transcript(&note).unwrap();
        let confirmed = Utc::now();
        let (since, since_clip) = transcript_with_clip("since");
        db.save_last_transcript(&since).unwrap();

        let delete = |confirmed| db.delete_all_audio_confirmed(false, confirmed).unwrap();
        assert_eq!(delete(confirmed), 1);
        assert!(!old_clip.exists());
        assert!(note_clip.exists() && since_clip.exists());
        assert_eq!(db.search_dictation_transcripts(1, 0).unwrap().total, 2);
        let last = db.get_last_transcript().unwrap().unwrap();
        assert!(last.id == since.id && last.audio_path.is_some());

        assert_eq!(delete(Utc::now()), 1);
        assert!(!since_clip.exists() && note_clip.exists());
        let last = db.get_last_transcript().unwrap().unwrap();
        assert_eq!((last.id, last.audio_path), (since.id, None));
        std::fs::remove_file(note_clip).unwrap();
    }

    /// The last transcript's copy may be of an entry that a restore made a
    /// note since: the copy lets go of the clip, the note keeps it.
    #[test]
    fn a_clip_an_entry_still_has_outlives_the_last_transcripts_copy() {
        let mut db = Database::in_memory().unwrap();
        let (entry, clip) = transcript_with_clip("words");
        db.save_last_transcript(&entry).unwrap();
        let mut as_note = entry.clone();
        as_note.is_note = true;
        db.restore_transcripts(&[as_note], true).unwrap();

        db.delete_all_audio_confirmed(false, Utc::now()).unwrap();
        assert!(clip.exists());
        let path = |entry: Option<Transcript>| entry.unwrap().audio_path;
        assert!(path(db.get_transcript_by_id(&entry.id).unwrap()).is_some());

        // Deleting the notes' audio takes it, and the copy names it no more.
        db.save_last_transcript_with_history(&entry, false).unwrap();
        assert!(path(db.get_last_transcript().unwrap()).is_some());
        let deleted = db.delete_all_audio_confirmed(true, Utc::now()).unwrap();
        assert_eq!(deleted, 1);
        assert!(!clip.exists());
        assert!(path(db.get_transcript_by_id(&entry.id).unwrap()).is_none());
        assert!(path(db.get_last_transcript().unwrap()).is_none());
    }

    /// Only the settings that do not hold are reset, and what is stored can
    /// be saved again (a number only a newer version allows used to make
    /// every later change fail).
    #[test]
    fn only_the_settings_that_do_not_hold_are_reset() {
        let db = Database::in_memory().unwrap();
        let mut stored = serde_json::to_value(AppSettings {
            theme: "ocean".to_string(),
            history_retention_days: Some(365),
            ..AppSettings::default()
        })
        .unwrap();
        stored["unloadModelAfterMinutes"] = serde_json::json!(30);
        db.upsert_setting(SETTINGS_KEY, &stored.to_string())
            .unwrap();

        let mut settings = db.get_settings().unwrap();
        assert_eq!(
            settings.unload_model_after_minutes,
            AppSettings::default().unload_model_after_minutes
        );
        assert_eq!(settings.theme, "ocean");
        assert_eq!(settings.history_retention_days, Some(365));
        settings.launch_at_startup = !settings.launch_at_startup;
        db.save_settings(&settings).unwrap();
        assert_eq!(db.get_settings().unwrap(), settings);
    }

    /// History older than the window, restored from a file, is still there
    /// after the next dictation: the window it does not fit becomes Forever
    /// (a caller that asked the user says otherwise), and only that window.
    #[test]
    fn restored_history_outlives_the_next_dictation() {
        let mut db = Database::in_memory().unwrap();
        let mut settings = db.get_settings().unwrap();
        settings.history_retention_days = Some(30);
        settings.notes_retention_days = Some(90);
        db.save_settings(&settings).unwrap();
        let old: Vec<Transcript> = (0..10)
            .map(|day| {
                let mut old = transcript_with_text("restored");
                old.created_at = Utc::now() - Duration::days(40 + day);
                old
            })
            .collect();
        assert_eq!(db.restore_transcripts(&old, false).unwrap().imported, 10);
        db.save_last_transcript(&transcript_with_text("the next one"))
            .unwrap();
        assert_eq!(db.search_dictation_transcripts(1, 0).unwrap().total, 11);
        let mut settings = db.get_settings().unwrap();
        assert_eq!(settings.history_retention_days, None);
        assert_eq!(settings.notes_retention_days, Some(90));

        // Nothing older than the window: it stays, and so does audio that
        // follows it.
        let mut db = Database::in_memory().unwrap();
        settings.history_retention_days = Some(30);
        settings.history_audio_retention_days = AudioRetention::WithHistory;
        settings.notes_audio_retention_days = AudioRetention::WithHistory;
        db.save_settings(&settings).unwrap();
        let recent = transcript_with_text("recent");
        db.restore_transcripts(&[recent], false).unwrap();
        assert_eq!(db.get_settings().unwrap(), settings);

        // Audio that followed the window keeps its 30 days when the text's
        // becomes Forever.
        db.restore_transcripts(&old, false).unwrap();
        let windows = db.get_settings().unwrap().retention_windows();
        assert_eq!(windows.dictations, None);
        assert_eq!(windows.dictation_audio, Some(30));
        assert_eq!(windows.note_audio, Some(30));
    }

    /// Deleting what is past the window is optional work: when it fails, the
    /// dictation that was just saved still counts as saved.
    #[test]
    fn a_failed_trim_does_not_fail_the_save() {
        let db = Database::in_memory().unwrap();
        db.save_settings(&AppSettings {
            history_retention_days: Some(30),
            ..AppSettings::default()
        })
        .unwrap();
        let mut old = transcript_with_text("old");
        old.created_at = Utc::now() - Duration::days(45);
        db.save_note_transcript(&old).unwrap();
        db.conn
            .execute_batch(
                "CREATE TEMP TRIGGER full BEFORE DELETE ON transcripts
                 BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END;",
            )
            .unwrap();
        let new = transcript_with_text("new");
        db.save_last_transcript(&new).unwrap();
        assert_eq!(db.get_last_transcript().unwrap().unwrap().id, new.id);
        assert_eq!(db.search_dictation_transcripts(1, 0).unwrap().total, 2);
    }

    #[test]
    fn last_transcript_round_trip_keeps_metadata() {
        let db = Database::in_memory().unwrap();
        let transcript = Transcript::new_last_buffer(
            "A local transcript",
            Some(1200),
            Some("small.en-q5_1".to_string()),
            Some("en".to_string()),
        )
        .unwrap();

        db.save_last_transcript(&transcript).unwrap();
        let saved = db.get_last_transcript().unwrap().unwrap();

        assert_eq!(saved.id, transcript.id);
        assert_eq!(saved.word_count, 3);
        assert_eq!(saved.character_count, 18);

        db.clear_last_transcript().unwrap();
        assert!(db.get_last_transcript().unwrap().is_none());
        assert_eq!(db.list_recent_transcripts(10).unwrap().len(), 1);
    }

    #[test]
    fn last_transcript_buffer_can_save_without_history() {
        let db = Database::in_memory().unwrap();
        let transcript =
            Transcript::new_last_buffer("Buffer only", Some(900), None, Some("en".to_string()))
                .unwrap();

        db.save_last_transcript_with_history(&transcript, false)
            .unwrap();

        assert_eq!(
            db.get_last_transcript().unwrap().unwrap().text,
            "Buffer only"
        );
        assert!(db.list_recent_transcripts(10).unwrap().is_empty());
    }

    #[test]
    fn search_transcripts_filters_and_paginates_history_rows() {
        let db = Database::in_memory().unwrap();
        let first = transcript_with_text("Alpha meeting notes");
        let second = transcript_with_text("Beta alpha follow up");
        let third = transcript_with_text("Unrelated transcript");

        db.save_last_transcript(&first).unwrap();
        db.save_last_transcript(&second).unwrap();
        db.save_last_transcript(&third).unwrap();

        let result = db
            .search_transcripts(
                Some("alpha"),
                false,
                None,
                None,
                TranscriptSort::default(),
                1,
                0,
            )
            .expect("search should work");

        assert_eq!(result.total, 2);
        assert_eq!(result.limit, 1);
        assert_eq!(result.offset, 0);
        assert_eq!(result.transcripts.len(), 1);

        let second_page = db
            .search_transcripts(
                Some("alpha"),
                false,
                None,
                None,
                TranscriptSort::default(),
                1,
                1,
            )
            .unwrap();
        assert_eq!(second_page.total, 2);
        assert_eq!(second_page.transcripts.len(), 1);
    }

    #[test]
    fn update_delete_and_clear_history_are_reflected_in_stats() {
        let db = Database::in_memory().unwrap();
        let first = transcript_with_text("one two three");
        let second = transcript_with_text("four five");

        db.save_last_transcript(&first).unwrap();
        db.save_last_transcript(&second).unwrap();
        assert_eq!(db.get_basic_stats().unwrap().total_words_transcribed, 5);

        let updated = db.update_transcript(&first.id, "one").unwrap();
        assert_eq!(updated.word_count, 1);
        assert_eq!(db.get_basic_stats().unwrap().total_words_transcribed, 3);

        db.delete_transcript(&second.id).unwrap();
        assert_eq!(db.get_basic_stats().unwrap().total_words_transcribed, 1);

        db.clear_transcript_history().unwrap();
        assert_eq!(db.get_basic_stats().unwrap(), BasicStats::default());
    }

    use crate::local_day::test_zones::{east, pacific, santiago};

    /// A time of day (`HH:MM:SS`) on a day of December 2026 in `zone`.
    fn december(zone: chrono::FixedOffset, day: u32, time: &str) -> DateTime<Utc> {
        let time: chrono::NaiveTime = time.parse().unwrap();
        let date = NaiveDate::from_ymd_opt(2026, 12, day).unwrap();
        zone.from_local_datetime(&date.and_time(time))
            .unwrap()
            .with_timezone(&Utc)
    }

    /// Saves a three-word dictation whose text was ready at `at`, without
    /// the retention sweep, which goes by the machine's clock.
    fn dictated(db: &Database, at: DateTime<Utc>) {
        let mut transcript = transcript_with_text("one two three");
        transcript.created_at = at;
        db.insert_transcript(&transcript).unwrap();
    }

    /// What Home counts today when it is `now` in `zone`, checked against
    /// what History lists for that day.
    fn counted_today<Tz: TimeZone>(db: &Database, now: DateTime<Utc>, zone: &Tz) -> u32 {
        let stats = db.basic_stats_at(now, zone).unwrap();
        let (from, to) = today_bounds(now, zone);
        let listed = db
            .search_transcripts(
                None,
                false,
                Some(&created_at_bound(from)),
                Some(&created_at_bound(to)),
                TranscriptSort::default(),
                1,
                0,
            )
            .unwrap();
        assert_eq!(stats.dictations_today, listed.total, "Home and History");
        assert_eq!(stats.words_today, 3 * stats.dictations_today);
        stats.dictations_today
    }

    /// 4 in the afternoon at UTC-8 is midnight UTC: the day goes on.
    #[test]
    fn today_goes_on_after_midnight_utc() {
        let west = east(-8 * 60);
        let db = Database::in_memory().unwrap();
        dictated(&db, december(west, 28, "15:59:00"));
        dictated(&db, december(west, 28, "16:01:00"));
        assert_eq!(counted_today(&db, december(west, 28, "16:02:00"), &west), 2);
    }

    #[test]
    fn today_ends_at_local_midnight_wherever_the_computer_is() {
        for zone in [east(-8 * 60), east(9 * 60), east(5 * 60 + 30), east(0)] {
            let db = Database::in_memory().unwrap();
            for time in ["00:01:00", "08:59:00", "09:01:00", "15:59:00", "16:01:00"] {
                dictated(&db, december(zone, 28, time));
            }
            dictated(&db, december(zone, 28, "23:59:00"));
            let late = december(zone, 28, "23:59:30");
            assert_eq!(counted_today(&db, late, &zone), 6, "{zone}");

            // Past midnight the count begins again.
            let next = december(zone, 29, "00:00:00");
            assert_eq!(counted_today(&db, next, &zone), 0, "{zone}");
            dictated(&db, december(zone, 29, "00:01:00"));
            let next = december(zone, 29, "00:02:00");
            assert_eq!(counted_today(&db, next, &zone), 1, "{zone}");
            assert_eq!(counted_today(&db, late, &zone), 6, "{zone}");
        }
    }

    /// The averages are of the same dictations as the count.
    #[test]
    fn todays_averages_leave_yesterday_out() {
        let west = east(-8 * 60);
        let db = Database::in_memory().unwrap();
        for (day, duration, latency) in [(27, 90_000, 900), (28, 60_000, 300), (28, 30_000, 100)] {
            let mut transcript = transcript_with_text("one two three");
            transcript.created_at = december(west, day, "17:00:00");
            transcript.duration_ms = Some(duration);
            transcript.transcription_latency_ms = Some(latency);
            db.insert_transcript(&transcript).unwrap();
        }
        let stats = db
            .basic_stats_at(december(west, 28, "18:00:00"), &west)
            .unwrap();
        assert_eq!(stats.dictations_today, 2);
        assert_eq!(stats.average_wpm, Some(4.0));
        assert_eq!(stats.average_recording_duration_ms, Some(45_000.0));
        assert_eq!(stats.average_transcription_latency_ms, Some(200.0));
        assert_eq!(stats.total_words_transcribed, 9);
    }

    /// A dictation every half hour over the days the clocks change, one of
    /// which has no midnight and one an hour twice: each counts on one day.
    #[test]
    fn every_dictation_counts_on_one_day_when_the_clocks_change() {
        for (zone, first, hours) in [
            (pacific(), "2026-03-07T08:00:00Z", [24, 23, 24]),
            (pacific(), "2026-10-31T07:00:00Z", [24, 25, 24]),
            (santiago(), "2026-04-03T03:00:00Z", [24, 25, 24]),
            (santiago(), "2026-09-05T04:00:00Z", [24, 23, 24]),
        ] {
            let db = Database::in_memory().unwrap();
            let first: DateTime<Utc> = first.parse().unwrap();
            for half in 0..2 * hours.iter().sum::<u32>() {
                dictated(&db, first + Duration::minutes(i64::from(30 * half)));
            }
            let mut begins = first;
            for length in hours {
                let ends = begins + Duration::hours(i64::from(length));
                // The same all day long.
                for now in [
                    begins,
                    ends - Duration::hours(2),
                    ends - Duration::seconds(1),
                ] {
                    assert_eq!(counted_today(&db, now, &zone), 2 * length, "{now}");
                }
                begins = ends;
            }
        }
    }

    /// It began on the 28th and its text was ready on the 29th.
    #[test]
    fn a_dictation_past_midnight_counts_on_the_day_its_text_was_ready() {
        let west = east(-8 * 60);
        let db = Database::in_memory().unwrap();
        let mut transcript = transcript_with_text("one two three");
        transcript.duration_ms = Some(10 * 60 * 1000);
        transcript.created_at = december(west, 29, "00:04:00");
        db.insert_transcript(&transcript).unwrap();
        assert_eq!(counted_today(&db, december(west, 28, "23:59:59"), &west), 0);
        assert_eq!(counted_today(&db, december(west, 29, "00:05:00"), &west), 1);
    }

    /// A stored time has no fraction of a second, or 3, 6 or 9 digits of
    /// one, and a backup's may be in another zone, which a restore turns
    /// into UTC: the first moment of a day is in it in every form.
    #[test]
    fn the_first_moment_of_today_counts_in_every_stored_form() {
        let west = east(-8 * 60);
        let mut db = Database::in_memory().unwrap();
        let midnight = december(west, 28, "00:00:00");
        for nanoseconds in [0, 1, 1_000, 1_000_000] {
            dictated(&db, midnight + Duration::nanoseconds(nanoseconds));
            // The same moments before midnight are yesterday's.
            dictated(&db, midnight - Duration::nanoseconds(nanoseconds + 1));
        }
        let now = december(west, 28, "12:00:00");
        assert_eq!(counted_today(&db, now, &west), 4);

        // 00:30 on the 28th at UTC-8, and 23:30 on the 27th.
        let restored = |created_at: &str| -> Transcript {
            let mut json = serde_json::to_value(transcript_with_text("one two three")).unwrap();
            json["createdAt"] = created_at.into();
            serde_json::from_value(json).unwrap()
        };
        let backup = [
            restored("2026-12-28T17:30:00+09:00"),
            restored("2026-12-27T23:30:00-08:00"),
        ];
        db.restore_transcripts(&backup, false).unwrap();
        assert_eq!(counted_today(&db, now, &west), 5);
    }

    #[test]
    fn retention_removes_old_history_without_clearing_last_buffer() {
        let db = Database::in_memory().unwrap();
        let old = transcript_with_text("old transcript");
        let recent = transcript_with_text("recent transcript");

        db.save_last_transcript(&old).unwrap();
        db.conn
            .execute(
                "UPDATE transcripts SET created_at = ?2 WHERE id = ?1",
                params![old.id, (Utc::now() - Duration::days(45)).to_rfc3339()],
            )
            .unwrap();

        db.save_last_transcript(&recent).unwrap();
        db.enforce_history_retention(Some(30)).unwrap();

        let result = db
            .search_transcripts(None, false, None, None, TranscriptSort::default(), 10, 0)
            .unwrap();
        assert_eq!(result.total, 1);
        assert_eq!(result.transcripts[0].id, recent.id);
        assert_eq!(db.get_last_transcript().unwrap().unwrap().id, recent.id);
    }

    #[test]
    fn delete_transcript_removes_clip_file() {
        let db = Database::in_memory().unwrap();
        let (transcript, clip_path) = transcript_with_clip("clip to delete");

        db.save_last_transcript(&transcript).unwrap();
        assert!(clip_path.exists());

        db.delete_transcript(&transcript.id).unwrap();
        assert!(!clip_path.exists());

        // Deleting again (the clip is already gone) must not error.
        db.delete_transcript(&transcript.id).unwrap();
    }

    #[test]
    fn clear_history_removes_clip_files() {
        let db = Database::in_memory().unwrap();
        let (first, first_clip) = transcript_with_clip("first clip");
        let (second, second_clip) = transcript_with_clip("second clip");

        db.save_last_transcript(&first).unwrap();
        db.save_last_transcript(&second).unwrap();

        db.clear_transcript_history().unwrap();

        assert!(!first_clip.exists());
        assert!(!second_clip.exists());
    }

    #[test]
    fn retention_removes_clip_files_of_purged_rows() {
        let db = Database::in_memory().unwrap();
        let (old, old_clip) = transcript_with_clip("old clip");
        let (recent, recent_clip) = transcript_with_clip("recent clip");

        db.save_last_transcript(&old).unwrap();
        db.conn
            .execute(
                "UPDATE transcripts SET created_at = ?2 WHERE id = ?1",
                params![old.id, (Utc::now() - Duration::days(45)).to_rfc3339()],
            )
            .unwrap();
        db.save_last_transcript(&recent).unwrap();

        db.enforce_history_retention(Some(30)).unwrap();

        assert!(!old_clip.exists());
        assert!(recent_clip.exists());
        std::fs::remove_file(recent_clip).unwrap();
    }

    #[test]
    fn buffer_only_clip_is_removed_when_buffer_is_replaced_or_cleared() {
        let db = Database::in_memory().unwrap();
        let (first, first_clip) = transcript_with_clip("buffer only clip");
        let (second, second_clip) = transcript_with_clip("replacement clip");

        // History disabled: the clip's only owner is the buffer, so
        // replacing the buffer must remove it.
        db.save_last_transcript_with_history(&first, false).unwrap();
        db.save_last_transcript_with_history(&second, false)
            .unwrap();
        assert!(!first_clip.exists());
        assert!(second_clip.exists());

        db.clear_last_transcript().unwrap();
        assert!(!second_clip.exists());
    }

    #[test]
    fn history_owned_clip_survives_buffer_replacement() {
        let db = Database::in_memory().unwrap();
        let (first, first_clip) = transcript_with_clip("history owned clip");
        let second = transcript_with_text("next dictation");

        db.save_last_transcript(&first).unwrap();
        db.save_last_transcript(&second).unwrap();

        // The clip belongs to the history row; only its deletion removes it.
        assert!(first_clip.exists());
        db.delete_transcript(&first.id).unwrap();
        assert!(!first_clip.exists());
    }

    /// Saves a transcript and forces its stored `created_at`, so date-range and
    /// sort tests can pin rows to known instants regardless of save time.
    fn save_with_created_at(db: &Database, text: &str, created_at: DateTime<Utc>) -> Transcript {
        let mut transcript = transcript_with_text(text);
        transcript.created_at = created_at;
        db.save_last_transcript(&transcript).unwrap();
        db.conn
            .execute(
                "UPDATE transcripts SET created_at = ?2 WHERE id = ?1",
                params![transcript.id, created_at.to_rfc3339()],
            )
            .unwrap();
        transcript
    }

    #[test]
    fn search_filters_by_created_at_date_range() {
        let db = Database::in_memory().unwrap();
        // Anchor inside the default 30-day retention window (and not in the
        // future) so the save path's retention sweep keeps every row.
        let base = Utc::now() - Duration::days(20);
        let early = save_with_created_at(&db, "early one", base);
        let middle = save_with_created_at(&db, "middle one", base + Duration::days(5));
        let late = save_with_created_at(&db, "late one", base + Duration::days(10));

        // Inclusive lower bound only.
        let from_only = db
            .search_transcripts(
                None,
                false,
                Some(&(base + Duration::days(5)).to_rfc3339()),
                None,
                TranscriptSort::OldestFirst,
                10,
                0,
            )
            .unwrap();
        assert_eq!(from_only.total, 2);
        assert_eq!(from_only.transcripts[0].id, middle.id);
        assert_eq!(from_only.transcripts[1].id, late.id);

        // Exclusive upper bound only: `to` is half-open, so a row exactly at the
        // `to` instant (here `middle`, at base + 5 days) is EXCLUDED. Only the
        // strictly-earlier `early` row remains.
        let to_only = db
            .search_transcripts(
                None,
                false,
                None,
                Some(&(base + Duration::days(5)).to_rfc3339()),
                TranscriptSort::OldestFirst,
                10,
                0,
            )
            .unwrap();
        assert_eq!(to_only.total, 1);
        assert_eq!(to_only.transcripts[0].id, early.id);

        // To include `middle`, the exclusive `to` must sit strictly after it.
        let to_just_past_middle = db
            .search_transcripts(
                None,
                false,
                None,
                Some(&(base + Duration::days(5) + Duration::milliseconds(1)).to_rfc3339()),
                TranscriptSort::OldestFirst,
                10,
                0,
            )
            .unwrap();
        assert_eq!(to_just_past_middle.total, 2);
        assert_eq!(to_just_past_middle.transcripts[0].id, early.id);
        assert_eq!(to_just_past_middle.transcripts[1].id, middle.id);

        // Both bounds: a half-open window [from, to) that captures only the
        // middle row (from inclusive at <= middle, to exclusive past middle).
        let windowed = db
            .search_transcripts(
                None,
                false,
                Some(&(base + Duration::days(1)).to_rfc3339()),
                Some(&(base + Duration::days(9)).to_rfc3339()),
                TranscriptSort::default(),
                10,
                0,
            )
            .unwrap();
        assert_eq!(windowed.total, 1);
        assert_eq!(windowed.transcripts[0].id, middle.id);
    }

    #[test]
    fn search_honors_each_sort_order() {
        let db = Database::in_memory().unwrap();
        // Inside the default 30-day retention window so saves don't purge rows.
        let base = Utc::now() - Duration::days(10);
        // oldest + shortest
        let first = save_with_created_at(&db, "short", base);
        // newest, medium length
        let second = save_with_created_at(&db, "medium length text", base + Duration::days(2));
        // middle date, longest text
        let third = save_with_created_at(
            &db,
            "the longest text of the three by far",
            base + Duration::days(1),
        );

        let newest = db
            .search_transcripts(None, false, None, None, TranscriptSort::NewestFirst, 10, 0)
            .unwrap();
        assert_eq!(
            newest
                .transcripts
                .iter()
                .map(|t| t.id.as_str())
                .collect::<Vec<_>>(),
            vec![second.id.as_str(), third.id.as_str(), first.id.as_str()]
        );

        let oldest = db
            .search_transcripts(None, false, None, None, TranscriptSort::OldestFirst, 10, 0)
            .unwrap();
        assert_eq!(
            oldest
                .transcripts
                .iter()
                .map(|t| t.id.as_str())
                .collect::<Vec<_>>(),
            vec![first.id.as_str(), third.id.as_str(), second.id.as_str()]
        );

        let longest = db
            .search_transcripts(None, false, None, None, TranscriptSort::Longest, 10, 0)
            .unwrap();
        assert_eq!(longest.transcripts[0].id, third.id);
        // The shortest text sorts last under Longest.
        assert_eq!(longest.transcripts[2].id, first.id);
    }

    #[test]
    fn combine_transcripts_orders_oldest_first_and_joins() {
        let db = Database::in_memory().unwrap();
        // Inside the default 30-day retention window so saves don't purge rows.
        let base = Utc::now() - Duration::days(10);
        let newest = save_with_created_at(&db, "third", base + Duration::days(2));
        let oldest = save_with_created_at(&db, "first", base);
        let middle = save_with_created_at(&db, "second", base + Duration::days(1));

        // Ids passed out of chronological order; result is oldest-first.
        let combined = db
            .combine_transcripts(
                &[newest.id.clone(), oldest.id.clone(), middle.id.clone()],
                "\n\n",
            )
            .unwrap();
        assert_eq!(combined, "first\n\nsecond\n\nthird");

        // A custom separator is honored.
        let with_sep = db
            .combine_transcripts(&[oldest.id.clone(), middle.id.clone()], " | ")
            .unwrap();
        assert_eq!(with_sep, "first | second");

        // Unresolved ids are skipped; resolved ones still combine.
        let with_missing = db
            .combine_transcripts(&["tx_missing".to_string(), oldest.id.clone()], "\n\n")
            .unwrap();
        assert_eq!(with_missing, "first");

        // No id resolving is an error.
        assert!(db
            .combine_transcripts(&["tx_a".to_string(), "tx_b".to_string()], "\n\n")
            .is_err());
    }

    /// Saved this many minutes ago, as a recording that ended then.
    fn recorded(text: &str, minutes: i64, is_note: bool) -> Transcript {
        let mut said = Transcript::new_last_buffer(text, None, None, None).unwrap();
        said.duration_ms = Some(1_000);
        said.origin = Some(TranscriptOrigin::Spoken);
        said.created_at = Utc::now() - Duration::minutes(minutes);
        said.is_note = is_note;
        said
    }

    #[test]
    fn the_last_recording_and_the_last_note_are_the_users_own() {
        let mut db = Database::in_memory().unwrap();
        assert!(db.last_recorded().unwrap().is_none() && db.last_note().unwrap().is_none());
        let texts = |db: &Database| {
            [db.last_recorded().unwrap(), db.last_note().unwrap()]
                .map(|found| found.map(|found| found.text).unwrap_or_default())
        };

        let said = recorded("a dictation", 9, false);
        db.save_last_transcript(&said).unwrap();
        assert_eq!(texts(&db), ["a dictation", ""]);
        db.save_note_transcript(&recorded("a note", 8, true))
            .unwrap();
        assert_eq!(texts(&db), ["a note", "a note"]);

        // What was never recorded here: a combined note is the user's own
        // all the same, an assistant's and the phone's are not.
        let mut combined = recorded("combined", 7, true);
        combined.duration_ms = None;
        combined.origin = Some(TranscriptOrigin::Combined);
        db.save_note_transcript(&combined).unwrap();
        let mut saved = recorded("by an assistant", 6, true);
        saved.duration_ms = None;
        saved.origin = Some(TranscriptOrigin::Assistant);
        db.save_note_transcript(&saved).unwrap();
        bring_in_from_the_phone(&mut db, vec![note_from_the_phone("tx_phone", Utc::now())]);
        assert_eq!(texts(&db), ["a note", "combined"]);

        // With "Keep history" off only the buffer has it.
        let unkept = recorded("not in History", 5, false);
        db.save_last_transcript_with_history(&unkept, false)
            .unwrap();
        assert_eq!(texts(&db), ["not in History", "combined"]);

        // As it is in History now, not as the buffer has it.
        let last = recorded("n8 bilds", 4, false);
        db.save_last_transcript(&last).unwrap();
        db.update_transcript(&last.id, "n8builds").unwrap();
        assert_eq!(texts(&db), ["n8builds", "combined"]);
    }

    #[test]
    fn a_dictation_becomes_a_note_and_one_again() {
        let db = Database::in_memory().unwrap();
        let mut said = recorded("a thought", 3, false);
        said.audio_path = Some("a.wav".into());
        said.model_id = Some("parakeet".into());
        said.analysis = Some("in short".into());
        db.save_last_transcript(&said).unwrap();
        let before = db.get_transcript_by_id(&said.id).unwrap().unwrap();
        assert!(before.analysis.is_some() && before.audio_path.is_some());

        let note = db.set_kind(&said.id, true).unwrap();
        assert_eq!(
            note,
            Transcript {
                is_note: true,
                ..before.clone()
            }
        );
        assert_eq!(db.get_transcript_by_id(&said.id).unwrap(), Some(note));
        assert_eq!(db.last_note().unwrap().unwrap().id, said.id);
        // Ctrl+Alt+V still has it.
        assert_eq!(db.buffer_transcript().unwrap().unwrap().id, said.id);

        assert_eq!(db.set_kind(&said.id, false).unwrap(), before);
        assert_eq!(db.set_kind(&said.id, false).unwrap(), before);
        assert_eq!(db.get_transcript_by_id(&said.id).unwrap(), Some(before));
        assert!(db.last_note().unwrap().is_none());
        assert_eq!(
            db.set_kind("tx_none", true).unwrap_err().code,
            "transcript_not_found"
        );
    }

    /// A note of another device is changed there.
    #[test]
    fn a_note_from_another_device_stays_one() {
        let mut db = Database::in_memory().unwrap();
        bring_in_from_the_phone(&mut db, vec![note_from_the_phone("tx_phone", Utc::now())]);
        assert!(db.set_kind("tx_phone", false).is_err());
        assert_eq!(device_note_states(&db.conn), ["shown"]);
    }

    /// Its new id is everywhere the old one was.
    #[test]
    fn a_new_id_is_known_to_all_that_named_the_old() {
        let db = Database::in_memory().unwrap();
        let said = recorded("a thought", 3, false);
        db.save_last_transcript(&said).unwrap();
        db.conn
            .execute_batch(&format!(
                "INSERT INTO assistant_activity (assistant_id, at, action, note_id)
                 VALUES ('a', '2026-12-01', 'save_note', '{id}'), ('a', '2026-12-01', 'save_note', 'tx_2');
                 INSERT INTO suggestions
                     (id, heard, heard_key, written, source, transcript_ids, state, created_at)
                 VALUES ('s', 'a', 'a', 'b', 'assistant', '[\"tx_2\",\"{id}\"]', 'open', '2026-12-01');",
                id = said.id
            ))
            .unwrap();
        db.set_kind(&said.id, true).unwrap();
        // The other devices have it, and hear that it is gone.
        db.conn
            .execute(
                "INSERT INTO sent_notes (id, rev, hash, removed, created_at, utc_offset_minutes)
                 VALUES (?1, 1, 'h', 0, '2026-12-01T00:00:00+00:00', 0)",
                [&said.id],
            )
            .unwrap();
        db.set_kind(&said.id, false).unwrap();

        let new = db.set_kind(&said.id, true).unwrap().id;
        assert_ne!(new, said.id);
        assert!(db.get_transcript_by_id(&said.id).unwrap().is_none());
        assert_eq!(db.buffer_transcript().unwrap().unwrap().id, new);
        let id = db.get_setting_value(LAST_TRANSCRIPT_ID_KEY).unwrap();
        assert_eq!(id.as_ref(), Some(&new));
        let one = |sql: &str| -> String { db.conn.query_row(sql, [], |row| row.get(0)).unwrap() };
        assert_eq!(
            one("SELECT GROUP_CONCAT(note_id) FROM assistant_activity"),
            format!("{new},tx_2")
        );
        assert_eq!(
            one("SELECT transcript_ids FROM suggestions"),
            format!("[\"tx_2\",\"{new}\"]")
        );
    }
}
