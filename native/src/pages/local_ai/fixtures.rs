//! A fixture engine for the Local AI page's proofs and tests: settings kept
//! in memory and checked by the engine's own rules (`AppSettings::validate`,
//! so a refused save says today's words), a model server that is never
//! reached (its answers are chosen here), and a Transform selection that
//! touches no other app. A proof run (`--frame-proof`) gets it instead of
//! the real engine; every command it hears is written, one per line, to its
//! journal (`local-ai-calls.txt` in the data folder). The journal and the
//! log name a prompt or an instruction by its length only, and an address
//! by its scheme, host and length (a password or key can be in the rest).
//! As the engine's, a transform is refused while Local AI is off.

use std::io::Write as _;
use std::path::PathBuf;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use scribe_core::{error::CommandError, settings::AppSettings};

use super::engine::{LocalAiEngine, LocalAiSettings, Patch, Probe};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

type Gate = (Mutex<bool>, Condvar);

fn release(gate: &Gate) {
    *lock(&gate.0) = false;
    gate.1.notify_all();
}

/// Waits while `gate` is held, for at most 20 seconds.
fn wait_while(gate: &Gate) {
    let until = Instant::now() + Duration::from_secs(20);
    let mut held = lock(&gate.0);
    while *held {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        held = gate
            .1
            .wait_timeout(held, left)
            .unwrap_or_else(PoisonError::into_inner)
            .0;
    }
}

/// The models the fixture's server lists (the same as today's capture's,
/// `native/gallery/web/mock-ipc.js`).
pub const MODELS: [&str; 2] = ["gemma-3-4b-it", "qwen2.5-7b-instruct"];
/// What a finished transform says.
pub const TRANSFORMED: &str = "Selection transformed.";

/// How the fixture's model server answers "Test connection".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Server {
    /// Up, listing [`MODELS`].
    Models,
    /// Up, with no model loaded.
    NoModels,
    /// Not running.
    Down,
    /// Answers, but not with an OpenAI-compatible model list.
    Nonsense,
}

/// A server by the name a proof request gives it (`local-ai-server`).
pub fn server(name: &str) -> Option<Server> {
    Some(match name {
        "models" => Server::Models,
        "none" => Server::NoModels,
        "down" => Server::Down,
        "nonsense" => Server::Nonsense,
        _ => return None,
    })
}

/// A picture's or a proof's state of the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scene {
    pub name: &'static str,
    pub enabled: bool,
    /// The saved address; `None` for the engine's own (this PC).
    pub endpoint: Option<&'static str>,
    /// The server's answer, and whether "Test connection" was pressed.
    pub server: Server,
    pub tested: bool,
    /// The next save fails with this message (the `error` scene).
    pub fail: Option<&'static str>,
}

/// The scenes, by name: `on` (today's capture: Local AI on, a model set),
/// `off`, `connected` and `empty` (tested, a reachable server with and
/// without models), `down` (tested, nothing answered), `error` (a refused
/// save and the error line), and `remote` and `remote-https` (a server on
/// another computer, without and with encryption).
pub fn scene(name: &str) -> Option<Scene> {
    let scene = |name, enabled, server, tested, fail| Scene {
        name,
        enabled,
        endpoint: None,
        server,
        tested,
        fail,
    };
    Some(match name {
        "on" => scene("on", true, Server::Models, false, None),
        "off" => scene("off", false, Server::Models, false, None),
        "connected" => scene("connected", true, Server::Models, true, None),
        "empty" => scene("empty", true, Server::NoModels, true, None),
        "down" => scene("down", true, Server::Down, true, None),
        "error" => scene(
            "error",
            true,
            Server::Models,
            false,
            Some("notesAnalysisEndpoint must be an http(s) URL when notes analysis is enabled."),
        ),
        "remote" => Scene {
            endpoint: Some("http://192.168.1.20:1234/v1"),
            ..scene("remote", true, Server::Models, true, None)
        },
        "remote-https" => Scene {
            endpoint: Some("https://ai.example.com/v1"),
            ..scene("remote-https", true, Server::Models, true, None)
        },
        _ => return None,
    })
}

