//! GitHub Contents-API backup for the notes-sync feature. One Markdown file
//! per local calendar day, written on each sync from the entries on this
//! computer together with what the file already holds (`crate::day_file`): an
//! entry that has gone from here stays in the backup, unless the person
//! deleted or edited it. Syncing twice yields one file, not doubled entries.
//!
//! Each write is GET-contents (the file and its blob `sha`, which the PUT to
//! update needs; 404 = new file, no sha) then PUT-contents (base64 body +
//! sha). A file that is there but cannot be read is an error and is left as
//! it is, never written over.
//!
//! Only what changed is sent, the newest day first, because GitHub limits
//! writes (about 80 a minute and 500 an hour) and requests: a file that
//! already reads as it should is not written, and a day this run of Scribe
//! has already compared is not even read while its entries here and its file
//! there are the same ([`DaysSeen`]). When GitHub refuses or cannot be
//! reached, the error says whether and when to try again ([`Retry`]).
//!
//! A file GitHub will not take (too large, unreadable, invalid) holds up no
//! other: the rest is sent, and the error at the end names it ([`Rest`]). It
//! is left alone for an hour then, so it costs no write at every dictation.

use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};

use base64::Engine as _;
use chrono::{DateTime, Datelike, FixedOffset, Local, TimeZone, Timelike};
use serde::Serialize;
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::day_file::{self, Place, Removed};
use crate::error::CommandError;
use crate::transcript::Transcript;

mod blob_sha;
mod note_requests;
mod zones;
pub use blob_sha::blob_sha;
pub use note_requests::{ListedFile, Listing, NoteFileError, NotesSeen, Round, Written};
pub(crate) use zones::{Zone, ZonesSeen};

const API_BASE: &str = "https://api.github.com";
const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SyncReport {
    /// Number of note/transcript entries in the daily files written; a day
    /// GitHub already has as it is does not count.
    pub synced_notes: u32,
    /// Number of distinct daily Markdown files created or updated.
    pub files_written: u32,
    /// The backup was turned off, or GitHub disconnected, before it wrote a
    /// file. No failure: that is what was asked for.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub stopped: bool,
}

/// Whether a sync that failed is worth trying again by itself. Not after a
/// sign-in or permission error, or a file GitHub will not take: those need
/// the person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Retry {
    /// GitHub could not be reached, or failed on its side.
    Failed,
    /// GitHub said it is getting too many requests, and for how long to stay
    /// away when it did. Nothing is sent by itself before that.
    Refused(Option<Duration>),
}

/// Why a sync stopped, and whether to try again.
#[derive(Debug)]
pub struct SyncError {
    pub error: CommandError,
    pub retry: Option<Retry>,
    /// Set when only single files could not be backed up: all else was.
    pub rest: Option<Rest>,
}

/// What a sync did besides the files it could not back up.
#[derive(Debug, Default)]
pub struct Rest {
    pub report: SyncReport,
    /// The days, as in [`Removed::day`], whose file was not backed up.
    pub days_left: Vec<String>,
}

impl From<CommandError> for SyncError {
    fn from(error: CommandError) -> Self {
        Self {
            error,
            retry: None,
            rest: None,
        }
    }
}

/// The code of the error that ends a sync nobody wants any more.
const STOPPED: &str = "github_backup_stopped";

impl SyncError {
    /// The backup was turned off, or GitHub disconnected, while it ran.
    pub(crate) fn stopped() -> Self {
        CommandError::new(
            STOPPED,
            "The backup was stopped, because it was turned off.",
        )
        .into()
    }

    pub(crate) fn is_stopped(&self) -> bool {
        self.error.code == STOPPED
    }
}

/// How long a file GitHub did not take is left alone.
const LEAVE_REJECTED: Duration = Duration::from_secs(60 * 60);

/// So many files not taken in a row are no longer about single files: the
/// sync stops, in place of having the whole history rejected one by one.
const REJECTED_IN_A_ROW: usize = 5;

/// The daily files this run of Scribe has compared with the backup, so an
/// unchanged day is not read again after every dictation. In memory only:
/// the first sync after a start reads every day.
#[derive(Debug, Default)]
pub struct DaysSeen {
    repo: String,
    files: HashMap<String, SeenDay>,
    /// Files GitHub did not take, by path.
    rejected: HashMap<String, Rejected>,
}

impl DaysSeen {
    /// Forgets everything when it was about another repository.
    fn turn_to(&mut self, repo: String) {
        if self.repo != repo {
            *self = Self {
                repo,
                ..Self::default()
            };
        }
    }

    /// The person asked for a backup now: rejected files are tried again too.
    pub fn try_rejected_again(&mut self) {
        self.rejected.clear();
    }
}

#[derive(Debug)]
struct Rejected {
    /// Left alone until then.
    until: Instant,
    why: String,
}

/// The files one sync could not back up, and why each.
#[derive(Default)]
struct NotTaken {
    files: Vec<(String, String)>,
    in_a_row: usize,
    /// One of them only kept changing: worth trying again soon.
    passing: bool,
}

impl NotTaken {
    /// The error that names them, by path only: no text of theirs, and not
    /// the account or the repository.
    fn error(self, rest: Option<Rest>) -> SyncError {
        let what = match self.files.as_slice() {
            [(path, why)] => format!("{path}: {why}"),
            [(one, _), (two, _)] => format!("2 files: {one} and {two}"),
            [(one, _), (two, _), more @ ..] => {
                format!(
                    "{} files: {one}, {two} and {} more",
                    more.len() + 2,
                    more.len()
                )
            }
            [] => "a file".to_string(),
        };
        let again = if self.passing {
            "Scribe tries again by itself."
        } else {
            "Scribe tries again with a backup an hour later, or when you press Sync now."
        };
        SyncError {
            error: CommandError::new(
                "github_file_rejected",
                format!("Could not back up {what}. {again}"),
            ),
            retry: self.passing.then_some(Retry::Failed),
            rest,
        }
    }
}

/// Why one file was not updated.
#[derive(Debug)]
enum FileError {
    /// Nothing more can be sent now.
    Stop(SyncError),
    /// GitHub will not take this file, or its text cannot be had there.
    Rejected(String),
    /// The file changed there each time between the read and the write.
    KeptChanging,
}

impl From<SyncError> for FileError {
    fn from(error: SyncError) -> Self {
        Self::Stop(error)
    }
}

#[derive(Debug)]
struct SeenDay {
    /// Hash of the day's entries on this computer when they were compared.
    here: [u8; 32],
    /// The file's blob sha on GitHub, which then held all of them.
    sha: String,
}

/// One day of a sync.
struct Day {
    path: String,
    /// The entries on this computer, as a file of their own.
    here: String,
    hash: [u8; 32],
    items: u32,
    gone: Vec<Removed>,
}

/// A handle to the GitHub Contents API for one access token and one repo. The
/// base URL is a field so tests can point it at a local mock server.
pub struct GitHubBackup<'a> {
    client: reqwest::blocking::Client,
    token: String,
    owner: String,
    repo: String,
    api: String,
    /// Asked before each request ([`GitHubBackup::while_wanted`]).
    wanted: &'a dyn Fn() -> bool,
}

/// True only for a repository nobody but its collaborators can read.
/// GitHub reports an enterprise "internal" repository as `private: true` with
/// `visibility: "internal"`, and every member of the enterprise can read it,
/// so `visibility` decides when present; the `private` flag is only the
/// fallback for responses that omit it.
fn repo_is_private(repo: &serde_json::Value) -> bool {
    match repo.get("visibility").and_then(|v| v.as_str()) {
        Some(visibility) => visibility == "private",
        None => repo.get("private").and_then(|v| v.as_bool()) == Some(true),
    }
}

impl<'a> GitHubBackup<'a> {
    /// Builds a backup handle for `owner/name`. Errors when `repo_slug` is not
    /// exactly "owner/name".
    pub fn new(token: impl Into<String>, repo_slug: &str) -> Result<Self, CommandError> {
        let mut parts = repo_slug.split('/');
        let owner = parts.next().unwrap_or("").trim().to_string();
        let repo = parts.next().unwrap_or("").trim().to_string();
        if owner.is_empty() || repo.is_empty() || parts.next().is_some() {
            return Err(failure(format!(
                "The GitHub repository must be in \"owner/name\" form, got \"{repo_slug}\"."
            )));
        }
        Ok(Self {
            client: reqwest::blocking::Client::builder()
                .user_agent(concat!("Scribe/", env!("CARGO_PKG_VERSION")))
                .build()
                .map_err(|error| failure(error.to_string()))?,
            token: token.into(),
            owner,
            repo,
            api: API_BASE.to_string(),
            wanted: &|| true,
        })
    }

