//! What sharing notes between devices asks of GitHub (`docs/NOTE-SYNC.md`,
//! section 3): is something new there, which files does the newest commit
//! hold, one of them by its `sha`, and one of this device's written.
//!
//! A [`Round`] begins with the two cheap questions, and only through one can
//! a file be read or written, so a repository that is not private is found
//! out before either. [`NotesSeen`] lasts from one round to the next: the
//! answers GitHub need not repeat, and how long to wait before the next
//! request or write.
//!
//! No error here holds the repository's name, a path, the token or a word of
//! GitHub's answer, and nothing is logged. The caller knows which file it
//! asked for.

use std::collections::HashMap;
use std::io::Read as _;
use std::time::{Duration, Instant};

use base64::Engine as _;
use reqwest::blocking::RequestBuilder;
use reqwest::StatusCode;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::blob_sha::{blob_sha, is_sha};
use super::{
    about_the_file, encode_path, failure, file_day, http_failure, passing, refusal, refused,
    repo_is_private, rule_of_the_repository, unauthorized, GitHubBackup, Rule, SyncError, TIMEOUT,
};
use crate::error::CommandError;
use crate::note_file::{self, NotePath, MAX_FILE_BYTES};

const JSON: &str = "application/vnd.github+json";
/// The newest commit's `sha` and nothing else.
const SHA: &str = "application/vnd.github.sha";
/// A file's content as it is, in place of base64 inside JSON.
const RAW: &str = "application/vnd.github.raw+json";
/// Names the `sha` of a file over 1 MB too, which the plain one need not.
const OBJECT: &str = "application/vnd.github.object+json";

/// What GitHub asks for between two writes.
const BETWEEN_WRITES: Duration = Duration::from_secs(1);
/// A write that met another one is sent again so many times.
const SEND_AGAIN: u32 = 3;
/// Up to this much is added to the wait before that, so two devices that met
/// do not meet again.
const APART: Duration = Duration::from_secs(2);
/// GitHub's own advice for a refusal that names no time.
const UNNAMED_WAIT: Duration = Duration::from_secs(60);
/// A round that lasts longer, such as the first upload, asks again whether
/// the repository is private.
const ASK_AGAIN: Duration = Duration::from_secs(5 * 60);
/// Folders listed one by one when the whole list is cut off. The design
/// allows as many devices.
const MAX_FOLDERS: usize = 50;
/// More than GitHub's longest list of files (100,000), so that no answer can
/// fill the memory.
const MAX_ANSWER: usize = 64 * 1024 * 1024;

/// The time and chance the waits need, so that tests wait for nothing.
pub(crate) trait Clock: Send {
    fn now(&self) -> Instant;
    fn sleep(&self, wait: Duration);
    /// Any duration up to `most`.
    fn random(&self, most: Duration) -> Duration;
}

struct RealClock;

impl Clock for RealClock {
    fn now(&self) -> Instant {
        Instant::now()
    }

    fn sleep(&self, wait: Duration) {
        std::thread::sleep(wait);
    }

    fn random(&self, most: Duration) -> Duration {
        let (chance, _) = uuid::Uuid::new_v4().as_u64_pair();
        Duration::from_millis(chance % (most.as_millis() as u64 + 1))
    }
}

/// What lasts between rounds, in memory only. The answers are of one
/// repository and one sign-in; the waits hold whatever is connected.
pub struct NotesSeen {
    /// Hash of the repository's name and the token the answers belong to.
    of: Option<[u8; 32]>,
    repository: Option<Seen<u64>>,
    commit: Option<Seen<String>>,
    /// No write before this.
    next_write: Option<Instant>,
    /// GitHub takes no request before this.
    refused_until: Option<Instant>,
    clock: Box<dyn Clock>,
}

/// An answer, and the `ETag` that asks whether it still holds.
struct Seen<T> {
    etag: String,
    answer: T,
}

impl Default for NotesSeen {
    fn default() -> Self {
        Self::with_clock(Box::new(RealClock))
    }
}

