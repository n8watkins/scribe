//! Tests: a small GitHub on this computer, for the repository `alice/notes`.
//! It keeps files with their shas, takes a write only with the right sha as
//! GitHub does, and says what it was asked.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use base64::Engine as _;
use serde_json::json;
use tiny_http::{Header, Method, Request, Response, Server};

#[derive(Default)]
pub(crate) struct State {
    /// Path to (sha, text).
    files: BTreeMap<String, (String, String)>,
    versions: u32,
    /// `GET contents/2026-06/2026-06-12.md`, in order.
    log: Vec<String>,
    refusal: Option<Refusal>,
    unlisted: bool,
    /// How many files the list names, when it is cut short.
    listed: Option<usize>,
    /// Answers for one file: `PUT contents/a.md` to the status and the body.
    rejected: BTreeMap<String, (u16, &'static str)>,
    /// Files someone else adds just before the next write to them.
    appears: BTreeMap<String, &'static str>,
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
        let state = Arc::new(Mutex::new(State::default()));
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

    pub(crate) fn text(&self, path: &str) -> Option<String> {
        self.state().files.get(path).map(|(_, text)| text.clone())
    }

    pub(crate) fn paths(&self) -> Vec<String> {
        self.state().files.keys().cloned().collect()
    }

    /// Someone changes the file on GitHub, or deletes it.
    pub(crate) fn change(&self, path: &str, text: Option<&str>) {
        let mut state = self.state();
        match text {
            Some(text) => drop(state.store(path, text.to_owned())),
            None => drop(state.files.remove(path)),
        }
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
        self.state().listed = Some(files);
    }

    /// Answers every `method` for the file at `path` this way.
    pub(crate) fn reject(&self, method: &str, path: &str, status: u16, body: &'static str) {
        let asked = format!("{method} contents/{path}");
        self.state().rejected.insert(asked, (status, body));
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

impl State {
    fn store(&mut self, path: &str, text: String) -> String {
        self.versions += 1;
        let sha = format!("sha{}", self.versions);
        self.files.insert(path.to_owned(), (sha.clone(), text));
        sha
    }

    fn answer(&mut self, mut request: Request) {
        let asked = request.url().trim_start_matches("/repos/alice/notes");
        let asked = asked.trim_start_matches('/').to_owned();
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
            let _ = request.respond(Response::from_string(*body).with_status_code(*status));
            return;
        }
        let base64 = base64::engine::general_purpose::STANDARD;
        let (status, body) = if asked.is_empty() {
            (200, json!({ "private": true }))
        } else if asked.starts_with("git/trees/") && self.unlisted {
            (409, json!({ "message": "Git Repository is empty." }))
        } else if asked.starts_with("git/trees/") {
            let tree: Vec<_> = self
                .files
                .iter()
                .take(self.listed.unwrap_or(usize::MAX))
                .map(|(path, (sha, _))| json!({ "path": path, "type": "blob", "sha": sha }))
                .collect();
            (
                200,
                json!({ "tree": tree, "truncated": self.listed.is_some() }),
            )
        } else {
            let path = asked.trim_start_matches("contents/");
            if writing {
                if let Some(text) = self.appears.remove(path) {
                    self.store(path, text.to_owned());
                }
            }
            let there = self.files.get(path).cloned();
            if writing {
                let body: serde_json::Value = serde_json::from_reader(request.as_reader()).unwrap();
                let sha = body.get("sha").and_then(|sha| sha.as_str());
                if sha == there.as_ref().map(|(sha, _)| sha.as_str()) {
                    let text = base64.decode(body["content"].as_str().unwrap()).unwrap();
                    let sha = self.store(path, String::from_utf8(text).unwrap());
                    (200, json!({ "content": { "sha": sha } }))
                } else if sha.is_none() {
                    let message = "Invalid request.\n\n\"sha\" wasn't supplied.";
                    (422, json!({ "message": message }))
                } else {
                    (409, json!({ "message": "does not match" }))
                }
            } else if let Some((sha, text)) = there {
                let content = base64.encode(text);
                (
                    200,
                    json!({ "sha": sha, "encoding": "base64", "content": content }),
                )
            } else {
                (404, json!({ "message": "Not Found" }))
            }
        };
        let response = Response::from_string(body.to_string()).with_status_code(status);
        let _ = request.respond(response);
    }
}