    /// The same, but once `wanted` says no it asks GitHub for nothing more:
    /// the sync ends with [`SyncError::stopped`]. A file is written by one
    /// request, so none is left half-written.
    pub(crate) fn while_wanted<'b>(self, wanted: &'b dyn Fn() -> bool) -> GitHubBackup<'b> {
        GitHubBackup { wanted, ..self }
    }

    fn check_wanted(&self) -> Result<(), SyncError> {
        if (self.wanted)() {
            Ok(())
        } else {
            Err(SyncError::stopped())
        }
    }

    /// Writes each note into its day's `YYYY-MM/YYYY-MM-DD.md` file at the repo
    /// root (caller passes the full set for each day from the DB), and takes
    /// the notes in `removed` out of theirs.
    pub fn sync_notes(
        &self,
        notes: &[Transcript],
        removed: &[Removed],
        seen: &mut DaysSeen,
    ) -> Result<SyncReport, SyncError> {
        self.sync_days(notes, removed, true, seen)
    }

    /// Writes the file at `path` in the repo (created or replaced), for files
    /// Scribe keeps as they are, such as `scribe/replacements.txt`: `content`
    /// is given what is there now and says what to write, or `None` to leave
    /// it. Returns whether it was written: not when it already reads so.
    pub fn sync_file(
        &self,
        path: &str,
        seen: &mut DaysSeen,
        content: impl Fn(Option<&str>) -> Option<String>,
    ) -> Result<bool, SyncError> {
        self.ensure_repo()?;
        seen.turn_to(format!("{}/{}", self.owner, self.repo));
        let mut not_taken = NotTaken::default();
        match self.try_file(path, seen, &mut not_taken, content)? {
            Some(update) => Ok(update.written),
            None => Err(not_taken.error(Some(Rest::default()))),
        }
    }

    /// Updates one file of a sync. `None` when it could not be backed up but
    /// the others can: it is added to `not_taken`, and left alone for a while.
    fn try_file(
        &self,
        path: &str,
        seen: &mut DaysSeen,
        not_taken: &mut NotTaken,
        content: impl Fn(Option<&str>) -> Option<String>,
    ) -> Result<Option<Update>, SyncError> {
        if let Some(rejected) = seen.rejected.get(path) {
            if Instant::now() < rejected.until {
                let why = rejected.why.clone();
                not_taken.files.push((path.to_string(), why));
                return Ok(None);
            }
        }
        let why = match self.update_file(path, content) {
            Ok(update) => {
                seen.rejected.remove(path);
                not_taken.in_a_row = 0;
                return Ok(Some(update));
            }
            Err(FileError::Stop(error)) => return Err(error),
            Err(FileError::KeptChanging) => {
                not_taken.passing = true;
                "it kept changing on GitHub".to_string()
            }
            Err(FileError::Rejected(why)) => {
                let until = Instant::now() + LEAVE_REJECTED;
                let rejected = Rejected {
                    until,
                    why: why.clone(),
                };
                seen.rejected.insert(path.to_string(), rejected);
                why
            }
        };
        not_taken.in_a_row += 1;
        log::warn!("GitHub backup leaves out {path}: {why}");
        not_taken.files.push((path.to_string(), why));
        if not_taken.in_a_row >= REJECTED_IN_A_ROW {
            return Err(std::mem::take(not_taken).error(None));
        }
        Ok(None)
    }

    /// Backs up *every* supplied transcript into a DISTINCT `transcripts/`
    /// top-level folder, grouped by `YYYY-MM` with one daily Markdown file per
    /// local calendar day — mirroring `sync_notes` but for the full-history dump
    /// rather than the curated notes log.
    pub fn sync_all_transcripts(
        &self,
        transcripts: &[Transcript],
        removed: &[Removed],
        seen: &mut DaysSeen,
    ) -> Result<SyncReport, SyncError> {
        self.sync_days(transcripts, removed, false, seen)
    }

    /// The daily files of `items`, all notes or all dictations: each the
    /// day's items here together with what only the backup has, less what was
    /// removed here (`day_file::merge`). The newest day first: when GitHub
    /// stops taking files partway, today's is there. A file that cannot be
    /// backed up is passed over, and named in the error at the end.
    fn sync_days(
        &self,
        items: &[Transcript],
        removed: &[Removed],
        note: bool,
        seen: &mut DaysSeen,
    ) -> Result<SyncReport, SyncError> {
        self.ensure_repo()?;
        seen.turn_to(format!("{}/{}", self.owner, self.repo));

        let mut by_day: BTreeMap<String, Vec<&Transcript>> = BTreeMap::new();
        for item in items {
            by_day.entry(day_of(item)).or_default().push(item);
        }
        // A day whose last entry here was deleted has a file to change too.
        let removed = || removed.iter().filter(|gone| gone.note == note);
        for day in removed().flat_map(Removed::days) {
            by_day.entry(day.to_string()).or_default();
        }

        let mut days = Vec::new();
        for (day, mut day_items) in by_day.into_iter().rev() {
            day_items.sort_by_key(|item| item.created_at);
            let here = if day_items.is_empty() {
                String::new()
            } else {
                render_day(&day, &day_items, note)
            };
            let gone = removed()
                .filter_map(|gone| gone.only_on(|other| other == day))
                .collect();
            let folder = if note { "" } else { "transcripts/" };
            days.push(Day {
                path: format!("{folder}{}/{day}.md", day.get(..7).unwrap_or(&day)),
                hash: Sha256::digest(here.as_bytes()).into(),
                here,
                items: day_items.len() as u32,
                gone,
            });
        }

        // The sha a day's file had when it was compared, when nothing has
        // changed on this computer since.
        let compared = |seen: &DaysSeen, day: &Day| {
            let file = seen.files.get(&day.path)?;
            (day.gone.is_empty() && file.here == day.hash).then(|| file.sha.clone())
        };
        // One request says which files are still the same there, in place of
        // reading each.
        let unchanged_here = days.iter().filter(|day| compared(seen, day).is_some());
        let there_now = if unchanged_here.count() > 1 {
            self.file_shas()?
        } else {
            HashMap::new()
        };

        let mut report = SyncReport::default();
        let mut not_taken = NotTaken::default();
        for day in days {
            if compared(seen, &day).is_some_and(|sha| there_now.get(&day.path) == Some(&sha)) {
                continue;
            }
            let update = self.try_file(&day.path, seen, &mut not_taken, |there| {
                day_file::merge(&day.here, there, &day.gone, note)
            })?;
            let Some(update) = update else {
                continue;
            };
            if update.written {
                report.files_written += 1;
                report.synced_notes += day.items;
            }
            match update.sha {
                Some(sha) => seen.files.insert(
                    day.path,
                    SeenDay {
                        here: day.hash,
                        sha,
                    },
                ),
                None => seen.files.remove(&day.path),
            };
        }
        if not_taken.files.is_empty() {
            return Ok(report);
        }
        let days_left = not_taken.files.iter().map(|(path, _)| file_day(path));
        let rest = Rest {
            report,
            days_left: days_left.collect(),
        };
        Err(not_taken.error(Some(rest)))
    }

    /// The blob sha of every file in the repository, by path. A file it does
    /// not name, or none at all when GitHub cannot list them (an empty
    /// repository, one too large for a single answer), is simply read.
    fn file_shas(&self) -> Result<HashMap<String, String>, SyncError> {
        let url = format!(
            "{}/repos/{}/{}/git/trees/HEAD?recursive=1",
            self.api, self.owner, self.repo
        );
        let (_, json) = self.get_json(&url)?;
        let field = |entry: &serde_json::Value, name: &str| {
            entry.get(name).and_then(|v| v.as_str()).map(str::to_owned)
        };
        Ok(json
            .get("tree")
            .and_then(|tree| tree.as_array())
            .into_iter()
            .flatten()
            .filter_map(|entry| Some((field(entry, "path")?, field(entry, "sha")?)))
            .collect())
    }

    /// Ensures the target repo exists and is private. GitHub App installations
    /// deliberately have Contents access without repository-administration
    /// access, so a missing or unselected repository must be prepared on GitHub.
    pub fn ensure_repo(&self) -> Result<(), SyncError> {
        let url = format!("{}/repos/{}/{}", self.api, self.owner, self.repo);
        let (status, json) = self.get_json(&url)?;
        if status.is_success() {
            // Privacy guard: Scribe only ever backs up to a PRIVATE repo. If the
            // existing repo is public (or its visibility can't be confirmed),
            // refuse rather than upload note text where anyone can read it.
            if !repo_is_private(&json) {
                return Err(CommandError::new(
                    "github_repo_public",
                    format!(
                        "The repository {}/{} is public. Scribe only backs up to a PRIVATE repo. \
                         Make it private on GitHub, or choose a different repo.",
                        self.owner, self.repo
                    ),
                )
                .into());
            }
            return Ok(());
        }
        if status.as_u16() != 404 {
            return Err(http_failure(
                status,
                format!(
                    "GitHub returned HTTP {status} checking the repository {}/{}.",
                    self.owner, self.repo
                ),
            ));
        }

        Err(CommandError::new(
            "github_repo_missing",
            format!(
                "The private repository {}/{} was not found or is not installed for \
                 Scribe Local Backup. Create it on GitHub, grant the app access to it, \
                 then retry.",
                self.owner, self.repo
            ),
        )
        .into())
    }

    /// GET the file (None on 404), then PUT what `content` makes of it (base64,
    /// with the sha when updating); nothing is written when it answers None,
    /// or just what the file already holds. On a conflict only, GET it again,
    /// as it changed or was added meanwhile, and retry once.
    fn update_file(
        &self,
        path: &str,
        content: impl Fn(Option<&str>) -> Option<String>,
    ) -> Result<Update, FileError> {
        for _ in 0..2 {
            let there = self.get_file(path)?;
            let before = there.as_ref().map(|file| file.text.as_str());
            let next = content(before).filter(|next| before != Some(next));
            let sha = there.map(|file| file.sha);
            let Some(next) = next else {
                return Ok(Update {
                    written: false,
                    sha,
                });
            };
            match self.put_contents(path, &next, sha.as_deref())? {
                PutOutcome::Ok(sha) => return Ok(Update { written: true, sha }),
                PutOutcome::Conflict => {}
            }
        }
        Err(FileError::KeptChanging)
    }

    /// GET `contents/{path}`: the file on 200, None on 404, error otherwise,
    /// also for a file that is there but whose text did not come with it.
    fn get_file(&self, path: &str) -> Result<Option<RemoteFile>, FileError> {
        let url = self.contents_url(path);
        let unreadable = || {
            FileError::Rejected(
                "it could not be read on GitHub, so it was left as it is".to_string(),
            )
        };
        let (status, text) = self.get_text(&url, "application/vnd.github+json")?;
        if status.as_u16() == 404 {
            return Ok(None);
        }
        if about_the_file(status, &text) {
            return Err(unreadable());
        }
        if !status.is_success() {
            let message = format!("GitHub returned HTTP {status} reading {path}.");
            return Err(http_failure(status, message).into());
        }
        let json: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        let field = |name: &str| json.get(name).and_then(|v| v.as_str());
        let sha = field("sha").ok_or_else(unreadable)?.to_string();
        // Past 1 MB GitHub answers without the text ("encoding": "none"): it
        // is asked for on its own then.
        let text = if field("encoding") == Some("base64") {
            let mut encoded = field("content").ok_or_else(unreadable)?.to_string();
            encoded.retain(|c| !c.is_ascii_whitespace());
            base64::engine::general_purpose::STANDARD
                .decode(encoded)
                .ok()
                .and_then(|bytes| String::from_utf8(bytes).ok())
        } else {
            let (status, text) = self.get_text(&url, "application/vnd.github.raw+json")?;
            if about_the_file(status, &text) {
                return Err(unreadable());
            }
            if !status.is_success() {
                let message = format!(
                    "Could not read {path} from GitHub (HTTP {status}), so it was left as it is."
                );
                return Err(http_failure(status, message).into());
            }
            Some(text)
        };
        let text = text.ok_or_else(unreadable)?;
        Ok(Some(RemoteFile { sha, text }))
    }

    /// PUT `contents/{path}` with base64 content (+ sha when updating). Returns
    /// `Conflict` when the file is not as it was read, so the caller can fetch
    /// it again and retry: a 409, or a 422 that misses the sha of a file that
    /// was not there before. Any other non-success status (incl. 422 validation
    /// errors) is a hard `Err`, as is a 409 that is a rule of the repository.
    fn put_contents(
        &self,
        path: &str,
        content: &str,
        sha: Option<&str>,
    ) -> Result<PutOutcome, FileError> {
        self.check_wanted()?;
        let url = self.contents_url(path);
        let mut body = json!({
            "message": format!("scribe: notes {}", file_day(path)),
            "content": base64::engine::general_purpose::STANDARD.encode(content.as_bytes()),
        });
        if let Some(sha) = sha {
            body["sha"] = json!(sha);
        }
        let response = self
            .client
            .put(&url)
            .timeout(TIMEOUT)
            .header("Authorization", self.bearer())
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .body(body.to_string())
            .send()
            .map_err(|error| passing(format!("Could not write to GitHub. {error}")))?;
        let (status, text) = answer(response)?;
        if status.is_success() {
            let json: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
            let sha = json.pointer("/content/sha").and_then(|v| v.as_str());
            return Ok(PutOutcome::Ok(sha.map(str::to_owned)));
        }
        // A rule of the repository answers 409 as well. One that found a secret
        // is about this file; any other would stop every file.
        if let Some(rule) = rule_of_the_repository(status, &text) {
            return Err(match rule {
                Rule::Secret => FileError::Rejected(
                    "a rule of the repository says it holds a secret".to_string(),
                ),
                Rule::Other => FileError::Stop(
                    failure("A rule of the GitHub repository does not let Scribe write to it.")
                        .into(),
                ),
            });
        }
        // Any other 422 is a validation error (e.g. the file is too large):
        // fetching the sha again won't help.
        let added_meanwhile = status.as_u16() == 422
            && sha.is_none()
            && text.contains("sha")
            && text.contains("wasn't supplied");
        if status.as_u16() == 409 || added_meanwhile {
            return Ok(PutOutcome::Conflict);
        }
        if about_the_file(status, &text) {
            return Err(FileError::Rejected(format!(
                "GitHub did not accept it (HTTP {})",
                status.as_u16()
            )));
        }
        let message = format!(
            "GitHub returned HTTP {status} writing {path}. {}",
            truncate(&text, 300)
        );
        Err(http_failure(status, message).into())
    }

    /// GET a URL with the GitHub headers, returning (status, parsed-json). A
    /// non-2xx status is NOT an error here so callers can inspect 404/409/422;
    /// only a 401 and a refusal are.
    fn get_json(&self, url: &str) -> Result<(reqwest::StatusCode, serde_json::Value), SyncError> {
        let (status, text) = self.get_text(url, "application/vnd.github+json")?;
        let json = if text.trim().is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::from_str(&text).unwrap_or(serde_json::Value::Null)
        };
        Ok((status, json))
    }

    /// GET a URL as `accept`, returning (status, body).
    fn get_text(
        &self,
        url: &str,
        accept: &str,
    ) -> Result<(reqwest::StatusCode, String), SyncError> {
        self.check_wanted()?;
        let response = self
            .client
            .get(url)
            .timeout(TIMEOUT)
            .header("Authorization", self.bearer())
            .header("Accept", accept)
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .map_err(|error| passing(format!("Could not reach GitHub. {error}")))?;
        answer(response)
    }

    fn contents_url(&self, path: &str) -> String {
        format!(
            "{}/repos/{}/{}/contents/{}",
            self.api,
            self.owner,
            self.repo,
            encode_path(path)
        )
    }

    fn bearer(&self) -> String {
        format!("Bearer {}", self.token)
    }

    #[cfg(test)]
    pub(crate) fn with_base(token: &str, owner: &str, repo: &str, base: &str) -> Self {
        Self {
            client: reqwest::blocking::Client::new(),
            token: token.to_string(),
            owner: owner.to_string(),
            repo: repo.to_string(),
            api: base.to_string(),
            wanted: &|| true,
        }
    }
}