impl NotesSeen {
    pub(crate) fn with_clock(clock: Box<dyn Clock>) -> Self {
        Self {
            of: None,
            repository: None,
            commit: None,
            next_write: None,
            refused_until: None,
            clock,
        }
    }

    fn forget_answers(&mut self) {
        self.repository = None;
        self.commit = None;
    }

    /// What is left of the wait GitHub asked for.
    fn refused_for(&self) -> Option<Duration> {
        let left = self.refused_until?.duration_since(self.clock.now());
        (!left.is_zero()).then_some(left)
    }

    fn wait_to_write(&self) {
        if let Some(next) = self.next_write {
            let left = next.duration_since(self.clock.now());
            if !left.is_zero() {
                self.clock.sleep(left);
            }
        }
    }
}

/// Why one file was not read or written.
#[derive(Debug)]
pub enum NoteFileError {
    /// Nothing more can be asked for now.
    Stop(SyncError),
    /// Only this file; the others can go on. Without a `retry` the same
    /// request will fail again: too large, not text, or not accepted.
    File(SyncError),
}

impl From<SyncError> for NoteFileError {
    fn from(error: SyncError) -> Self {
        Self::Stop(error)
    }
}

/// An error of one file that will stay.
fn rejected(why: &str) -> NoteFileError {
    NoteFileError::File(CommandError::new("github_file_rejected", why).into())
}

/// An error of one file that may be gone the next time.
fn file_passing(why: &str) -> NoteFileError {
    NoteFileError::File(passing(why))
}

/// A file of the notes, as a commit lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedFile {
    /// As `note_file` writes it, which is the only way it is taken.
    pub path: String,
    pub at: NotePath,
    pub sha: String,
    /// In bytes, by GitHub's word.
    pub size: u64,
}

/// The files of the notes that a commit holds.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Listing {
    pub files: Vec<ListedFile>,
    /// GitHub cut the list off, and each device's own as well: there are
    /// more files than these, so the commit must not be kept as seen.
    pub cut_off: bool,
}

/// What became of a file to be written.
#[must_use]
#[derive(Debug, PartialEq, Eq)]
pub enum Written {
    /// It is there as it was sent, under this `sha`.
    Yes(String),
    /// The file there is not the one the caller knew, so it was left as it
    /// is: it may hold words nobody has read here. The next round lists and
    /// reads it.
    ChangedThere,
}

/// One round of requests to a repository that is private.
pub struct Round<'r> {
    github: &'r GitHubBackup<'r>,
    seen: &'r mut NotesSeen,
    asked: Instant,
    repository: u64,
    commit: Option<String>,
}