/// The stored settings of the fixture: the engine's defaults, Local AI on
/// with a model set, as today's capture shows the page.
pub fn app_settings(enabled: bool) -> AppSettings {
    let mut settings = AppSettings {
        notes_analysis_enabled: enabled,
        notes_analysis_model: if enabled {
            MODELS[0].to_string()
        } else {
            String::new()
        },
        ..AppSettings::default()
    };
    settings.hotkeys.transform_selection = "Ctrl+Alt+R".to_string();
    settings
}

pub struct FixtureLocalAi {
    settings: Mutex<AppSettings>,
    server: Mutex<Server>,
    /// The next settings command fails with this message.
    fail_next: Mutex<Option<String>>,
    /// The next transform fails with this message.
    transform_fails: Mutex<Option<String>>,
    /// While set, "Test connection" and Transform selection wait (a slow
    /// server), until [`FixtureLocalAi::release`] or 20 seconds.
    held: (Mutex<bool>, Condvar),
    /// While set, saves wait the same way (a slow database).
    saves_held: (Mutex<bool>, Condvar),
    calls: Mutex<Vec<String>>,
    journal: Mutex<Option<PathBuf>>,
}

impl FixtureLocalAi {
    pub fn new(journal: Option<PathBuf>) -> Self {
        Self {
            settings: Mutex::new(app_settings(true)),
            server: Mutex::new(Server::Models),
            fail_next: Mutex::new(None),
            transform_fails: Mutex::new(None),
            held: (Mutex::new(false), Condvar::new()),
            saves_held: (Mutex::new(false), Condvar::new()),
            calls: Mutex::new(Vec::new()),
            journal: Mutex::new(journal),
        }
    }

    /// A scene's settings and server (its refusal is set apart, with
    /// [`FixtureLocalAi::fail_next`], when the scene asks for it).
    pub fn set_scene(&self, scene: &Scene) {
        let mut settings = app_settings(scene.enabled);
        if let Some(endpoint) = scene.endpoint {
            settings.notes_analysis_endpoint = endpoint.to_string();
        }
        *lock(&self.settings) = settings;
        *lock(&self.server) = scene.server;
    }

    pub fn set_server(&self, server: Server) {
        *lock(&self.server) = server;
    }

    pub fn stored(&self) -> LocalAiSettings {
        LocalAiSettings::from_settings(&lock(&self.settings))
    }

    /// The next settings command fails with `message`.
    pub fn fail_next(&self, message: &str) {
        *lock(&self.fail_next) = Some(message.to_string());
    }

    /// The next transform fails with `message`.
    pub fn fail_transform(&self, message: &str) {
        *lock(&self.transform_fails) = Some(message.to_string());
    }

    /// The server is slow: tests and transforms wait.
    pub fn hold(&self) {
        *lock(&self.held.0) = true;
    }

    pub fn release(&self) {
        release(&self.held);
    }

    /// Saves are slow: each waits until [`FixtureLocalAi::release_saves`].
    pub fn hold_saves(&self) {
        *lock(&self.saves_held.0) = true;
    }

    pub fn release_saves(&self) {
        release(&self.saves_held);
    }

    fn wait_while_held(&self) {
        wait_while(&self.held);
    }

    pub fn calls(&self) -> Vec<String> {
        lock(&self.calls).clone()
    }

    /// Writes `call` to the journal as one line in one write, under a lock:
    /// calls from the settings thread and from Test connection's or a
    /// transform's own thread never interleave in it.
    fn record(&self, call: String) {
        log::info!("Fixture local AI engine: {call}");
        let journal = lock(&self.journal);
        if let Some(path) = journal.as_ref() {
            let line = format!("{call}\n");
            let written = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .and_then(|mut file| file.write_all(line.as_bytes()));
            if let Err(error) = written {
                log::warn!(
                    "The fixture local AI engine could not write {}: {error}",
                    path.display()
                );
            }
        }
        lock(&self.calls).push(call);
    }

