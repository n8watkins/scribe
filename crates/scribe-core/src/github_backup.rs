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

use std::collections::BTreeMap;
use std::time::Duration;

use base64::Engine as _;
use chrono::{Datelike, Local, Timelike};
use serde::Serialize;
use serde_json::json;

use crate::day_file::{self, Removed};
use crate::error::CommandError;
use crate::transcript::Transcript;

const API_BASE: &str = "https://api.github.com";
const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SyncReport {
    /// Number of note/transcript entries written across all daily files.
    pub synced_notes: u32,
    /// Number of distinct daily Markdown files created or updated.
    pub files_written: u32,
}

/// A handle to the GitHub Contents API for one access token and one repo. The
/// base URL is a field so tests can point it at a local mock server.
pub struct GitHubBackup {
    client: reqwest::blocking::Client,
    token: String,
    owner: String,
    repo: String,
    api: String,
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

impl GitHubBackup {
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
        })
    }

    /// Writes each note into its day's `YYYY-MM/YYYY-MM-DD.md` file at the repo
    /// root (caller passes the full set for each day from the DB), and takes
    /// the notes in `removed` out of theirs.
    pub fn sync_notes(
        &self,
        notes: &[Transcript],
        removed: &[Removed],
    ) -> Result<SyncReport, CommandError> {
        self.sync_days(notes, removed, true)
    }

    /// Writes the file at `path` in the repo (created or replaced), for files
    /// Scribe keeps as they are, such as `scribe/replacements.txt`: `content`
    /// is given what is there now and says what to write, or `None` to leave
    /// it. Returns whether it was written.
    pub fn sync_file(
        &self,
        path: &str,
        content: impl Fn(Option<&str>) -> Option<String>,
    ) -> Result<bool, CommandError> {
        self.ensure_repo()?;
        self.update_file(path, content)
    }

    /// Backs up *every* supplied transcript into a DISTINCT `transcripts/`
    /// top-level folder, grouped by `YYYY-MM` with one daily Markdown file per
    /// local calendar day — mirroring `sync_notes` but for the full-history dump
    /// rather than the curated notes log.
    pub fn sync_all_transcripts(
        &self,
        transcripts: &[Transcript],
        removed: &[Removed],
    ) -> Result<SyncReport, CommandError> {
        self.sync_days(transcripts, removed, false)
    }

    /// The daily files of `items`, all notes or all dictations: each the
    /// day's items here together with what only the backup has, less what was
    /// removed here (`day_file::merge`).
    fn sync_days(
        &self,
        items: &[Transcript],
        removed: &[Removed],
        note: bool,
    ) -> Result<SyncReport, CommandError> {
        self.ensure_repo()?;

        let mut by_day: BTreeMap<String, Vec<&Transcript>> = BTreeMap::new();
        for item in items {
            by_day.entry(day_of(item)).or_default().push(item);
        }
        // A day whose last entry here was deleted has a file to change too.
        for gone in removed.iter().filter(|gone| gone.note == note) {
            by_day.entry(gone.day.clone()).or_default();
        }

        let mut report = SyncReport {
            synced_notes: 0,
            files_written: 0,
        };
        for (day, mut day_items) in by_day {
            day_items.sort_by_key(|item| item.created_at);
            let here = if day_items.is_empty() {
                String::new()
            } else {
                render_day(&day, &day_items, note)
            };
            let gone: Vec<Removed> = removed
                .iter()
                .filter(|gone| gone.note == note && gone.day == day)
                .cloned()
                .collect();
            let folder = if note { "" } else { "transcripts/" };
            let path = format!("{folder}{}/{day}.md", day.get(..7).unwrap_or(&day));
            let written =
                self.update_file(&path, |there| day_file::merge(&here, there, &gone, note))?;
            report.files_written += u32::from(written);
            report.synced_notes += day_items.len() as u32;
        }
        Ok(report)
    }

    /// Ensures the target repo exists and is private. GitHub App installations
    /// deliberately have Contents access without repository-administration
    /// access, so a missing or unselected repository must be prepared on GitHub.
    pub fn ensure_repo(&self) -> Result<(), CommandError> {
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
                ));
            }
            return Ok(());
        }
        if status.as_u16() != 404 {
            return Err(failure(format!(
                "GitHub returned HTTP {status} checking the repository {}/{}.",
                self.owner, self.repo
            )));
        }

        Err(CommandError::new(
            "github_repo_missing",
            format!(
                "The private repository {}/{} was not found or is not installed for \
                 Scribe Local Backup. Create it on GitHub, grant the app access to it, \
                 then retry.",
                self.owner, self.repo
            ),
        ))
    }

    /// GET the file (None on 404), then PUT what `content` makes of it (base64,
    /// with the sha when updating); nothing is written when it answers None.
    /// On 409 (stale-sha conflict) only, GET it again, as it changed meanwhile,
    /// and retry once. Returns whether it was written.
    fn update_file(
        &self,
        path: &str,
        content: impl Fn(Option<&str>) -> Option<String>,
    ) -> Result<bool, CommandError> {
        for _ in 0..2 {
            let there = self.get_file(path)?;
            let Some(next) = content(there.as_ref().map(|file| file.text.as_str())) else {
                return Ok(false);
            };
            let sha = there.map(|file| file.sha);
            match self.put_contents(path, &next, sha.as_deref())? {
                PutOutcome::Ok => return Ok(true),
                PutOutcome::Conflict => {}
            }
        }
        Err(failure(format!(
            "GitHub kept rejecting the write to {path} (sha conflict). Try again."
        )))
    }

    /// GET `contents/{path}`: the file on 200, None on 404, error otherwise,
    /// also for a file that is there but whose text did not come with it.
    fn get_file(&self, path: &str) -> Result<Option<RemoteFile>, CommandError> {
        let url = self.contents_url(path);
        let (status, json) = self.get_json(&url)?;
        if status.as_u16() == 404 {
            return Ok(None);
        }
        if !status.is_success() {
            return Err(failure(format!(
                "GitHub returned HTTP {status} reading {path}."
            )));
        }
        let field = |name: &str| json.get(name).and_then(|v| v.as_str());
        let unreadable = || {
            failure(format!(
                "Could not read {path} from GitHub, so it was left as it is."
            ))
        };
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
            status.is_success().then_some(text)
        };
        let text = text.ok_or_else(unreadable)?;
        Ok(Some(RemoteFile { sha, text }))
    }

    /// PUT `contents/{path}` with base64 content (+ sha when updating). Returns
    /// `Conflict` on 409 so the caller can re-fetch the sha and retry; any other
    /// non-success status (incl. 422 validation errors) is a hard `Err`.
    fn put_contents(
        &self,
        path: &str,
        content: &str,
        sha: Option<&str>,
    ) -> Result<PutOutcome, CommandError> {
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
            .map_err(|error| failure(format!("Could not write to GitHub. {error}")))?;
        let status = response.status();
        if status.is_success() {
            return Ok(PutOutcome::Ok);
        }
        if status.as_u16() == 401 {
            return Err(unauthorized());
        }
        // Only 409 is a retriable stale-sha conflict. 422 is a validation error
        // (e.g. the file exceeds the Contents-API 1 MB limit) — re-fetching the
        // sha won't help, so surface GitHub's real message instead of looping.
        if status.as_u16() == 409 {
            return Ok(PutOutcome::Conflict);
        }
        let text = response
            .text()
            .map_err(|error| failure(format!("Could not read GitHub's response. {error}")))?;
        Err(failure(format!(
            "GitHub returned HTTP {status} writing {path}. {}",
            truncate(&text, 300)
        )))
    }

    /// GET a URL with the GitHub headers, returning (status, parsed-json). A
    /// non-2xx status is NOT an error here so callers can inspect 404/409/422.
    fn get_json(
        &self,
        url: &str,
    ) -> Result<(reqwest::StatusCode, serde_json::Value), CommandError> {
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
    ) -> Result<(reqwest::StatusCode, String), CommandError> {
        let response = self
            .client
            .get(url)
            .timeout(TIMEOUT)
            .header("Authorization", self.bearer())
            .header("Accept", accept)
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .map_err(|error| failure(format!("Could not reach GitHub. {error}")))?;
        let status = response.status();
        if status.as_u16() == 401 {
            return Err(unauthorized());
        }
        let text = response
            .text()
            .map_err(|error| failure(format!("Could not read GitHub's response. {error}")))?;
        Ok((status, text))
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
        }
    }
}