impl GitHubBackup<'_> {
    /// Asks what is new: two requests, and when nothing is, two that count
    /// against no limit. Ends here when the repository is not private.
    pub fn begin_round<'r>(&'r self, seen: &'r mut NotesSeen) -> Result<Round<'r>, SyncError> {
        let mut of = Sha256::new();
        for part in [&self.api, &self.owner, &self.repo, &self.token] {
            of.update(part);
            of.update([0]);
        }
        let of: [u8; 32] = of.finalize().into();
        if seen.of != Some(of) {
            seen.forget_answers();
            seen.of = Some(of);
        }
        let asked = seen.clock.now();
        let repository = self.ask_repository(seen)?;
        let commit = self.ask_commit(seen)?;
        Ok(Round {
            github: self,
            seen,
            asked,
            repository,
            commit,
        })
    }

    /// The repository's number, once it is known to be private.
    fn ask_repository(&self, seen: &mut NotesSeen) -> Result<u64, SyncError> {
        let known = seen.repository.as_ref().map(|known| known.etag.clone());
        let request = self.get("", JSON, known.as_deref());
        let answer = self.ask(seen, request, MAX_ANSWER)?;
        if answer.status == StatusCode::NOT_MODIFIED {
            let known = seen.repository.as_ref().map(|known| known.answer);
            return known.ok_or_else(not_understood);
        }
        // Whatever it says now, the last answer holds no more.
        let before = seen.repository.take().map(|known| known.answer);
        if answer.status.as_u16() == 404 {
            seen.commit = None;
            return Err(CommandError::new(
                "github_repo_missing",
                "Your notes repository was not found, or Scribe has no access to it. \
                 Check both on GitHub, then try again.",
            )
            .into());
        }
        if !answer.status.is_success() {
            return Err(unexpected(answer.status, "checking your notes repository"));
        }
        let json = answer.json()?;
        if !repo_is_private(&json) {
            seen.commit = None;
            return Err(CommandError::new(
                "github_repo_public",
                "Your notes repository is not private, so others may read what is in it. \
                 Scribe has stopped sending and bringing in notes. Make it private on GitHub.",
            )
            .into());
        }
        let number = json
            .get("id")
            .and_then(Value::as_u64)
            .ok_or_else(not_understood)?;
        // The commit was another repository's, under the same name.
        if before != Some(number) {
            seen.commit = None;
        }
        seen.repository = answer.etag.map(|etag| Seen {
            etag,
            answer: number,
        });
        Ok(number)
    }

    /// The newest commit, or `None` when the repository is empty.
    fn ask_commit(&self, seen: &mut NotesSeen) -> Result<Option<String>, SyncError> {
        let known = seen.commit.as_ref().map(|known| known.etag.clone());
        let request = self.get("/commits/HEAD", SHA, known.as_deref());
        let answer = self.ask(seen, request, MAX_ANSWER)?;
        if answer.status == StatusCode::NOT_MODIFIED {
            let known = seen.commit.as_ref().map(|known| known.answer.clone());
            return known.map(Some).ok_or_else(not_understood);
        }
        seen.commit = None;
        // Empty, or not made ready yet. Nothing can be lost by taking the one
        // for the other: a file that is there after all is not written over.
        if answer.status.as_u16() == 409 {
            return Ok(None);
        }
        if !answer.status.is_success() {
            return Err(unexpected(answer.status, "asking for the newest notes"));
        }
        let commit = answer.text().trim().to_string();
        if !is_sha(&commit) {
            return Err(not_understood());
        }
        seen.commit = answer.etag.map(|etag| Seen {
            etag,
            answer: commit.clone(),
        });
        Ok(Some(commit))
    }

    /// GET something of the repository, or, with an empty `what`, itself.
    fn get(&self, what: &str, accept: &str, etag: Option<&str>) -> RequestBuilder {
        let request = self
            .client
            .get(self.address(what))
            .timeout(TIMEOUT)
            .header("Accept", accept);
        match etag {
            Some(etag) => request.header("If-None-Match", etag),
            None => request,
        }
    }

    fn address(&self, what: &str) -> String {
        format!("{}/repos/{}/{}{what}", self.api, self.owner, self.repo)
    }

    /// Sends a request, unless sharing was turned off or GitHub's own wait is
    /// not over. A sign-in that no longer holds and a refusal are errors; any
    /// other answer is the caller's to judge.
    fn ask(
        &self,
        seen: &mut NotesSeen,
        request: RequestBuilder,
        most: usize,
    ) -> Result<Answer, SyncError> {
        self.check_wanted()?;
        if let Some(left) = seen.refused_for() {
            return Err(refused(Some(left)));
        }
        let response = request
            .header("Authorization", self.bearer())
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            // The address names the repository.
            .map_err(|error| passing(format!("Could not reach GitHub. {}", error.without_url())))?;
        let status = response.status();
        if status.as_u16() == 401 {
            return Err(unauthorized().into());
        }
        let headers = response.headers().clone();
        let mut body = Vec::new();
        response
            .take(most as u64 + 1)
            .read_to_end(&mut body)
            .map_err(|_| passing("GitHub's answer did not arrive whole."))?;
        let answer = Answer {
            status,
            etag: headers
                .get("etag")
                .and_then(|etag| etag.to_str().ok())
                .map(str::to_owned),
            too_long: body.len() > most,
            body,
        };
        // Only a failure says why in words.
        let why = if status.is_success() {
            Default::default()
        } else {
            answer.text()
        };
        if let Some(wait) = refusal(status, &headers, &why) {
            seen.refused_until = Some(seen.clock.now() + wait.unwrap_or(UNNAMED_WAIT));
            return Err(refused(wait));
        }
        Ok(answer)
    }
}

