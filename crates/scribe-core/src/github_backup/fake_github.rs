//! Tests: a small GitHub on this computer, for the repository `alice/notes`.
//! It keeps files with their shas and a commit for every change, takes a
//! write only with the right sha as GitHub does, and says what it was asked.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::{json, Value};
use tiny_http::{Header, Method, Request, Response, Server};

use super::blob_sha;
use super::note_requests::Clock;

/// Path to sha.
type Files = BTreeMap<String, String>;

pub(crate) struct State {
    files: Files,
    /// Every content there ever was, by its sha.
    blobs: BTreeMap<String, Vec<u8>>,
    /// Sha and files, the newest last. None in an empty repository.
    commits: Vec<(String, Files)>,
    number: u64,
    public: bool,
    /// `GET contents/2026-06/2026-06-12.md`, in order.
    log: Vec<String>,
    /// How many of those were answered with "not modified".
    unchanged: usize,
    refusal: Option<Refusal>,
    unlisted: bool,
    /// How many entries the list of a folder names, when it is cut short.
    /// The folder "" is the whole list.
    listed: BTreeMap<String, usize>,
    /// Answers for one address: `PUT contents/a.md` to the status and body.
    rejected: BTreeMap<String, (u16, String)>,
    /// Files someone else adds just before the next write to them.
    appears: BTreeMap<String, &'static str>,
    /// So many writes from now on meet a write to another file.
    crossed: u32,
    during: Option<During>,
}

/// What happens here while GitHub takes the last of `writes` files.
struct During {
    writes: u32,
    happens: Box<dyn FnOnce() + Send>,
}