enum PutOutcome {
    /// Written; the new file's blob sha when the answer names it.
    Ok(Option<String>),
    Conflict,
}

/// A file as [`GitHubBackup::update_file`] leaves it.
#[derive(Debug)]
struct Update {
    written: bool,
    /// Its blob sha; `None` when there is no file or GitHub did not say.
    sha: Option<String>,
}

/// GitHub's answer, or the error of one that ends the sync whatever was
/// asked: a sign-in that no longer holds, or a refusal to take more requests.
fn answer(
    response: reqwest::blocking::Response,
) -> Result<(reqwest::StatusCode, String), SyncError> {
    let status = response.status();
    if status.as_u16() == 401 {
        return Err(unauthorized().into());
    }
    let headers = response.headers().clone();
    let text = response
        .text()
        .map_err(|error| passing(format!("Could not read GitHub's response. {error}")))?;
    if let Some(wait) = refusal(status, &headers, &text) {
        return Err(refused(wait));
    }
    Ok((status, text))
}

/// GitHub takes no more requests, for `wait` when it says how long.
fn refused(wait: Option<Duration>) -> SyncError {
    SyncError {
        error: CommandError::new(
            "github_rate_limited",
            "GitHub is taking no more requests for now. \
             Scribe backs up the rest by itself in a while.",
        ),
        retry: Some(Retry::Refused(wait)),
        rest: None,
    }
}

/// Whether an answer turns down the one file asked for, and says nothing
/// about the others: invalid or too large. A file over 100 MB is a 403, with
/// `too_large` in it; any other 403 is a missing permission.
fn about_the_file(status: reqwest::StatusCode, body: &str) -> bool {
    match status.as_u16() {
        400 | 413 | 422 => true,
        403 => body.contains("too_large"),
        _ => false,
    }
}

enum Rule {
    /// It found something in the file that looks like a key or a password.
    Secret,
    Other,
}

/// The rule of the repository (push protection, a protected branch) that kept
/// a write out, when the answer says it was one.
fn rule_of_the_repository(status: reqwest::StatusCode, body: &str) -> Option<Rule> {
    if !matches!(status.as_u16(), 403 | 409 | 422) {
        return None;
    }
    let body = body.to_lowercase();
    let says = |words: &[&str]| words.iter().any(|words| body.contains(words));
    if says(&["secret detected", "push protection", "secret scanning"]) {
        Some(Rule::Secret)
    } else if says(&[
        "rule violation",
        "protected branch",
        "pull request",
        // How GitHub words the rules of a protected branch.
        "approving review",
        "required status check",
    ]) {
        Some(Rule::Other)
    } else {
        None
    }
}