impl Round<'_> {
    /// Another one than last time is another repository, whatever its name:
    /// what was kept about the files of the last one is not about these.
    pub fn repository(&self) -> u64 {
        self.repository
    }

    /// The newest commit; `None` in an empty repository. The same as the last
    /// one brought in means that nobody wrote anything since.
    pub fn commit(&self) -> Option<&str> {
        self.commit.as_deref()
    }

    /// The files of the notes in this round's commit. One request, or a few
    /// when the list is cut off.
    pub fn list(&mut self) -> Result<Listing, SyncError> {
        let mut listing = Listing::default();
        let Some(commit) = self.commit.clone() else {
            return Ok(listing);
        };
        let all = self.tree(&commit, true)?;
        if !all.cut_off {
            listing.add("", all);
            return Ok(listing);
        }
        // Each device's folder on its own, by the `sha`s on the way to it.
        let top = self.tree(&commit, false)?;
        listing.cut_off |= top.cut_off;
        let Some(notes) = top.folders.get("notes") else {
            return Ok(listing);
        };
        let devices = self.tree(notes, false)?;
        listing.cut_off |= devices.cut_off;
        let mut folders: Vec<(String, String)> = devices.folders.into_iter().collect();
        folders.retain(|(folder, _)| note_file::valid_folder(folder));
        folders.sort_unstable();
        listing.cut_off |= folders.len() > MAX_FOLDERS;
        for (folder, sha) in folders.iter().take(MAX_FOLDERS) {
            let files = self.tree(sha, true)?;
            listing.cut_off |= files.cut_off;
            listing.add(&format!("notes/{folder}/"), files);
        }
        Ok(listing)
    }

    /// The text of a listed file. It is given only when it is whole: when it
    /// counts to the `sha` it was asked for by.
    pub fn read(&mut self, file: &ListedFile) -> Result<String, NoteFileError> {
        if file.size > MAX_FILE_BYTES as u64 {
            return Err(rejected(TOO_LARGE));
        }
        if !is_sha(&file.sha) {
            return Err(rejected("GitHub does not say which file it is."));
        }
        self.still_private()?;
        let what = format!("/git/blobs/{}", file.sha);
        let request = self.github.get(&what, RAW, None);
        let request = request.timeout(time_for(file.size));
        let answer = self.github.ask(self.seen, request, MAX_FILE_BYTES)?;
        if !answer.status.is_success() {
            return Err(if about_the_file(answer.status, &answer.text()) {
                rejected("GitHub did not give out the file.")
            } else {
                gone_or(answer.status, "reading a file").into()
            });
        }
        if answer.too_long {
            return Err(rejected(TOO_LARGE));
        }
        if blob_sha(&answer.body) != file.sha {
            return Err(file_passing("The file was damaged on the way from GitHub."));
        }
        String::from_utf8(answer.body).map_err(|_| rejected("The file is not text."))
    }

    /// Writes `text` as this device's file at `path`. `known` is the `sha` of
    /// the file it takes the place of, whose notes the caller has read, or
    /// `None` when there is none. At most one write a second, so this can
    /// take one.
    ///
    /// GitHub also refuses a write that met another device's, to whatever
    /// file. Then it is sent again, as long as the file itself is still the
    /// one that is `known`.
    pub fn write(
        &mut self,
        path: &str,
        known: Option<&str>,
        text: &str,
    ) -> Result<Written, NoteFileError> {
        if note_file::parse_path(path).is_none() {
            return Err(rejected("Scribe does not write files there."));
        }
        if text.len() > MAX_FILE_BYTES {
            return Err(rejected(TOO_LARGE));
        }
        let new = blob_sha(text.as_bytes());
        for again in 0.. {
            if self.put(path, known, text, &new)? {
                return Ok(Written::Yes(new));
            }
            if again == SEND_AGAIN {
                break;
            }
            let wait = BETWEEN_WRITES + self.seen.clock.random(APART);
            self.seen.clock.sleep(wait);
            let there = self.sha_there(path)?;
            // Also when it was taken before and only the answer got lost.
            if there.as_ref() == Some(&new) {
                return Ok(Written::Yes(new));
            }
            if there.as_deref() != known {
                return Ok(Written::ChangedThere);
            }
        }
        Err(file_passing("Other devices kept writing at the same time."))
    }

    /// Sends the file once: `false` when the repository or the file was not
    /// as GitHub was told.
    fn put(
        &mut self,
        path: &str,
        known: Option<&str>,
        text: &str,
        new: &str,
    ) -> Result<bool, NoteFileError> {
        self.still_private()?;
        let mut body = json!({
            "message": format!("scribe: notes {}", file_day(path)),
            "content": base64::engine::general_purpose::STANDARD.encode(text),
        });
        if let Some(sha) = known {
            body["sha"] = json!(sha);
        }
        let request = self
            .github
            .client
            .put(self.github.contents_url(path))
            .timeout(time_for(text.len() as u64))
            .header("Accept", JSON)
            .body(body.to_string());
        self.seen.wait_to_write();
        let answer = self.github.ask(self.seen, request, MAX_FILE_BYTES);
        // From its end, and whatever became of it.
        self.seen.next_write = Some(self.seen.clock.now() + BETWEEN_WRITES);
        let answer = answer?;
        if answer.status.is_success() {
            // Without it something else answered, such as an address the
            // request was sent on to as a question.
            let json = answer.json().unwrap_or_default();
            let there = json.pointer("/content/sha").and_then(Value::as_str);
            return if there == Some(new) {
                Ok(true)
            } else {
                Err(file_passing("GitHub did not confirm the file."))
            };
        }
        let (status, why) = (answer.status, answer.text());
        match rule_of_the_repository(status, &why) {
            Some(Rule::Secret) => {
                return Err(rejected(
                    "A rule of the repository says the file holds a secret.",
                ))
            }
            Some(Rule::Other) => {
                return Err(SyncError::from(failure(
                    "A rule of the GitHub repository does not let Scribe write to it.",
                ))
                .into())
            }
            None => {}
        }
        let added_meanwhile = status.as_u16() == 422
            && known.is_none()
            && why.contains("sha")
            && why.contains("wasn't supplied");
        if status.as_u16() == 409 || added_meanwhile {
            return Ok(false);
        }
        if about_the_file(status, &why) {
            return Err(rejected("GitHub did not accept the file."));
        }
        Err(unexpected(status, "writing a file").into())
    }

    /// The `sha` the file at `path` has now, or `None` when there is none.
    fn sha_there(&mut self, path: &str) -> Result<Option<String>, NoteFileError> {
        self.still_private()?;
        let what = format!("/contents/{}", encode_path(path));
        let request = self.github.get(&what, OBJECT, None);
        let answer = self.github.ask(self.seen, request, MAX_ANSWER)?;
        if answer.status.as_u16() == 404 {
            return Ok(None);
        }
        if !answer.status.is_success() {
            return Err(unexpected(answer.status, "reading a file").into());
        }
        let json = answer.json()?;
        let sha = json.get("sha").and_then(Value::as_str);
        Ok(Some(sha.ok_or_else(not_understood)?.to_string()))
    }

    /// One folder of the repository, by its `sha` or a commit's.
    fn tree(&mut self, sha: &str, recursive: bool) -> Result<Tree, SyncError> {
        self.still_private()?;
        let all = if recursive { "?recursive=1" } else { "" };
        let request = self
            .github
            .get(&format!("/git/trees/{sha}{all}"), JSON, None);
        let answer = self.github.ask(self.seen, request, MAX_ANSWER)?;
        if !answer.status.is_success() {
            return Err(gone_or(answer.status, "listing the files"));
        }
        let json = answer.json()?;
        // An answer without a list is not one that says there are no files.
        let entries = json
            .get("tree")
            .and_then(Value::as_array)
            .ok_or_else(not_understood)?;
        let mut tree = Tree {
            cut_off: json.get("truncated").and_then(Value::as_bool) != Some(false),
            ..Tree::default()
        };
        for entry in entries {
            let field = |name: &str| entry.get(name).and_then(Value::as_str);
            let (Some(path), Some(sha)) = (field("path"), field("sha")) else {
                continue;
            };
            if !is_sha(sha) {
                continue;
            }
            match field("type") {
                Some("blob") => {
                    // Left out, it is found out while reading.
                    let size = entry.get("size").and_then(Value::as_u64);
                    let file = (path.to_string(), sha.to_string(), size.unwrap_or(0));
                    tree.files.push(file);
                }
                Some("tree") => {
                    tree.folders.insert(path.to_string(), sha.to_string());
                }
                _ => {}
            }
        }
        Ok(tree)
    }

    /// Before each request: a round can last for hours, and the repository
    /// can be made public meanwhile.
    fn still_private(&mut self) -> Result<(), SyncError> {
        let now = self.seen.clock.now();
        if now.duration_since(self.asked) < ASK_AGAIN {
            return Ok(());
        }
        let repository = self.github.ask_repository(self.seen)?;
        if repository != self.repository {
            return Err(passing("Your notes repository is another one by now."));
        }
        self.asked = now;
        Ok(())
    }
}

