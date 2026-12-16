//! A fixture engine for the About page's proofs and tests: a fixed version,
//! a changelog, a diagnostics report that reads nothing real, and a
//! clipboard and a browser that only take notes. A proof run
//! (`--frame-proof`) gets it instead of the real engine, on the frozen
//! changelog and today's fixture version, as the capture of today's app
//! shows them (`mock-ipc.js` answers "0.8.0"); every command it hears is
//! written, one per line, to its journal (`about-calls.txt` in the data
//! folder), so a proof can tell that a button reached the engine. The tests
//! and golden pictures give it [`CHANGELOG`] instead, which no release
//! changes.

use std::io::Write as _;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use scribe_core::error::CommandError;

use super::engine::{AboutEngine, BUNDLED_CHANGELOG};

/// The version today's app reports in the comparison (`mock-ipc.js`).
pub const VERSION: &str = "0.8.0";

/// What the fixture's diagnostics report says.
pub const REPORT: &str = "Scribe diagnostics\nApp: Scribe 0.8.0 (fixture)\n";

/// The changelog the About proofs and their comparison with today's app
/// are drawn on: the repository's CHANGELOG.md as 0.20.0 shipped it
/// (`native/tests/about-data/changelog-0.20.0.md`, its newest release
/// 0.20.0), so a release's notes change neither the proofs' memory nor
/// their pictures. The app itself keeps bundling the real one
/// ([`BUNDLED_CHANGELOG`]); `tests/about.rs` checks that it still parses
/// and its newest release shows.
pub const FROZEN_CHANGELOG: &str = include_str!("../../../tests/about-data/changelog-0.20.0.md");

/// An invented changelog in the bundled one's shape: four releases, the
/// running one (0.8.0) among them, with headings, a paragraph, bullets and
/// a wrapped bullet, inline marks and a link.
pub const CHANGELOG: &str = "# Changelog

## 0.9.0 - 2026-11-20

Dictating into a terminal keeps the cursor where it was. The items under New are small.

### New

- A **Copy** button on every entry of History
- Release notes in About show `code` and [links](https://github.com/n8watkins/scribe/pull/1)

### Fixed

- The pill no longer flickers when a dictation starts over a window that is being resized, which some drawing programs do on every frame.

## 0.8.1 - 2026-11-12

### Fixed

- Paste last works again after the computer wakes from sleep

## 0.8.0 - 2026-11-03

### New

- Quick notes: hold the toggle key and tap Q
- Searchable history by text and date

## 0.7.0 - 2026-10-21

The first version with the floating pill.
";

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct FixtureAbout {
    version: String,
    changelog: String,
    /// The next command fails with this message (a proof of the error
    /// line).
    fail_next: Mutex<Option<String>>,
    calls: Mutex<Vec<String>>,
    /// What the clipboard was given last.
    clipboard: Mutex<Option<String>>,
    journal: Option<PathBuf>,
}

impl FixtureAbout {
    /// A proof run's: today's fixture version and the frozen changelog
    /// ([`FROZEN_CHANGELOG`]), which today's app is built with for the
    /// comparison too.
    pub fn new(journal: Option<PathBuf>) -> Self {
        Self::with(VERSION, FROZEN_CHANGELOG, journal)
    }

    /// The changelog the app really bundles ([`BUNDLED_CHANGELOG`]): the
    /// test that a release's changelog still parses and shows.
    pub fn bundled() -> Self {
        Self::with(VERSION, BUNDLED_CHANGELOG, None)
    }

    /// The tests' and the golden pictures': [`CHANGELOG`], which no release
    /// changes.
    pub fn invented() -> Self {
        Self::with(VERSION, CHANGELOG, None)
    }

    pub fn with(version: &str, changelog: &str, journal: Option<PathBuf>) -> Self {
        Self {
            version: version.to_string(),
            changelog: changelog.to_string(),
            fail_next: Mutex::new(None),
            calls: Mutex::new(Vec::new()),
            clipboard: Mutex::new(None),
            journal,
        }
    }

    /// The next command fails with `message`.
    pub fn fail_next(&self, message: &str) {
        *lock(&self.fail_next) = Some(message.to_string());
    }

    pub fn calls(&self) -> Vec<String> {
        lock(&self.calls).clone()
    }

    /// What was last copied.
    pub fn clipboard(&self) -> Option<String> {
        lock(&self.clipboard).clone()
    }

    fn record(&self, call: String) -> Result<(), CommandError> {
        log::info!("Fixture About engine: {call}");
        // The list's lock is held across the journal's write, and the line
        // goes in one `write_all`, so two threads' calls (the page's job
        // thread and a clipboard thread) never interleave in the file.
        let mut calls = lock(&self.calls);
        if let Some(path) = &self.journal {
            let line = format!("{call}\n");
            let written = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .and_then(|mut file| file.write_all(line.as_bytes()));
            if let Err(error) = written {
                log::warn!(
                    "The fixture About engine could not write {}: {error}",
                    path.display()
                );
            }
        }
        calls.push(call);
        drop(calls);
        match lock(&self.fail_next).take() {
            Some(message) => Err(CommandError::new("fixture_failure", message)),
            None => Ok(()),
        }
    }
}

impl AboutEngine for FixtureAbout {
    fn version(&self) -> String {
        let _ = self.record("version".into());
        self.version.clone()
    }

    fn changelog(&self) -> String {
        let _ = self.record("changelog".into());
        self.changelog.clone()
    }

    fn diagnostics(&self) -> Result<String, CommandError> {
        self.record("diagnostics".into())?;
        Ok(REPORT.to_string())
    }

    fn copy_text(&self, text: &str) -> Result<(), CommandError> {
        // The first line and the last, which say whose report it is and
        // what the shell added.
        let first = text.lines().next().unwrap_or_default();
        let last = text.lines().last().unwrap_or_default();
        self.record(format!("copy {first} | {last}"))?;
        *lock(&self.clipboard) = Some(text.to_string());
        Ok(())
    }

    fn open_url(&self, url: &str) -> Result<(), CommandError> {
        self.record(format!("open {url}"))
    }
}