/// The longest wait taken from GitHub's word.
const LONGEST_REFUSAL: Duration = Duration::from_secs(24 * 60 * 60);

/// Whether GitHub refuses for the number of requests, and for how long when
/// it says: `Retry-After`, or the time its hourly allowance starts again. It
/// answers 403 as well as 429 for that, so a 403 counts only with a sign of
/// it; any other 403 is a missing permission.
fn refusal(
    status: reqwest::StatusCode,
    headers: &reqwest::header::HeaderMap,
    body: &str,
) -> Option<Option<Duration>> {
    let header = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
    let unix_time = |date: &str| {
        let date = chrono::DateTime::parse_from_rfc2822(date.trim()).ok()?;
        Some(date.timestamp())
    };
    // By GitHub's own clock, as this computer's may be wrong.
    let now = header("date")
        .and_then(unix_time)
        .unwrap_or_else(|| chrono::Utc::now().timestamp());
    // In seconds, or as the date to wait for.
    let retry_after = header("retry-after")
        .and_then(|value| {
            let seconds = value.trim().parse().ok();
            seconds.or_else(|| Some(unix_time(value)?.saturating_sub(now).max(0) as u64))
        })
        .map(|seconds| Duration::from_secs(seconds).min(LONGEST_REFUSAL));
    let asks_to_wait = header("retry-after").is_some();
    let used_up = header("x-ratelimit-remaining") == Some("0");
    let says_so = || {
        let body = body.to_lowercase();
        // The second is how GitHub used to put it.
        body.contains("rate limit") || body.contains("abuse detection")
    };
    let limited = match status.as_u16() {
        429 => true,
        403 => used_up || asks_to_wait || says_so(),
        503 => asks_to_wait,
        _ => false,
    };
    if !limited {
        return None;
    }
    let reset = || {
        let at: i64 = header("x-ratelimit-reset")?.parse().ok()?;
        // The allowance is an hour's, so the wait is never longer.
        let seconds = at.saturating_sub(now).clamp(0, 3600) as u64;
        Some(Duration::from_secs(seconds + 1))
    };
    Some(retry_after.or_else(|| used_up.then(reset).flatten()))
}

/// A file in the repository, as it is now.
struct RemoteFile {
    sha: String,
    text: String,
}

/// The local calendar day an entry is filed under, so the file names match
/// what the owner sees on his clock, not UTC.
fn day_of(item: &Transcript) -> String {
    day_at(&item.created_at.with_timezone(&Local))
}

fn day_at<Tz: TimeZone>(at: &DateTime<Tz>) -> String {
    at.date_naive().format("%Y-%m-%d").to_string()
}

/// One day's file from the notes, or the dictations, of that day alone.
fn render_day(day: &str, items: &[&Transcript], note: bool) -> String {
    if note {
        render_daily(day, items)
    } else {
        render_transcripts_daily(day, items)
    }
}

/// What the next sync takes out of the backup when `item`, as it is now, is
/// deleted or its words are replaced: from the file of the day it has in each
/// time zone the backup may have been written in.
pub(crate) fn removal_of(item: &Transcript, zones: &ZonesSeen) -> Vec<Removed> {
    let offsets = zones.offsets_of(item).into_iter();
    let places: Vec<Place> = offsets
        .filter_map(|offset| {
            let there = FixedOffset::east_opt(offset * 60)?;
            let at = item.created_at.with_timezone(&there);
            Some(Place {
                day: day_at(&at),
                time: format_time(&at),
            })
        })
        .collect();
    let Some((first, also)) = places.split_first() else {
        return Vec::new();
    };
    let rendered = render_day(&first.day, &[item], item.is_note);
    day_file::removed(first, also, item.is_note, &rendered)
}

/// The day component of a daily file path (the file stem), used in the commit
/// message. E.g. `2026-06/2026-06-12.md` → `2026-06-12`.
fn file_day(path: &str) -> String {
    path.rsplit('/')
        .next()
        .and_then(|name| name.strip_suffix(".md"))
        .unwrap_or(path)
        .to_string()
}

/// Renders one day's notes into the daily Markdown file.
fn render_daily(day: &str, notes: &[&Transcript]) -> String {
    // Friendly heading, e.g. "# June 12, 2026" (falls back to the raw day).
    let heading = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d")
        .map(|date| format!("{} {}, {}", date.format("%B"), date.day(), date.year()))
        .unwrap_or_else(|_| day.to_string());
    let mut out = format!("# {heading}\n\n");
    for note in notes {
        out.push_str(&format!("**{}**\n\n", local_time(note)));
        out.push_str(note.text.trim());
        out.push('\n');
        // Show a summary only when the note has actually been analyzed — no
        // empty "Summary: —" clutter. Rendered as a blockquote so it reads as
        // a set-apart note, handling multi-line LLM output cleanly.
        if let Some(summary) = note
            .analysis
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            out.push('\n');
            for line in summary.lines() {
                out.push_str(&format!("> {line}\n"));
            }
        }
        out.push('\n');
    }
    out
}

/// Renders one day's transcripts into the daily Markdown file for the
/// full-history backup. Like `render_daily` but plainer: a timestamped entry
/// per transcript with its text (no analysis blockquote — the transcript dump
/// is the raw record, the notes log carries the summaries).
fn render_transcripts_daily(day: &str, transcripts: &[&Transcript]) -> String {
    let heading = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d")
        .map(|date| format!("{} {}, {}", date.format("%B"), date.day(), date.year()))
        .unwrap_or_else(|_| day.to_string());
    let mut out = format!("# {heading}\n\n");
    for transcript in transcripts {
        out.push_str(&format!("**{}**\n\n", local_time(transcript)));
        out.push_str(transcript.text.trim());
        out.push('\n');
        out.push('\n');
    }
    out
}

/// The time an entry is written with, on the PC's clock.
fn local_time(item: &Transcript) -> String {
    format_time(&item.created_at.with_timezone(&Local))
}

/// 12-hour time like "3:51 PM" (no leading zero on the hour).
fn format_time(at: &impl Timelike) -> String {
    let (hour12, meridiem) = match at.hour() {
        0 => (12, "AM"),
        hour @ 1..=11 => (hour, "AM"),
        12 => (12, "PM"),
        hour => (hour - 12, "PM"),
    };
    format!("{}:{:02} {}", hour12, at.minute(), meridiem)
}

/// Percent-encodes a Contents-API path, keeping '/' as the segment separator
/// but escaping reserved chars within each segment (unreserved set passes
/// through).
fn encode_path(path: &str) -> String {
    path.split('/')
        .map(encode_segment)
        .collect::<Vec<_>>()
        .join("/")
}

fn encode_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn failure(message: impl Into<String>) -> CommandError {
    CommandError::new("github_sync_failed", message)
}

/// An error that may be gone the next time: worth trying again.
fn passing(message: impl Into<String>) -> SyncError {
    SyncError {
        error: failure(message),
        retry: Some(Retry::Failed),
        rest: None,
    }
}

/// An answer that was not a success: worth trying again only when the fault
/// was on GitHub's side.
fn http_failure(status: reqwest::StatusCode, message: String) -> SyncError {
    if status.is_server_error() || status.as_u16() == 408 {
        passing(message)
    } else {
        failure(message).into()
    }
}

/// HTTP 401 from GitHub means the stored token was revoked or expired. Distinct
/// code so the caller can prompt a reconnect (and clear the dead token) instead
/// of showing a raw "HTTP 401".
fn unauthorized() -> CommandError {
    CommandError::new(
        "github_unauthorized",
        "Your GitHub connection expired or was revoked. Reconnect it on the GitHub backup page.",
    )
}

fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        let truncated: String = text.chars().take(max_chars).collect();
        format!("{truncated}…")
    }
}

#[cfg(test)]
pub(crate) mod fake_github;