const TOO_LARGE: &str = "The file is larger than 10 MB.";

/// One listed folder.
#[derive(Default)]
struct Tree {
    /// Path from the folder, `sha` and size.
    files: Vec<(String, String, u64)>,
    /// Path from the folder to `sha`.
    folders: HashMap<String, String>,
    cut_off: bool,
}

impl Listing {
    /// Adds the files of the notes among those of the folder `under`.
    fn add(&mut self, under: &str, tree: Tree) {
        for (path, sha, size) in tree.files {
            let path = format!("{under}{path}");
            if let Some(at) = note_file::parse_path(&path) {
                self.files.push(ListedFile {
                    path,
                    at,
                    sha,
                    size,
                });
            }
        }
    }
}

/// How long a file of so many bytes may take: a large one over a slow line
/// needs more than a question does.
fn time_for(bytes: u64) -> Duration {
    TIMEOUT + Duration::from_secs(bytes / 100_000)
}

struct Answer {
    status: StatusCode,
    etag: Option<String>,
    body: Vec<u8>,
    /// `body` is only its beginning.
    too_long: bool,
}

impl Answer {
    fn text(&self) -> std::borrow::Cow<'_, str> {
        String::from_utf8_lossy(&self.body)
    }

    fn json(&self) -> Result<Value, SyncError> {
        serde_json::from_slice(&self.body).map_err(|_| not_understood())
    }
}

fn not_understood() -> SyncError {
    passing("GitHub's answer could not be understood.")
}

fn unexpected(status: StatusCode, doing: &str) -> SyncError {
    let status_code = status.as_u16();
    http_failure(
        status,
        format!("GitHub returned HTTP {status_code} {doing}."),
    )
}

/// For what this round's commit holds. GitHub answers "not found" also when
/// the access to the repository is gone, and the next round's first question
/// says so.
fn gone_or(status: StatusCode, doing: &str) -> SyncError {
    let error = unexpected(status, doing);
    if matches!(status.as_u16(), 404 | 409) {
        passing(error.error.message)
    } else {
        error
    }
}

#[cfg(test)]
mod tests;