enum PutOutcome {
    Ok,
    Conflict,
}

/// A file in the repository, as it is now.
struct RemoteFile {
    sha: String,
    text: String,
}

/// The local calendar day an entry is filed under, so the file names match
/// what the owner sees on his clock, not UTC.
fn day_of(item: &Transcript) -> String {
    item.created_at
        .with_timezone(&Local)
        .format("%Y-%m-%d")
        .to_string()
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
/// deleted or its words are replaced.
pub(crate) fn removal_of(item: &Transcript) -> Vec<Removed> {
    let day = day_of(item);
    let rendered = render_day(&day, &[item], item.is_note);
    day_file::removed(&day, item.is_note, &rendered)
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
        out.push_str(&format!("**{}**\n\n", format_time(note.created_at)));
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
        out.push_str(&format!("**{}**\n\n", format_time(transcript.created_at)));
        out.push_str(transcript.text.trim());
        out.push('\n');
        out.push('\n');
    }
    out
}

/// 12-hour local time like "3:51 PM" (no leading zero on the hour).
fn format_time(at: chrono::DateTime<chrono::Utc>) -> String {
    let local = at.with_timezone(&Local);
    let (hour12, meridiem) = match local.hour() {
        0 => (12, "AM"),
        hour @ 1..=11 => (hour, "AM"),
        12 => (12, "PM"),
        hour => (hour - 12, "PM"),
    };
    format!("{}:{:02} {}", hour12, local.minute(), meridiem)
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
mod tests {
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

    const PRIVATE: &str = r#"{"private":true}"#;

    /// One sync of the dictations in `db`, with what was removed there, on a
    /// day whose file holds `there`: what it writes, if anything.
    fn sync_day(db: &crate::db::Database, there: Option<&str>) -> Option<String> {
        let rows = db.search_dictation_transcripts(100, 0).unwrap().transcripts;
        let removed = db.github_removed().unwrap();
        let file = match there {
            Some(text) => (200, remote("s1", text)),
            None => (404, "{}".to_string()),
        };
        let writes = !rows.is_empty() || !removed.is_empty();
        let mut answers = vec![(200, PRIVATE.to_string())];
        if writes {
            answers.push(file);
            answers.push((200, "{}".into()));
        }
        let (base, handle) = mock_server(answers);
        GitHubBackup::with_base("tok", "alice", "notes", &base)
            .sync_all_transcripts(&rows, &removed)
            .unwrap();
        db.forget_github_removed(&removed).unwrap();
        writes.then(|| put_text(&handle.join().unwrap()[2]))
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
        let before = sync_day(&db, None).unwrap();
        for row in &rows {
            assert!(before.contains(&row.text), "{before}");
        }

        // The first two pass the window; the day's file is unchanged.
        db.enforce_history_retention(Some(30)).unwrap();
        assert_eq!(db.search_dictation_transcripts(9, 0).unwrap().total, 1);
        assert_eq!(sync_day(&db, Some(&before)).unwrap(), before);

        // Edited here: the new words, not both.
        db.update_transcript(&rows[2].id, "last, corrected")
            .unwrap();
        let edited = sync_day(&db, Some(&before)).unwrap();
        assert_eq!(edited, before.replace("last of the day", "last, corrected"));

        // Deleted here, the last one of its day: gone there, the rest stays.
        db.delete_transcript(&rows[2].id).unwrap();
        let deleted = sync_day(&db, Some(&edited)).unwrap();
        assert!(!deleted.contains("last, corrected"), "{deleted}");
        assert!(deleted.contains("first of the day") && deleted.contains("second"));
        // Once: the next sync has nothing to do.
        assert_eq!(sync_day(&db, Some(&deleted)), None);
    }

    /// "Clear history" clears this computer: the backup keeps its copy.
    #[test]
    fn clearing_the_history_leaves_the_backup() {
        let (db, rows) = backed_up_db();
        if day_of(&rows[0]) != day_of(&rows[2]) {
            return; // As above.
        }
        let before = sync_day(&db, None).unwrap();
        db.clear_transcript_history().unwrap();
        assert!(db.github_removed().unwrap().is_empty());
        let mut later = rows[2].clone();
        later.id = "later".into();
        later.text = "after the clear".into();

        db.save_last_transcript(&later).unwrap();
        let after = sync_day(&db, Some(&before)).unwrap();
        for text in ["first of the day", "last of the day", "after the clear"] {
            assert!(after.contains(text), "{after}");
        }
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
        let error = GitHubBackup::with_base("tok", "alice", "notes", &base)
            .update_file("a.md", |_| panic!("nothing was read"))
            .unwrap_err();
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
        let report = backup.sync_notes(&notes, &[]).unwrap();
        assert_eq!(
            report,
            SyncReport {
                synced_notes: 1,
                files_written: 1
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
        let report = backup.sync_all_transcripts(&[tx], &[]).unwrap();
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
        let error = backup.ensure_repo().unwrap_err();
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
        let error = backup.ensure_repo().unwrap_err();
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
        let error = backup.ensure_repo().unwrap_err();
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
        assert_eq!(error.code, "github_sync_failed");
        assert!(error.message.contains("422"));
        // Exactly GET-then-PUT: no second (retry) GET/PUT pair.
        let requests = handle.join().unwrap();
        assert_eq!(requests.len(), 2, "422 must not trigger the conflict retry");
    }
}