#[cfg(test)]
mod tests {
    use super::fake_github::FakeGitHub;
    use super::*;
    use chrono::{TimeZone, Utc};
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// Sequential HTTP mock: serves `(status, body)` pairs in order, capturing
    /// each request. Mirrors the sequential-mock harness in note_analysis.rs.
    fn mock_server(
        responses: Vec<(u16, String)>,
    ) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let mut requests = Vec::new();
            for (status, body) in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buffer = [0_u8; 65536];
                let mut request = Vec::new();
                loop {
                    let read = stream.read(&mut buffer).unwrap();
                    request.extend_from_slice(&buffer[..read]);
                    let text = String::from_utf8_lossy(&request);
                    if let Some(headers_end) = text.find("\r\n\r\n") {
                        let content_length = text
                            .lines()
                            .find_map(|line| {
                                line.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|value| value.trim().parse::<usize>().unwrap())
                            })
                            .unwrap_or(0);
                        if request.len() >= headers_end + 4 + content_length {
                            break;
                        }
                    }
                }
                requests.push(String::from_utf8_lossy(&request).into_owned());
                let payload = format!(
                    "HTTP/1.1 {} STATUS\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    status,
                    body.len(),
                    body
                );
                stream.write_all(payload.as_bytes()).unwrap();
            }
            requests
        });
        (base, handle)
    }

    /// GitHub's answer for a file that is there: its text in base64, broken
    /// into lines as GitHub sends it.
    fn remote(sha: &str, text: &str) -> String {
        let encoded = base64::engine::general_purpose::STANDARD.encode(text);
        let lines: Vec<&str> = encoded
            .as_bytes()
            .chunks(60)
            .map(|line| std::str::from_utf8(line).unwrap())
            .collect();
        serde_json::json!({
            "sha": sha,
            "encoding": "base64",
            "content": lines.join("\n") + "\n",
        })
        .to_string()
    }

    /// The text a PUT request writes.
    fn put_text(request: &str) -> String {
        assert!(request.starts_with("PUT "), "{request}");
        let body = &request[request.find("\r\n\r\n").unwrap() + 4..];
        let json: serde_json::Value = serde_json::from_str(body).unwrap();
        String::from_utf8(
            base64::engine::general_purpose::STANDARD
                .decode(json["content"].as_str().unwrap())
                .unwrap(),
        )
        .unwrap()
    }

    /// One sync of the dictations in `db`, with what was removed there: how
    /// many files it wrote.
    fn sync_db(db: &crate::db::Database, github: &FakeGitHub, seen: &mut DaysSeen) -> u32 {
        let rows = db.search_dictation_transcripts(100, 0).unwrap().transcripts;
        let removed = db.github_removed_from("alice/notes").unwrap();
        let report = backup_to(github)
            .sync_all_transcripts(&rows, &removed, seen)
            .unwrap();
        db.forget_github_removed("alice/notes", &removed, &[])
            .unwrap();
        report.files_written
    }

    fn backup_to(github: &FakeGitHub) -> GitHubBackup<'_> {
        GitHubBackup::with_base("tok", "alice", "notes", &github.base)
    }

    /// The one file on `github`.
    fn only_file(github: &FakeGitHub) -> String {
        let paths = github.paths();
        assert_eq!(paths.len(), 1, "{paths:?}");
        github.text(&paths[0]).unwrap()
    }

    /// Three dictations of one day thirty days ago, the first two just past
    /// a 30-day window and the last just inside it.
    fn backed_up_db() -> (crate::db::Database, Vec<Transcript>) {
        let db = crate::db::Database::in_memory().unwrap();
        let mut settings = db.get_settings().unwrap();
        settings.history_retention_days = None;
        settings.github_repo = "alice/notes".into();
        db.save_settings(&settings).unwrap();
        let window = Utc::now() - chrono::Duration::days(30);
        let rows = [
            ("first of the day", -120),
            ("second", -60),
            ("last of the day", 60),
        ]
        .map(|(text, seconds)| {
            let mut row = Transcript::new_last_buffer(text, None, None, None).unwrap();
            row.created_at = window + chrono::Duration::seconds(seconds);
            db.save_last_transcript(&row).unwrap();
            row
        });
        (db, rows.to_vec())
    }

    /// The backup keeps what it has when the entries go from this computer by
    /// age, one deleted by hand leaves it, and an edit replaces the words.
    #[test]
    fn a_day_already_backed_up_loses_only_what_was_deleted_by_hand() {
        let (db, rows) = backed_up_db();
        if day_of(&rows[0]) != day_of(&rows[2]) {
            return; // Run within two minutes of midnight: two files.
        }
        let github = FakeGitHub::start();
        let seen = &mut DaysSeen::default();
        assert_eq!(sync_db(&db, &github, seen), 1);
        let before = only_file(&github);
        for row in &rows {
            assert!(before.contains(&row.text), "{before}");
        }

        // The first two pass the window; the day's file is left as it is.
        db.enforce_history_retention(Some(30)).unwrap();
        assert_eq!(db.search_dictation_transcripts(9, 0).unwrap().total, 1);
        assert_eq!(sync_db(&db, &github, seen), 0);
        assert_eq!(only_file(&github), before);

        // Edited here: the new words, not both.
        db.update_transcript(&rows[2].id, "last, corrected")
            .unwrap();
        assert_eq!(sync_db(&db, &github, seen), 1);
        let edited = only_file(&github);
        assert_eq!(edited, before.replace("last of the day", "last, corrected"));

        // Deleted here, the last one of its day: gone there, the rest stays.
        db.delete_transcript(&rows[2].id).unwrap();
        assert_eq!(sync_db(&db, &github, seen), 1);
        let deleted = only_file(&github);
        assert!(!deleted.contains("last, corrected"), "{deleted}");
        assert!(deleted.contains("first of the day") && deleted.contains("second"));
        // Once: the next sync has nothing to do, and it does not come back.
        github.asked();
        assert_eq!(sync_db(&db, &github, seen), 0);
        assert_eq!(github.asked(), ["GET "]);
        assert_eq!(only_file(&github), deleted);
    }

    /// One of a day's dictations deleted while the others stay, between
    /// syncs that share what they have seen: it goes and stays away.
    #[test]
    fn a_deleted_dictation_leaves_a_day_that_was_already_compared() {
        let (db, rows) = backed_up_db();
        if day_of(&rows[0]) != day_of(&rows[2]) {
            return; // As above.
        }
        let github = FakeGitHub::start();
        let seen = &mut DaysSeen::default();
        assert_eq!(sync_db(&db, &github, seen), 1);
        assert_eq!(sync_db(&db, &github, seen), 0);
        db.delete_transcript(&rows[1].id).unwrap();
        assert_eq!(sync_db(&db, &github, seen), 1);
        for _ in 0..2 {
            let file = only_file(&github);
            assert!(!file.contains("second"), "{file}");
            assert!(file.contains("first of the day") && file.contains("last of the day"));
            // Neither in this run of Scribe nor in the next.
            assert_eq!(sync_db(&db, &github, seen), 0);
            *seen = DaysSeen::default();
        }
    }

    /// "Clear history" clears this computer: the backup keeps its copy.
    #[test]
    fn clearing_the_history_leaves_the_backup() {
        let (db, rows) = backed_up_db();
        if day_of(&rows[0]) != day_of(&rows[2]) {
            return; // As above.
        }
        let github = FakeGitHub::start();
        let seen = &mut DaysSeen::default();
        assert_eq!(sync_db(&db, &github, seen), 1);
        db.clear_transcript_history().unwrap();
        assert!(db.github_removed().unwrap().is_empty());
        let mut later = rows[2].clone();
        later.id = "later".into();
        later.text = "after the clear".into();

        db.save_last_transcript(&later).unwrap();
        assert_eq!(sync_db(&db, &github, seen), 1);
        let after = only_file(&github);
        for text in ["first of the day", "last of the day", "after the clear"] {
            assert!(after.contains(text), "{after}");
        }
    }

    /// One entry on each of the thirty days up to June 30, 2026.
    fn thirty_days(note_rows: bool) -> Vec<Transcript> {
        (0..30)
            .map(|day| {
                let at = Utc.with_ymd_and_hms(2026, 6, 30, 12, 0, 0).unwrap()
                    - chrono::Duration::days(day);
                let mut row = note(&format!("d{day}"), &format!("said {day}"), None, at);
                row.is_note = note_rows;
                row
            })
            .collect()
    }

    fn writes(asked: &[String]) -> Vec<&str> {
        asked
            .iter()
            .filter_map(|line| line.strip_prefix("PUT contents/"))
            .collect()
    }

    /// The requests of a sync, for the notes and for the dictations: thirty
    /// days nothing changed on cost two, one that did costs two more, and
    /// only that one is written.
    #[test]
    fn only_a_changed_day_is_read_and_written() {
        for notes in [true, false] {
            let github = FakeGitHub::start();
            let backup = backup_to(&github);
            let sync = |rows: &[Transcript], seen: &mut DaysSeen| {
                let report = if notes {
                    backup.sync_notes(rows, &[], seen).unwrap()
                } else {
                    backup.sync_all_transcripts(rows, &[], seen).unwrap()
                };
                (report.synced_notes, report.files_written, github.asked())
            };
            let folder = if notes { "" } else { "transcripts/" };
            let mut rows = thirty_days(notes);
            let mut seen = DaysSeen::default();

            // The first backup: every day, the newest first.
            let (items, files, asked) = sync(&rows, &mut seen);
            assert_eq!((items, files, asked.len()), (30, 30, 61));
            let written = writes(&asked);
            assert_eq!(written[0], format!("{folder}2026-06/2026-06-30.md"));
            assert!(written.is_sorted_by(|newer, older| newer > older));

            let (items, files, asked) = sync(&rows, &mut seen);
            assert_eq!((items, files), (0, 0));
            assert_eq!(asked, ["GET ", "GET git/trees/HEAD?recursive=1"]);

            // After a restart each day is read once more, and none written.
            seen = DaysSeen::default();
            let (items, files, asked) = sync(&rows, &mut seen);
            assert_eq!((items, files, asked.len()), (0, 0, 31));

            let mut new = rows[0].clone();
            new.id = "new".into();
            new.text = "said just now".into();
            rows.push(new);
            let (items, files, asked) = sync(&rows, &mut seen);
            assert_eq!((items, files, asked.len()), (2, 1, 4));
            assert_eq!(writes(&asked), [format!("{folder}2026-06/2026-06-30.md")]);
        }
    }

    /// What was compared before never stands in for a file that is another
    /// one by now: changed or deleted on GitHub, it is read and completed.
    #[test]
    fn a_day_changed_on_github_is_read_again() {
        let github = FakeGitHub::start();
        let backup = backup_to(&github);
        let rows = thirty_days(false);
        let mut seen = DaysSeen::default();
        backup.sync_all_transcripts(&rows, &[], &mut seen).unwrap();

        let (one, other) = (
            "transcripts/2026-06/2026-06-10.md",
            "transcripts/2026-06/2026-06-11.md",
        );
        let elsewhere = "# June 10, 2026\n\n**1:00 AM**\n\nfrom another computer\n\n";
        github.change(one, Some(elsewhere));
        github.change(other, None);
        github.asked();
        let report = backup.sync_all_transcripts(&rows, &[], &mut seen).unwrap();
        assert_eq!(report.files_written, 2);
        assert_eq!(writes(&github.asked()), [other, one]);
        let merged = github.text(one).unwrap();
        assert!(merged.contains("from another computer"), "{merged}");
        assert!(merged.contains("said 20"), "{merged}");
        assert!(github.text(other).unwrap().contains("said 19"));
    }

    /// Without the list of files each day is read, as at the first sync.
    #[test]
    fn a_repository_that_cannot_be_listed_is_read_file_by_file() {
        let github = FakeGitHub::start();
        github.cannot_list();
        let backup = backup_to(&github);
        let rows = thirty_days(false);
        let mut seen = DaysSeen::default();
        backup.sync_all_transcripts(&rows, &[], &mut seen).unwrap();
        github.asked();
        let report = backup.sync_all_transcripts(&rows, &[], &mut seen).unwrap();
        assert_eq!(report.files_written, 0);
        assert_eq!(github.asked().len(), 32);
    }

    /// GitHub takes five files and refuses the sixth: the newest five are
    /// there, nothing more is asked, and the next sync goes on from there.
    #[test]
    fn a_refusal_partway_keeps_the_newest_days_and_the_next_sync_goes_on() {
        let github = FakeGitHub::start();
        let backup = backup_to(&github);
        let rows = thirty_days(false);
        let mut seen = DaysSeen::default();
        github.refuse_after(5, 429, &[("Retry-After", "90")], "{}");
        let stopped = backup
            .sync_all_transcripts(&rows, &[], &mut seen)
            .unwrap_err();
        assert_eq!(stopped.error.code, "github_rate_limited");
        assert_eq!(
            stopped.retry,
            Some(Retry::Refused(Some(Duration::from_secs(90))))
        );
        let days = |from: u32, to: u32| -> Vec<String> {
            (from..=to)
                .map(|day| format!("transcripts/2026-06/2026-06-{day:02}.md"))
                .collect()
        };
        assert_eq!(github.paths(), days(26, 30));
        // The repository, five files, and the sixth's refused read.
        assert_eq!(github.asked().len(), 1 + 5 * 2 + 1);

        github.accept_again();
        let report = backup.sync_all_transcripts(&rows, &[], &mut seen).unwrap();
        assert_eq!(report.files_written, 25);
        assert_eq!(github.paths(), days(1, 30));
        // The repository and its list, and only the days that were missing.
        assert_eq!(github.asked().len(), 2 + 25 * 2);
    }

    fn day_path(day: u32) -> String {
        format!("transcripts/2026-06/2026-06-{day:02}.md")
    }

    const TOO_LARGE: &str = r#"{"message":"too large, says alice/notes"}"#;

    /// One day GitHub never takes: the older ones are backed up all the same,
    /// the error names it and nothing private, and it is not sent again at
    /// every sync, only an hour later or when the person asks.
    #[test]
    fn a_rejected_day_holds_up_no_other_and_is_left_alone_for_an_hour() {
        crate::test_log::start();
        let github = FakeGitHub::start();
        let backup = backup_to(&github);
        let mut rows = thirty_days(false);
        let mut seen = DaysSeen::default();
        github.reject("PUT", &day_path(20), 422, TOO_LARGE);
        let sync = |rows: &[Transcript], seen: &mut DaysSeen| {
            let result = backup.sync_all_transcripts(rows, &[], seen);
            (result, writes(&github.asked()).len())
        };

        let (result, sent) = sync(&rows, &mut seen);
        let failed = result.unwrap_err();
        assert_eq!((github.paths().len(), sent), (29, 30));
        assert_eq!(failed.error.code, "github_file_rejected");
        assert_eq!(failed.retry, None);
        let rest = failed.rest.expect("the rest was backed up");
        assert_eq!(rest.report.files_written, 29);
        assert_eq!(rest.days_left, ["2026-06-20"]);
        let message = failed.error.message;
        assert!(message.contains(&day_path(20)), "{message}");
        let logged = crate::test_log::lines_with("GitHub backup leaves out").join("\n");
        assert!(logged.contains(&day_path(20)), "{logged}");
        for private in ["alice", "said", "too large"] {
            assert!(!message.contains(private), "{message}");
            assert!(!logged.contains(private), "{logged}");
        }

        // More said on that day: no write, and still no word that all is well.
        let mut more = rows[10].clone();
        more.id = "more".into();
        rows.push(more);
        let (result, sent) = sync(&rows, &mut seen);
        assert_eq!(result.unwrap_err().error.message, message);
        assert_eq!(sent, 0);

        // The hour is over: once more.
        for rejected in seen.rejected.values_mut() {
            rejected.until = Instant::now();
        }
        let (result, sent) = sync(&rows, &mut seen);
        assert_eq!((result.is_err(), sent), (true, 1));
        assert_eq!(sync(&rows, &mut seen).1, 0);

        // "Sync now" does not wait for it.
        github.accept_files();
        seen.try_rejected_again();
        let (result, sent) = sync(&rows, &mut seen);
        assert_eq!((result.unwrap().files_written, sent), (1, 1));
        assert_eq!(github.paths().len(), 30);
        assert!(seen.rejected.is_empty());
    }

    /// When nothing is taken the fault is not in the files: a few tries end
    /// the sync, and the next one starts behind them.
    #[test]
    fn many_rejected_files_in_a_row_end_the_sync() {
        let github = FakeGitHub::start();
        let backup = backup_to(&github);
        let rows = thirty_days(false);
        let mut seen = DaysSeen::default();
        for day in 21..=30 {
            github.reject("PUT", &day_path(day), 422, TOO_LARGE);
        }
        for _ in 0..2 {
            let failed = backup
                .sync_all_transcripts(&rows, &[], &mut seen)
                .unwrap_err();
            assert!(failed.rest.is_none());
            assert_eq!(writes(&github.asked()).len(), REJECTED_IN_A_ROW);
        }
        let failed = backup
            .sync_all_transcripts(&rows, &[], &mut seen)
            .unwrap_err();
        assert_eq!(failed.rest.unwrap().days_left.len(), 10);
        assert!(failed.error.message.contains("10 files: "));
        assert_eq!(github.paths().len(), 20);
    }

    /// A day that was taken shows the fault is in single files after all.
    #[test]
    fn a_file_that_is_taken_starts_the_count_of_rejections_again() {
        let github = FakeGitHub::start();
        for day in (22..=30).filter(|day| *day != 26) {
            github.reject("PUT", &day_path(day), 422, TOO_LARGE);
        }
        let failed = backup_to(&github)
            .sync_all_transcripts(&thirty_days(false), &[], &mut DaysSeen::default())
            .unwrap_err();
        assert_eq!(failed.rest.expect("the rest").days_left.len(), 8);
        assert_eq!(github.paths().len(), 22);
    }

    /// The same when every file seems to change there each time, as with a
    /// rule whose words Scribe does not know; that is tried again by itself.
    #[test]
    fn many_files_that_keep_changing_end_the_sync() {
        let github = FakeGitHub::start();
        for day in 1..=30 {
            github.reject("PUT", &day_path(day), 409, r#"{"message":"No."}"#);
        }
        let failed = backup_to(&github)
            .sync_all_transcripts(&thirty_days(false), &[], &mut DaysSeen::default())
            .unwrap_err();
        assert!(failed.rest.is_none());
        assert_eq!(failed.retry, Some(Retry::Failed));
        // Each is written twice.
        assert_eq!(writes(&github.asked()).len(), 2 * REJECTED_IN_A_ROW);
    }

    /// Another computer adds the day's file between the read and the write:
    /// it is read again, and both computers' entries are in it.
    #[test]
    fn a_file_added_meanwhile_is_read_and_written_again() {
        let github = FakeGitHub::start();
        let theirs = "# June 30, 2026\n\n**1:00 AM**\n\ntheirs\n\n";
        github.appears_before_write(&day_path(30), theirs);
        let mut seen = DaysSeen::default();
        let report = backup_to(&github)
            .sync_all_transcripts(&thirty_days(false)[..], &[], &mut seen)
            .unwrap();
        assert_eq!(report.files_written, 30);
        let text = github.text(&day_path(30)).unwrap();
        assert!(text.contains("theirs") && text.contains("said"), "{text}");
        assert!(seen.rejected.is_empty());
    }

    /// Which answers about one file let the others go on.
    #[test]
    fn only_an_answer_about_the_file_itself_is_passed_over() {
        let secret =
            r#"{"message":"Repository rule violations found\n\nSecret detected in content"}"#;
        let rule = r#"{"message":"Repository rule violations found\n\nChanges must be made through a pull request."}"#;
        let size = r#"{"errors":[{"code":"too_large"}]}"#;
        let moved = r#"{"message":"a.md does not match s1"}"#;
        let review = r#"{"message":"Could not update file: At least 1 approving review is required by reviewers with write access."}"#;
        let check =
            r#"{"message":"Could not create file: Required status check \"ci\" is expected."}"#;
        let limit = r#"{"message":"You have exceeded a secondary rate limit."}"#;
        let failed = Some(Retry::Failed);
        for (method, status, body, goes_on, retry) in [
            ("PUT", 422, "{}", true, None),
            ("PUT", 413, "{}", true, None),
            ("PUT", 409, secret, true, None),
            ("GET", 403, size, true, None),
            // Changed there each time: tried again soon.
            ("PUT", 409, moved, true, failed),
            // These would meet every file.
            ("PUT", 409, rule, false, None),
            ("PUT", 409, review, false, None),
            ("PUT", 409, check, false, None),
            ("PUT", 403, "{}", false, None),
            ("PUT", 404, "{}", false, None),
            ("PUT", 401, "{}", false, None),
            ("GET", 403, "{}", false, None),
            ("PUT", 500, "{}", false, failed),
            ("PUT", 403, limit, false, Some(Retry::Refused(None))),
        ] {
            let github = FakeGitHub::start();
            github.reject(method, &day_path(29), status, body);
            let mut seen = DaysSeen::default();
            let error = backup_to(&github)
                .sync_all_transcripts(&thirty_days(false), &[], &mut seen)
                .unwrap_err();
            let case = format!("{method} {status} {body}: {}", error.error.message);
            assert_eq!(error.rest.is_some(), goes_on, "{case}");
            assert_eq!(error.retry, retry, "{case}");
            assert_eq!(github.paths().len(), if goes_on { 29 } else { 1 }, "{case}");
            assert!(!case.contains("conflict"), "{case}");
        }
    }

    /// A list of files cut short: a day it leaves out is read.
    #[test]
    fn a_shortened_list_of_files_only_costs_reads() {
        let github = FakeGitHub::start();
        let backup = backup_to(&github);
        let rows = thirty_days(false);
        let mut seen = DaysSeen::default();
        backup.sync_all_transcripts(&rows, &[], &mut seen).unwrap();
        github.list_only(4);
        github.change(&day_path(20), None);
        let report = backup.sync_all_transcripts(&rows, &[], &mut seen).unwrap();
        assert_eq!(report.files_written, 1);
        assert_eq!(github.paths().len(), 30);
    }

    /// What the backup makes of an answer from GitHub.
    #[test]
    fn only_a_passing_failure_is_tried_again() {
        let seconds = |seconds| Some(Retry::Refused(Some(Duration::from_secs(seconds))));
        let date = ("Date", "Tue, 30 Jun 2026 12:00:00 GMT");
        let at = Utc.with_ymd_and_hms(2026, 6, 30, 12, 0, 0).unwrap();
        let reset = (at.timestamp() + 600).to_string();
        let reset = ("X-RateLimit-Reset", reset.as_str());
        let used_up = ("X-RateLimit-Remaining", "0");
        let secondary = r#"{"message":"You have exceeded a secondary rate limit."}"#;
        let abuse = r#"{"message":"You have triggered an abuse detection mechanism."}"#;
        let later = ("Retry-After", "Tue, 30 Jun 2026 12:01:30 GMT");
        type Case<'a> = (
            u16,
            Vec<(&'static str, &'a str)>,
            &'static str,
            Option<Retry>,
        );
        let cases: Vec<Case> = vec![
            (429, vec![("Retry-After", "5")], "{}", seconds(5)),
            (403, vec![("Retry-After", "60")], "{}", seconds(60)),
            (403, vec![used_up, reset, date], "{}", seconds(601)),
            // With some left, the reset is not what to wait for.
            (429, vec![reset, date], "{}", Some(Retry::Refused(None))),
            (403, vec![], secondary, Some(Retry::Refused(None))),
            (403, vec![], abuse, Some(Retry::Refused(None))),
            // A date to wait for, one that has passed, and nonsense.
            (429, vec![later, date], "{}", seconds(90)),
            (403, vec![("Retry-After", date.1), date], "{}", seconds(0)),
            (
                403,
                vec![("Retry-After", "soon")],
                "{}",
                Some(Retry::Refused(None)),
            ),
            (503, vec![("Retry-After", "30")], "{}", seconds(30)),
            (500, vec![], "{}", Some(Retry::Failed)),
            (502, vec![], "<html>", Some(Retry::Failed)),
            // Not allowed, signed out, not there.
            (
                403,
                vec![],
                r#"{"message":"Resource not accessible"}"#,
                None,
            ),
            (401, vec![("Retry-After", "5")], "{}", None),
            (404, vec![], "{}", None),
            (422, vec![], "{}", None),
        ];
        for (status, headers, body, retry) in cases {
            let github = FakeGitHub::start();
            github.refuse_after(0, status, &headers, body);
            let failed = backup_to(&github).ensure_repo().unwrap_err();
            assert_eq!(failed.retry, retry, "{status} {headers:?} {body}");
        }

        // Nobody answers there.
        let server = crate::note_analysis::test_unreachable::Unreachable::new();
        let nowhere = GitHubBackup::with_base("tok", "alice", "notes", &server.endpoint());
        assert_eq!(
            nowhere.ensure_repo().unwrap_err().retry,
            Some(Retry::Failed)
        );
    }

    /// A file another computer changed between the read and the write: read
    /// again, so its entry is kept.
    #[test]
    fn a_conflict_reads_the_file_again() {
        let (base, handle) = mock_server(vec![
            (200, remote("s1", "one\n")),
            (409, "{}".into()),
            (200, remote("s2", "one\ntwo\n")),
            (200, "{}".into()),
        ]);
        GitHubBackup::with_base("tok", "alice", "notes", &base)
            .update_file("a.md", |there| Some(format!("{}mine\n", there.unwrap())))
            .unwrap();
        let requests = handle.join().unwrap();
        assert_eq!(put_text(&requests[3]), "one\ntwo\nmine\n");
        assert!(requests[3].contains("s2"));
    }

    /// GitHub leaves the text out past 1 MB: it is fetched on its own. When
    /// it cannot be had, nothing is written over the file.
    #[test]
    fn a_file_whose_text_does_not_come_is_never_written_over() {
        let large = serde_json::json!({ "sha": "s1", "encoding": "none", "content": "" });
        let (base, handle) = mock_server(vec![
            (200, large.to_string()),
            (200, "the large text\n".into()),
            (200, "{}".into()),
        ]);
        GitHubBackup::with_base("tok", "alice", "notes", &base)
            .update_file("a.md", |there| Some(format!("{}more\n", there.unwrap())))
            .unwrap();
        let requests = handle.join().unwrap();
        assert!(requests[1].to_lowercase().contains("vnd.github.raw+json"));
        assert_eq!(put_text(&requests[2]), "the large text\nmore\n");

        let (base, handle) = mock_server(vec![(200, large.to_string()), (403, "{}".into())]);
        // Not allowed is no fault of the file, so it ends the sync.
        let error = GitHubBackup::with_base("tok", "alice", "notes", &base)
            .update_file("a.md", |_| panic!("nothing was read"))
            .unwrap_err();
        let FileError::Stop(SyncError { error, .. }) = error else {
            panic!("{error:?}");
        };
        assert!(error.message.contains("left as it is"), "{}", error.message);
        assert_eq!(handle.join().unwrap().len(), 2);
    }

    fn note(id: &str, text: &str, analysis: Option<&str>, at: chrono::DateTime<Utc>) -> Transcript {
        let mut t = Transcript::new_last_buffer(text, Some(1000), None, Some("en".into())).unwrap();
        t.id = id.to_string();
        t.created_at = at;
        t.is_note = true;
        t.analysis = analysis.map(ToOwned::to_owned);
        t
    }

    #[test]
    fn put_day_file_creates_new_file_with_base64_content() {
        // GET contents → 404 (new file), then PUT (no sha, create). We hit
        // update_file directly to avoid the ensure_repo() GET.
        let (base, handle) = mock_server(vec![
            (
                404,
                serde_json::json!({ "message": "Not Found" }).to_string(),
            ),
            (
                201,
                serde_json::json!({ "content": { "sha": "newsha" } }).to_string(),
            ),
        ]);

        let backup = GitHubBackup::with_base("tok", "alice", "scribe-notes", &base);
        backup
            .update_file("2026-06/2026-06-12.md", |there| {
                assert_eq!(there, None);
                Some("# June 12, 2026\n\nhello\n".into())
            })
            .unwrap();

        let requests = handle.join().unwrap();
        assert_eq!(requests.len(), 2, "GET-then-PUT");
        assert!(requests.iter().all(|r| r.contains("Bearer tok")));
        assert!(
            requests[0].starts_with("GET /repos/alice/scribe-notes/contents/2026-06/2026-06-12.md")
        );
        assert!(
            requests[1].starts_with("PUT /repos/alice/scribe-notes/contents/2026-06/2026-06-12.md")
        );
        // The PUT body carries base64 of the content and, since the file is new,
        // NO sha field.
        let expected_b64 = base64::engine::general_purpose::STANDARD
            .encode("# June 12, 2026\n\nhello\n".as_bytes());
        assert!(requests[1].contains(&expected_b64));
        assert!(!requests[1].contains("\"sha\""));
        // Header names are lowercased on the wire by reqwest; match lowercased.
        assert!(requests[1]
            .to_ascii_lowercase()
            .contains("x-github-api-version: 2022-11-28"));
    }

    #[test]
    fn put_day_file_sends_sha_when_updating() {
        // GET contents → 200 with an existing sha, then PUT carries that sha.
        let (base, handle) = mock_server(vec![
            (200, remote("oldsha123", "old\n")),
            (
                200,
                serde_json::json!({ "content": { "sha": "newsha" } }).to_string(),
            ),
        ]);

        let backup = GitHubBackup::with_base("tok", "alice", "scribe-notes", &base);
        backup
            .update_file("2026-06/2026-06-12.md", |there| {
                Some(there.unwrap().replace("old", "updated"))
            })
            .unwrap();

        let requests = handle.join().unwrap();
        assert_eq!(requests.len(), 2);
        assert!(requests[1].starts_with("PUT /repos/alice/scribe-notes/contents/"));
        assert!(
            requests[1].contains("oldsha123"),
            "update PUT carries the sha"
        );
    }

    #[test]
    fn sync_notes_ensures_repo_then_writes_path() {
        // ensure_repo GET (200), then GET-contents (404) + PUT for the one day.
        let (base, handle) =
            mock_server(vec![
            (
                200,
                serde_json::json!({ "id": 1, "full_name": "alice/scribe-notes", "private": true })
                    .to_string(),
            ),
            (404, serde_json::json!({ "message": "Not Found" }).to_string()),
            (201, serde_json::json!({ "content": { "sha": "s" } }).to_string()),
        ]);

        let at = Utc.with_ymd_and_hms(2026, 6, 12, 18, 30, 0).unwrap();
        let notes = vec![note(
            "tx_1",
            "buy milk and call Sam",
            Some("Summary: errands"),
            at,
        )];

        let backup = GitHubBackup::with_base("tok", "alice", "scribe-notes", &base);
        let report = backup
            .sync_notes(&notes, &[], &mut DaysSeen::default())
            .unwrap();
        assert_eq!(
            report,
            SyncReport {
                synced_notes: 1,
                files_written: 1,
                ..SyncReport::default()
            }
        );

        let requests = handle.join().unwrap();
        assert_eq!(requests.len(), 3);
        assert!(requests[0].starts_with("GET /repos/alice/scribe-notes "));
        // The day's file is written under its YYYY-MM month folder at repo root.
        assert!(requests[1].contains("/contents/2026-06/2026-06-12.md"));
        // The PUT body carries the rendered note text + summary blockquote
        // (base64), so decode and check.
        let body_start = requests[2].find("\r\n\r\n").unwrap() + 4;
        let body = &requests[2][body_start..];
        let json: serde_json::Value = serde_json::from_str(body).unwrap();
        let content_b64 = json["content"].as_str().unwrap();
        let decoded = String::from_utf8(
            base64::engine::general_purpose::STANDARD
                .decode(content_b64)
                .unwrap(),
        )
        .unwrap();
        assert!(decoded.contains("buy milk and call Sam"));
        assert!(decoded.contains("> Summary: errands"));
    }

    #[test]
    fn sync_all_transcripts_uses_transcripts_path() {
        let (base, handle) = mock_server(vec![
            (
                200,
                serde_json::json!({ "id": 1, "private": true }).to_string(),
            ),
            (
                404,
                serde_json::json!({ "message": "Not Found" }).to_string(),
            ),
            (
                201,
                serde_json::json!({ "content": { "sha": "s" } }).to_string(),
            ),
        ]);

        let at = Utc.with_ymd_and_hms(2026, 6, 12, 18, 30, 0).unwrap();
        let mut tx = note("tx_1", "draft the quarterly update", Some("ignore me"), at);
        tx.is_note = false;
        let backup = GitHubBackup::with_base("tok", "alice", "scribe-notes", &base);
        let report = backup
            .sync_all_transcripts(&[tx], &[], &mut DaysSeen::default())
            .unwrap();
        assert_eq!(report.files_written, 1);

        let requests = handle.join().unwrap();
        assert!(requests[1].contains("/contents/transcripts/2026-06/2026-06-12.md"));
    }

    #[test]
    fn new_rejects_bad_repo_slug() {
        assert!(GitHubBackup::new("tok", "noslash").is_err());
        assert!(GitHubBackup::new("tok", "a/b/c").is_err());
        assert!(GitHubBackup::new("tok", "owner/name").is_ok());
    }

    #[test]
    fn sync_report_serializes_camel_case() {
        let report = SyncReport {
            synced_notes: 3,
            files_written: 2,
            ..SyncReport::default()
        };
        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(json["syncedNotes"], 3);
        assert_eq!(json["filesWritten"], 2);
    }

    #[test]
    fn ensure_repo_rejects_public_repo() {
        // GET repo → 200 but the repo is PUBLIC. Scribe must refuse to back up
        // note text there, with a distinct code so the UI can explain it.
        let (base, handle) = mock_server(vec![(
            200,
            serde_json::json!({ "id": 1, "full_name": "alice/scribe-notes", "private": false })
                .to_string(),
        )]);

        let backup = GitHubBackup::with_base("tok", "alice", "scribe-notes", &base);
        let error = backup.ensure_repo().unwrap_err().error;
        assert_eq!(error.code, "github_repo_public");
        // Only the one GET happened — we never reached a create/PUT.
        let requests = handle.join().unwrap();
        assert_eq!(requests.len(), 1);
    }

    #[test]
    fn ensure_repo_rejects_enterprise_internal_repo() {
        // GitHub marks internal repos `private: true`, but the whole enterprise
        // can read them, so visibility must decide.
        let (base, handle) = mock_server(vec![(
            200,
            serde_json::json!({ "id": 1, "private": true, "visibility": "internal" }).to_string(),
        )]);

        let backup = GitHubBackup::with_base("tok", "alice", "scribe-notes", &base);
        let error = backup.ensure_repo().unwrap_err().error;
        assert_eq!(error.code, "github_repo_public");
        assert_eq!(handle.join().unwrap().len(), 1);
    }

    #[test]
    fn repo_privacy_prefers_visibility_over_private_flag() {
        use serde_json::json;
        assert!(repo_is_private(
            &json!({ "private": true, "visibility": "private" })
        ));
        assert!(repo_is_private(&json!({ "private": true })));
        assert!(!repo_is_private(
            &json!({ "private": true, "visibility": "internal" })
        ));
        assert!(!repo_is_private(
            &json!({ "private": false, "visibility": "public" })
        ));
        assert!(!repo_is_private(&json!({})));
    }

    #[test]
    fn ensure_repo_explains_missing_or_unselected_repo() {
        let (base, handle) = mock_server(vec![(
            404,
            serde_json::json!({ "message": "Not Found" }).to_string(),
        )]);

        let backup = GitHubBackup::with_base("tok", "alice", "scribe-notes", &base);
        let error = backup.ensure_repo().unwrap_err().error;
        assert_eq!(error.code, "github_repo_missing");
        assert!(error.message.contains("grant the app access"));
        assert!(error.message.contains("alice/scribe-notes"));

        let requests = handle.join().unwrap();
        assert_eq!(requests.len(), 1, "Scribe must not request repo creation");
    }

    #[test]
    fn put_contents_422_is_an_error_not_a_silent_retry() {
        // GET sha → 404 (new file), then PUT → 422 (a validation error, e.g. the
        // file exceeds the 1 MB Contents-API limit). This is NOT a stale-sha
        // conflict, so update_file must surface an Err — never re-GET and loop.
        let (base, handle) = mock_server(vec![
            (
                404,
                serde_json::json!({ "message": "Not Found" }).to_string(),
            ),
            (
                422,
                serde_json::json!({ "message": "size 2000000 exceeds 1048576" }).to_string(),
            ),
        ]);

        let backup = GitHubBackup::with_base("tok", "alice", "scribe-notes", &base);
        let error = backup
            .update_file("2026-06/2026-06-12.md", |_| Some("too big".into()))
            .unwrap_err();
        assert!(
            matches!(&error, FileError::Rejected(why) if why.contains("422")),
            "{error:?}"
        );
        // Exactly GET-then-PUT: no second (retry) GET/PUT pair.
        let requests = handle.join().unwrap();
        assert_eq!(requests.len(), 2, "422 must not trigger the conflict retry");
    }
}