    fn refusal(&self) -> Result<(), CommandError> {
        match lock(&self.fail_next).take() {
            Some(message) => Err(CommandError::invalid_settings(message)),
            None => Ok(()),
        }
    }
}

/// How an address is written in the journal: its scheme and host only,
/// and its length. Never the rest: a user name and password before the
/// host, or a key in the path or the query, can be in it.
pub fn redact_address(address: &str) -> String {
    let address = address.trim();
    let length = address.chars().count();
    let Some((scheme, rest)) = address.split_once("://") else {
        return format!("({length} characters)");
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or_default();
    format!("{scheme}://{host} ({length} characters)")
}

/// How a patch is written in the journal: a prompt by its length only, an
/// address by its scheme, host and length ([`redact_address`]).
pub fn describe(patch: &Patch) -> String {
    match patch {
        Patch::Enabled(on) => format!("patch {}={on}", patch.key()),
        Patch::Endpoint(text) => format!("patch {} {}", patch.key(), redact_address(text)),
        Patch::Model(text) => format!("patch {}={text}", patch.key()),
        Patch::Prompt(text) => format!(
            "patch {} ({} characters)",
            patch.key(),
            text.chars().count()
        ),
    }
}

impl LocalAiEngine for FixtureLocalAi {
    fn settings(&self) -> Result<LocalAiSettings, CommandError> {
        self.record("settings".into());
        self.refusal()?;
        Ok(self.stored())
    }

    fn patch(&self, patch: &Patch) -> Result<LocalAiSettings, CommandError> {
        self.record(describe(patch));
        wait_while(&self.saves_held);
        self.refusal()?;
        let mut settings = lock(&self.settings);
        let next = scribe_core::settings_store::merge_patch(&settings, &patch.to_map())?;
        next.validate().map_err(CommandError::invalid_settings)?;
        *settings = next;
        Ok(LocalAiSettings::from_settings(&settings))
    }

    fn status(&self, endpoint: &str) -> Probe {
        self.record(format!("status {}", redact_address(endpoint)));
        self.wait_while_held();
        let endpoint = endpoint.trim().trim_end_matches('/').to_string();
        let down = |error: String| Probe {
            reachable: false,
            endpoint: endpoint.clone(),
            models: Vec::new(),
            error: Some(error),
        };
        if endpoint.is_empty() {
            return down("No server endpoint is set.".into());
        }
        match *lock(&self.server) {
            Server::Models => Probe {
                reachable: true,
                endpoint: endpoint.clone(),
                models: MODELS.iter().map(|m| m.to_string()).collect(),
                error: None,
            },
            Server::NoModels => Probe {
                reachable: true,
                endpoint: endpoint.clone(),
                models: Vec::new(),
                error: None,
            },
            // The engine's words (`note_analysis::check_status`).
            Server::Down => down(format!(
                "Could not reach a local LLM server at {endpoint}. Is it running?"
            )),
            Server::Nonsense => down(format!(
                "The server at {endpoint} did not return an OpenAI-compatible model list."
            )),
        }
    }

    fn transform(&self, instruction: &str) -> Result<String, CommandError> {
        // The stored address it would send to, as the engine reads it at
        // this moment.
        let address = redact_address(&lock(&self.settings).notes_analysis_endpoint);
        self.record(format!(
            "transform ({} characters) at {address}",
            instruction.chars().count()
        ));
        // As the engine's: nothing is sent while Local AI is off
        // (`selection_transform::ensure_enabled`).
        scribe_core::selection_transform::ensure_enabled(&lock(&self.settings))?;
        self.wait_while_held();
        match lock(&self.transform_fails).take() {
            Some(message) => Err(CommandError::new("selection_transform_failed", message)),
            None => Ok(TRANSFORMED.into()),
        }
    }
}
