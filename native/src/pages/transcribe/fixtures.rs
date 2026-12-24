//! A fixture engine for the Transcribe a file page's proofs and tests: no
//! file is read, no speech engine runs, nothing is written and the
//! clipboard is not touched. A proof run (`--frame-proof`) gets it instead
//! of the real engine; every command it hears is written, one per line, to
//! its journal (`transcribe-calls.txt` in the data folder), so a proof can
//! tell that a control reached the engine. The journal never holds a path
//! or a text: only the command, whether the path is the fixture's own
//! ([`PATH`]) or another, and how many characters a text has. Its answers
//! are invented: the text below, "Done in 3.2 s", and `<path>.txt` for a
//! save.
//!
//! A transcription or a save can be held (`hold`) until it is let go
//! (`release`), so a proof and a test can see the page while one runs,
//! leave the page and come back to it.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use scribe_core::error::CommandError;

use super::engine::{FileText, TranscribeEngine};

/// The invented transcript every fixture transcription gives.
pub const TEXT: &str = "Thanks everyone for joining. First item: the kite festival moves to Saturday, so we need the banners printed by Thursday. Second item: Priya will bring the spare string and the repair kit. Last item: the picnic tables are booked from ten until two, and the park asks us to leave the lawn as we found it.";
/// The invented path the proofs and pictures type.
pub const PATH: &str = r"C:\Users\you\Videos\meeting.mp4";
/// How long the invented transcription took.
pub const LATENCY_MS: u32 = 3200;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct FixtureTranscribe {
    /// The next command fails with this code and message.
    fail_next: Mutex<Option<(String, String)>>,
    /// Transcriptions and saves wait while this is set.
    held: Mutex<bool>,
    let_go: Condvar,
    /// What Browse answers: a file, or `None` for Cancel.
    pick: Mutex<Option<PathBuf>>,
    calls: Mutex<Vec<String>>,
    journal: Option<PathBuf>,
}

impl FixtureTranscribe {
    pub fn new(journal: Option<PathBuf>) -> Self {
        Self {
            fail_next: Mutex::new(None),
            held: Mutex::new(false),
            let_go: Condvar::new(),
            pick: Mutex::new(Some(PathBuf::from(PATH))),
            calls: Mutex::new(Vec::new()),
            journal,
        }
    }

    /// The next command fails with `code` and `message`.
    pub fn fail_next(&self, code: &str, message: &str) {
        *lock(&self.fail_next) = Some((code.to_string(), message.to_string()));
    }

    /// Browse answers `file` from now on (`None`: closed with no file). At
    /// first it answers [`PATH`].
    pub fn pick(&self, file: Option<&Path>) {
        *lock(&self.pick) = file.map(Path::to_path_buf);
    }

    /// Transcriptions, saves and Browse wait from now on, until
    /// [`Self::release`].
    pub fn hold(&self) {
        *lock(&self.held) = true;
    }

    /// Lets every waiting transcription finish.
    pub fn release(&self) {
        *lock(&self.held) = false;
        self.let_go.notify_all();
    }

    pub fn calls(&self) -> Vec<String> {
        lock(&self.calls).clone()
    }

    fn record(&self, verb: &str, call: String) -> Result<(), CommandError> {
        // The log names the command only, the journal the command and what
        // kind of path it had: the rule is the same as for the real engine.
        log::info!("Fixture transcribe engine: {verb}");
        // The page's transcribe, copy and save threads call at once: the
        // line and its break go out in one write, under the calls' lock, so
        // two calls never share a line and the journal keeps their order.
        let mut calls = lock(&self.calls);
        if let Some(path) = &self.journal {
            let line = format!("{call}\n");
            let written = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .and_then(|mut file| file.write_all(line.as_bytes()));
            if let Err(error) = written {
                log::warn!("The fixture transcribe engine could not write its journal: {error}");
            }
        }
        calls.push(call);
        Ok(())
    }

    fn wait_while_held(&self) {
        let mut held = lock(&self.held);
        while *held {
            held = self
                .let_go
                .wait_timeout(held, Duration::from_secs(1))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    fn failure(&self) -> Result<(), CommandError> {
        match lock(&self.fail_next).take() {
            Some((code, message)) => Err(CommandError::new(code, message)),
            None => Ok(()),
        }
    }
}

/// Which path a command had, for the journal: the fixture's own or
/// another, never the path itself.
fn which(path: &str) -> &'static str {
    if path.trim() == PATH {
        "fixture path"
    } else {
        "other path"
    }
}

impl TranscribeEngine for FixtureTranscribe {
    fn transcribe(&self, path: &str) -> Result<FileText, CommandError> {
        self.record("transcribe", format!("transcribe {}", which(path)))?;
        self.wait_while_held();
        self.failure()?;
        Ok(FileText {
            text: TEXT.to_string(),
            latency_ms: LATENCY_MS,
        })
    }

    fn save_text(&self, path: &str, text: &str) -> Result<String, CommandError> {
        self.record(
            "save",
            format!("save {}, {} characters", which(path), text.chars().count()),
        )?;
        self.wait_while_held();
        self.failure()?;
        Ok(format!("{}.txt", path.trim()))
    }

    fn copy_text(&self, text: &str) -> Result<(), CommandError> {
        self.record("copy", format!("copy {} characters", text.chars().count()))?;
        self.failure()
    }

    /// No dialog opens. The journal says whether Browse was given a folder
    /// to start in, never which.
    fn pick_file(
        &self,
        _parent: Option<isize>,
        folder: Option<&Path>,
    ) -> Result<Option<PathBuf>, CommandError> {
        let from = match folder {
            Some(_) => "the last folder",
            None => "no folder",
        };
        self.record("browse", format!("browse from {from}"))?;
        self.wait_while_held();
        self.failure()?;
        Ok(lock(&self.pick).clone())
    }
}