/// What GitHub answers once it has taken `writes` more files.
struct Refusal {
    writes: u32,
    status: u16,
    headers: Vec<(&'static str, String)>,
    body: &'static str,
}

pub(crate) struct FakeGitHub {
    pub(crate) base: String,
    server: Arc<Server>,
    state: Arc<Mutex<State>>,
}

impl FakeGitHub {
    pub(crate) fn start() -> Self {
        let server = Arc::new(Server::http("127.0.0.1:0").unwrap());
        let base = format!("http://{}", server.server_addr().to_ip().unwrap());
        let state = Arc::new(Mutex::new(State::new()));
        let (listener, shared) = (server.clone(), state.clone());
        std::thread::spawn(move || {
            for request in listener.incoming_requests() {
                shared.lock().unwrap().answer(request);
            }
        });
        Self {
            base,
            server,
            state,
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    /// What was asked since the last call.
    pub(crate) fn asked(&self) -> Vec<String> {
        std::mem::take(&mut self.state().log)
    }

    /// How many requests since the last call were answered with "not
    /// modified", which costs nothing of the hourly limit.
    pub(crate) fn unchanged(&self) -> usize {
        std::mem::take(&mut self.state().unchanged)
    }

    pub(crate) fn text(&self, path: &str) -> Option<String> {
        let state = self.state();
        let content = &state.blobs[state.files.get(path)?];
        Some(String::from_utf8(content.clone()).unwrap())
    }

    pub(crate) fn sha(&self, path: &str) -> Option<String> {
        self.state().files.get(path).cloned()
    }

    pub(crate) fn paths(&self) -> Vec<String> {
        self.state().files.keys().cloned().collect()
    }

    /// Someone changes the file on GitHub, or deletes it.
    pub(crate) fn change(&self, path: &str, text: Option<&str>) {
        match text {
            Some(text) => self.change_bytes(path, text.as_bytes()),
            None => {
                let mut state = self.state();
                state.files.remove(path);
                state.commit();
            }
        }
    }

    pub(crate) fn change_bytes(&self, path: &str, content: &[u8]) {
        self.state().store(path, content.to_vec());
    }

    /// Someone opens the repository to everybody, or closes it again.
    pub(crate) fn make_public(&self, public: bool) {
        self.state().public = public;
    }

    /// Another repository, an empty one, takes the place and the name of
    /// this one.
    pub(crate) fn replace_repository(&self) {
        let mut state = self.state();
        state.number += 1;
        state.files.clear();
        state.commits.clear();
    }

    /// The next `writes` meet one of another device: its file is taken and
    /// theirs is not.
    pub(crate) fn cross_writes(&self, writes: u32) {
        self.state().crossed = writes;
    }

    /// Answers everything with `status` once `writes` more files are in.
    pub(crate) fn refuse_after(
        &self,
        writes: u32,
        status: u16,
        headers: &[(&'static str, &str)],
        body: &'static str,
    ) {
        self.state().refusal = Some(Refusal {
            writes,
            status,
            headers: headers
                .iter()
                .map(|(name, value)| (*name, (*value).to_owned()))
                .collect(),
            body,
        });
    }

    /// As for an empty repository, asking for the list of files fails.
    pub(crate) fn cannot_list(&self) {
        self.state().unlisted = true;
    }

    /// The list of files is cut short after `files`.
    pub(crate) fn list_only(&self, files: usize) {
        self.list_only_in("", files);
    }

    /// The list of one folder is cut short after `files`.
    pub(crate) fn list_only_in(&self, folder: &str, files: usize) {
        self.state().listed.insert(folder.to_owned(), files);
    }

    /// Answers every `method` for the file at `path` this way.
    pub(crate) fn reject(&self, method: &str, path: &str, status: u16, body: &str) {
        self.answer_with(&format!("{method} contents/{path}"), status, body);
    }

    /// Answers every request that [`asked`](Self::asked) shows as `asked`
    /// this way.
    pub(crate) fn answer_with(&self, asked: &str, status: u16, body: &str) {
        let answer = (status, body.to_owned());
        self.state().rejected.insert(asked.to_owned(), answer);
    }

    /// Someone else adds the file at `path` between Scribe's read and write.
    pub(crate) fn appears_before_write(&self, path: &str, text: &'static str) {
        self.state().appears.insert(path.to_owned(), text);
    }

    /// Runs `happens` while the write number `writes` from now is on its way,
    /// before it is answered.
    pub(crate) fn during_write(&self, writes: u32, happens: impl FnOnce() + Send + 'static) {
        self.state().during = Some(During {
            writes,
            happens: Box::new(happens),
        });
    }

    pub(crate) fn accept_files(&self) {
        self.state().rejected.clear();
    }

    pub(crate) fn accept_again(&self) {
        self.state().refusal = None;
    }
}

impl Drop for FakeGitHub {
    fn drop(&mut self) {
        self.server.unblock();
    }
}

/// An answer: the status, the `ETag` and the body.
type Reply = (u16, Option<String>, Vec<u8>);

fn say(status: u16, json: Value) -> Reply {
    (status, None, json.to_string().into_bytes())
}

/// The sha of the folder `under` ("" or "notes/") among `files`.
fn folder_sha(files: &Files, under: &str) -> String {
    let held = files.iter().filter(|(path, _)| path.starts_with(under));
    let list: String = held
        .map(|(path, sha)| format!("{} {sha}\n", &path[under.len()..]))
        .collect();
    blob_sha(format!("tree {list}").as_bytes())
}

/// Every folder in `files`: "notes", "notes/pc-aaaaaaaa" and so on.
fn folders(files: &Files) -> Vec<String> {
    let mut folders: Vec<String> = files
        .keys()
        .flat_map(|path| path.match_indices('/').map(|(at, _)| path[..at].to_owned()))
        .collect();
    folders.sort_unstable();
    folders.dedup();
    folders
}

impl State {
    fn new() -> Self {
        Self {
            files: Files::new(),
            blobs: BTreeMap::new(),
            commits: Vec::new(),
            number: 4711,
            public: false,
            log: Vec::new(),
            unchanged: 0,
            refusal: None,
            unlisted: false,
            listed: BTreeMap::new(),
            rejected: BTreeMap::new(),
            appears: BTreeMap::new(),
            crossed: 0,
            during: None,
        }
    }

    fn store(&mut self, path: &str, content: Vec<u8>) -> String {
        let sha = blob_sha(&content);
        self.blobs.insert(sha.clone(), content);
        self.files.insert(path.to_owned(), sha.clone());
        self.commit();
        sha
    }

    fn commit(&mut self) {
        // By its place too, so that going back to an old state is new.
        let (place, tree) = (self.commits.len(), folder_sha(&self.files, ""));
        let sha = blob_sha(format!("commit {place} {tree}").as_bytes());
        self.commits.push((sha, self.files.clone()));
    }

    fn answer(&mut self, mut request: Request) {
        // What comes after "/repos/alice/notes/".
        let asked = request.url().splitn(5, '/').nth(4).unwrap_or_default();
        let asked = asked.to_owned();
        self.log.push(format!("{} {asked}", request.method()));
        let writing = *request.method() == Method::Put;
        if let Some(during) = self.during.as_mut().filter(|_| writing) {
            during.writes -= 1;
            if during.writes == 0 {
                (self.during.take().unwrap().happens)();
            }
        }
        if let Some(refusal) = &mut self.refusal {
            if refusal.writes == 0 {
                let mut response =
                    Response::from_string(refusal.body).with_status_code(refusal.status);
                for (name, value) in &refusal.headers {
                    response.add_header(Header::from_bytes(*name, value.as_bytes()).unwrap());
                }
                let _ = request.respond(response);
                return;
            }
            refusal.writes -= u32::from(writing);
        }
        if let Some((status, body)) = self.rejected.get(&format!("{} {asked}", request.method())) {
            let _ = request.respond(Response::from_string(body).with_status_code(*status));
            return;
        }
        let (status, etag, body) = if asked.is_empty() {
            self.repository()
        } else if asked == "commits/HEAD" {
            self.newest_commit()
        } else if let Some(tree) = asked.strip_prefix("git/trees/") {
            self.tree(tree)
        } else if let Some(sha) = asked.strip_prefix("git/blobs/") {
            match self.blobs.get(sha) {
                Some(content) => (200, None, content.clone()),
                None => say(404, json!({ "message": "Not Found" })),
            }
        } else {
            let path = asked.trim_start_matches("contents/");
            if writing {
                let body: Value = serde_json::from_reader(request.as_reader()).unwrap();
                self.write(path, &body)
            } else {
                self.contents(path)
            }
        };
        let mut headers = request.headers().iter();
        let known = headers.find(|header| header.field.equiv("If-None-Match"));
        if known.is_some_and(|known| Some(known.value.as_str()) == etag.as_deref()) {
            self.unchanged += 1;
            let _ = request.respond(Response::empty(304));
            return;
        }
        let mut response = Response::from_data(body).with_status_code(status);
        if let Some(etag) = etag {
            response.add_header(Header::from_bytes("ETag", etag).unwrap());
        }
        let _ = request.respond(response);
    }

    fn repository(&self) -> Reply {
        let visibility = if self.public { "public" } else { "private" };
        let body = json!({
            "id": self.number,
            "full_name": "alice/notes",
            "private": !self.public,
            "visibility": visibility,
        });
        let body = body.to_string().into_bytes();
        (200, Some(format!("W/\"{}\"", blob_sha(&body))), body)
    }

    fn newest_commit(&self) -> Reply {
        match self.commits.last() {
            Some((sha, _)) => (200, Some(format!("\"{sha}\"")), sha.clone().into_bytes()),
            None => say(409, json!({ "message": "Git Repository is empty." })),
        }
    }

    /// `HEAD`, or a commit's or a folder's sha, with or without `?recursive=1`.
    fn tree(&self, asked: &str) -> Reply {
        if self.unlisted || self.commits.is_empty() {
            return say(409, json!({ "message": "Git Repository is empty." }));
        }
        let (sha, recursive) = match asked.strip_suffix("?recursive=1") {
            Some(sha) => (sha, true),
            None => (asked, false),
        };
        let commit = if sha == "HEAD" {
            self.commits.last()
        } else {
            self.commits.iter().find(|(commit, _)| commit == sha)
        };
        // The files, and the folder with a "/" behind it.
        let found = match commit {
            Some((_, files)) => Some((files, String::new())),
            None => self.commits.iter().rev().find_map(|(_, files)| {
                let mut under = folders(files).into_iter().map(|folder| folder + "/");
                Some((files, under.find(|under| folder_sha(files, under) == sha)?))
            }),
        };
        let Some((files, under)) = found else {
            return say(404, json!({ "message": "Not Found" }));
        };
        let mut entries = BTreeMap::new();
        for (path, sha) in files {
            if let Some(name) = path.strip_prefix(&under) {
                let size = self.blobs[sha].len();
                let entry = json!({ "path": name, "type": "blob", "sha": sha, "size": size });
                entries.insert(name.to_owned(), entry);
            }
        }
        for folder in folders(files) {
            if let Some(name) = folder.strip_prefix(&under) {
                let sha = folder_sha(files, &format!("{folder}/"));
                let entry = json!({ "path": name, "type": "tree", "sha": sha });
                entries.insert(name.to_owned(), entry);
            }
        }
        entries.retain(|name, _| recursive || !name.contains('/'));
        // The first level alone is short enough, also when the whole is not.
        let first_level = under.is_empty() && !recursive;
        let most = self.listed.get(under.trim_end_matches('/'));
        let most = most.filter(|_| !first_level).copied();
        let tree = entries.into_values().take(most.unwrap_or(usize::MAX));
        let tree: Vec<Value> = tree.collect();
        say(200, json!({ "tree": tree, "truncated": most.is_some() }))
    }

    fn contents(&self, path: &str) -> Reply {
        let Some(sha) = self.files.get(path) else {
            return say(404, json!({ "message": "Not Found" }));
        };
        let content = base64::engine::general_purpose::STANDARD.encode(&self.blobs[sha]);
        let file = json!({ "sha": sha, "encoding": "base64", "content": content });
        say(200, file)
    }

    fn write(&mut self, path: &str, body: &Value) -> Reply {
        if let Some(text) = self.appears.remove(path) {
            self.store(path, text.into());
        }
        if self.crossed > 0 {
            self.crossed -= 1;
            let theirs = format!("from another device, {} to go", self.crossed);
            self.store("elsewhere.md", theirs.into_bytes());
            return say(409, json!({ "message": "is at a1 but expected b2" }));
        }
        let sha = body.get("sha").and_then(Value::as_str);
        if sha == self.files.get(path).map(String::as_str) {
            let text = body["content"].as_str().unwrap();
            let base64 = base64::engine::general_purpose::STANDARD;
            let sha = self.store(path, base64.decode(text).unwrap());
            say(200, json!({ "content": { "sha": sha } }))
        } else if sha.is_none() {
            let message = "Invalid request.\n\n\"sha\" wasn't supplied.";
            say(422, json!({ "message": message }))
        } else {
            say(409, json!({ "message": "does not match" }))
        }
    }
}

/// A clock on which a wait is over at once, and is remembered.
#[derive(Clone)]
pub(crate) struct TestClock(Arc<Mutex<(Instant, Vec<Duration>)>>);

impl TestClock {
    pub(crate) fn new() -> Self {
        Self(Arc::new(Mutex::new((Instant::now(), Vec::new()))))
    }

    /// Time goes by.
    pub(crate) fn pass(&self, time: Duration) {
        self.0.lock().unwrap().0 += time;
    }

    /// The waits since the last call.
    pub(crate) fn waits(&self) -> Vec<Duration> {
        std::mem::take(&mut self.0.lock().unwrap().1)
    }
}

impl Clock for TestClock {
    fn now(&self) -> Instant {
        self.0.lock().unwrap().0
    }

    fn sleep(&self, wait: Duration) {
        let mut clock = self.0.lock().unwrap();
        clock.0 += wait;
        clock.1.push(wait);
    }

    /// Always a quarter of what it can be.
    fn random(&self, most: Duration) -> Duration {
        most / 4
    }
}
