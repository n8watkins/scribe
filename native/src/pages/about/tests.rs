use std::sync::Arc;
use std::time::Duration;

use scribe_core::error::CommandError;

use super::AboutController;
use super::engine::BUNDLED_CHANGELOG;
use super::fixtures::{self, FixtureAbout};
use super::model::{
    AboutModel, CopyState, RELEASES_URL, Tab, diagnostics_text, release_date, release_history,
};

#[test]
fn the_changelog_is_read_as_today_reads_it() {
    let releases = release_history(fixtures::CHANGELOG);
    let versions: Vec<&str> = releases.iter().map(|r| r.version.as_str()).collect();
    assert_eq!(versions, ["0.9.0", "0.8.1", "0.8.0", "0.7.0"]);
    assert_eq!(releases[0].date.as_deref(), Some("2026-11-20"));
    assert!(releases[0].notes.starts_with("Dictating into a terminal"));
    assert!(releases[0].notes.ends_with("on every frame."));
    assert_eq!(
        releases[3].notes,
        "The first version with the floating pill."
    );

    // `releaseHistory`'s rules: a `v`, a pre-release, no date, other
    // dashes; a section with no notes is left out; `## [Unreleased]` ends
    // the one before it and is no release; `###` stays in the notes.
    let markdown = "## [Unreleased]\n\n- not yet\n\n## v1.2.3-rc.1 \u{2014} 2026-01-02\n\n### New\n\n- one\n\n## 1.2.2\n\n## 1.2.1\n\ntext\n## 1.2\n\nnot a release\n## 1.2.0 - 2026-13-45\n\nodd date\n";
    let releases = release_history(markdown);
    let got: Vec<(&str, Option<&str>, &str)> = releases
        .iter()
        .map(|r| (r.version.as_str(), r.date.as_deref(), r.notes.as_str()))
        .collect();
    assert_eq!(
        got,
        [
            ("1.2.3-rc.1", Some("2026-01-02"), "### New\n\n- one"),
            ("1.2.1", None, "text"),
            ("1.2.0", Some("2026-13-45"), "odd date"),
        ]
    );

    // The bundled changelog has releases, newest first, dated but for the
    // first ("## 0.3.0 - baseline", with a dash of its own).
    let bundled = release_history(BUNDLED_CHANGELOG);
    assert!(bundled.len() > 10);
    let undated: Vec<&str> = bundled
        .iter()
        .filter(|r| r.date.is_none())
        .map(|r| r.version.as_str())
        .collect();
    assert!(undated.len() <= 1, "{undated:?}");
}

#[test]
fn dates_are_in_the_medium_form() {
    assert_eq!(release_date("2026-11-09"), "Nov 9, 2026");
    assert_eq!(release_date("2026-12-08"), "Dec 8, 2026");
    assert_eq!(release_date("2027-01-31"), "Jan 31, 2027");
    // Not a date: as it is, as today's.
    assert_eq!(release_date("2026-13-45"), "2026-13-45");
}

#[test]
fn tabs_have_todays_ids_in_the_pages_order() {
    // The page's tab bar (`ui/pages/about.slint`) has them in this order;
    // the window test checks the names a screen reader reads there.
    let ids: Vec<&str> = Tab::ALL.iter().map(|t| t.id()).collect();
    assert_eq!(ids, ["app-details", "release-notes", "features", "setup"]);
    for tab in Tab::ALL {
        assert_eq!(Tab::from_index(tab.index()), Some(tab));
        assert_eq!(Tab::from_name(tab.id()), Some(tab));
    }
    assert_eq!(Tab::from_name("Setup"), None);
    assert_eq!(Tab::default(), Tab::Details);
}

#[test]
fn copy_diagnostics_goes_copying_copied_and_back() {
    let mut model = AboutModel::default();
    let round = model.begin_copy().expect("a copy");
    assert_eq!(model.copy, CopyState::Copying);
    // Pressed again while it copies: nothing (the button is off).
    assert!(model.begin_copy().is_none());
    model.copied(round, Ok(()));
    assert_eq!(model.copy, CopyState::Copied);
    // A copy pressed while "Copied" shows starts over; the earlier copy's
    // 2.5 s do not end it.
    let again = model.begin_copy().unwrap();
    model.copied(again, Ok(()));
    model.copied_shown(round);
    assert_eq!(model.copy, CopyState::Copied);
    model.copied_shown(again);
    assert_eq!(model.copy, CopyState::Idle);
}

#[test]
fn a_failed_copy_says_why_until_the_next_one() {
    let mut model = AboutModel::default();
    let round = model.begin_copy().unwrap();
    model.copied(
        round,
        Err(CommandError::new(
            "clipboard_write_failed",
            "Could not write the clipboard.",
        )),
    );
    assert_eq!(model.copy, CopyState::Idle);
    assert_eq!(
        model.error.as_deref(),
        Some("Could not write the clipboard.")
    );
    model.begin_copy().unwrap();
    assert!(model.error.is_none());
    // A message-less error says its code, as `commandErrorMessage`.
    let round = model.copy_round;
    model.copied(round, Err(CommandError::new("db_locked", "")));
    assert_eq!(model.error.as_deref(), Some("db_locked"));
    // A code today maps shows its friendly text, not the engine's words.
    model.begin_copy().unwrap();
    let round = model.copy_round;
    model.copied(
        round,
        Err(CommandError::new("app_database_error", "disk I/O error")),
    );
    assert_eq!(
        model.error.as_deref(),
        crate::friendly_error::friendly_text("app_database_error")
    );
    assert_ne!(model.error.as_deref(), Some("disk I/O error"));
}

#[test]
fn the_report_ends_with_the_window_line() {
    assert_eq!(
        diagnostics_text("Scribe diagnostics\nApp: x\n\n"),
        "Scribe diagnostics\nApp: x\nWindow: native (Slint)\n"
    );
}

#[test]
fn the_installed_release_is_the_running_version() {
    let mut model = AboutModel::default();
    assert_eq!(model.version_text(), "...");
    model.loaded("0.8.0".into(), fixtures::CHANGELOG);
    assert_eq!(model.version_text(), "0.8.0");
    let installed: Vec<&str> = model
        .releases
        .iter()
        .filter(|r| model.installed(r))
        .map(|r| r.version.as_str())
        .collect();
    assert_eq!(installed, ["0.8.0"]);
    assert_eq!(model.releases_round, 1);
}

/// An engine whose first answer waits, so later jobs are still queued when
/// the page goes.
struct Slow(
    FixtureAbout,
    std::sync::Mutex<Option<std::sync::mpsc::Receiver<()>>>,
);

impl super::engine::AboutEngine for Slow {
    fn version(&self) -> String {
        if let Some(gate) = self.1.lock().unwrap().take() {
            let _ = gate.recv_timeout(Duration::from_secs(10));
        }
        self.0.version()
    }
    fn changelog(&self) -> String {
        self.0.changelog()
    }
    fn diagnostics(&self) -> Result<String, CommandError> {
        self.0.diagnostics()
    }
    fn copy_text(&self, text: &str) -> Result<(), CommandError> {
        self.0.copy_text(text)
    }
    fn open_url(&self, url: &str) -> Result<(), CommandError> {
        self.0.open_url(url)
    }
}

#[test]
fn what_was_asked_still_happens_when_the_page_closes_first() {
    let (open_gate, gate) = std::sync::mpsc::channel();
    let engine = Arc::new(Slow(
        FixtureAbout::invented(),
        std::sync::Mutex::new(Some(gate)),
    ));
    let page = AboutController::new(engine.clone());
    // The start waits in the engine; the copy and the link queue behind it.
    page.start();
    page.copy_diagnostics();
    page.open_releases();
    page.open_slint();
    drop(page);
    open_gate.send(()).unwrap();
    let wanted = [
        "copy Scribe diagnostics | Window: native (Slint)".to_string(),
        format!("open {RELEASES_URL}"),
        "open https://slint.dev".to_string(),
    ];
    for _ in 0..200 {
        if wanted.iter().all(|c| engine.0.calls().contains(c)) {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let calls = engine.0.calls();
    for call in &wanted {
        assert!(calls.contains(call), "{call} in {calls:?}");
    }
}

/// The fixture engine with a clipboard another program holds until the gate
/// opens.
struct HeldClipboard(
    FixtureAbout,
    std::sync::Mutex<Option<std::sync::mpsc::Receiver<()>>>,
);

impl super::engine::AboutEngine for HeldClipboard {
    fn version(&self) -> String {
        self.0.version()
    }
    fn changelog(&self) -> String {
        self.0.changelog()
    }
    fn diagnostics(&self) -> Result<String, CommandError> {
        self.0.diagnostics()
    }
    fn copy_text(&self, text: &str) -> Result<(), CommandError> {
        let gate = self.1.lock().unwrap().take();
        if let Some(gate) = gate {
            let _ = gate.recv_timeout(Duration::from_secs(10));
        }
        self.0.copy_text(text)
    }
    fn open_url(&self, url: &str) -> Result<(), CommandError> {
        self.0.open_url(url)
    }
}

#[test]
fn a_held_clipboard_does_not_hold_up_the_page() {
    let (release, gate) = std::sync::mpsc::channel();
    let engine = Arc::new(HeldClipboard(
        FixtureAbout::invented(),
        std::sync::Mutex::new(Some(gate)),
    ));
    // "Copied" outlasts the test, however busy the machine is.
    let page = AboutController::with(engine.clone(), Duration::from_secs(60));
    page.copy_diagnostics();
    page.open_releases();
    // The link opens while the copy still waits for the clipboard.
    let opened = format!("open {RELEASES_URL}");
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !engine.0.calls().contains(&opened) && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(engine.0.calls().contains(&opened), "{:?}", engine.0.calls());
    assert_eq!(page.model().copy, CopyState::Copying);
    release.send(()).unwrap();
    page.wait_idle();
    assert_eq!(page.model().copy, CopyState::Copied);
}

/// The fixture engine whose next diagnostics read and next clipboard write
/// panic, as an engine bug would.
struct Panicky {
    fixture: FixtureAbout,
    diagnostics: std::sync::atomic::AtomicBool,
    copy: std::sync::atomic::AtomicBool,
}

impl super::engine::AboutEngine for Panicky {
    fn version(&self) -> String {
        self.fixture.version()
    }
    fn changelog(&self) -> String {
        self.fixture.changelog()
    }
    fn diagnostics(&self) -> Result<String, CommandError> {
        if self
            .diagnostics
            .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            panic!("an engine bug in diagnostics");
        }
        self.fixture.diagnostics()
    }
    fn copy_text(&self, text: &str) -> Result<(), CommandError> {
        if self.copy.swap(false, std::sync::atomic::Ordering::SeqCst) {
            panic!("an engine bug in the clipboard");
        }
        self.fixture.copy_text(text)
    }
    fn open_url(&self, url: &str) -> Result<(), CommandError> {
        self.fixture.open_url(url)
    }
}

#[test]
fn a_panicking_engine_call_fails_that_copy_and_the_page_goes_on() {
    let engine = Arc::new(Panicky {
        fixture: FixtureAbout::invented(),
        diagnostics: true.into(),
        copy: false.into(),
    });
    // "Copied" outlasts the test, however busy the machine is.
    let page = AboutController::with(engine.clone(), Duration::from_secs(60));
    // The report's read panics on the page's job thread: the copy fails
    // with a reason, and the thread still runs the next job.
    page.copy_diagnostics();
    page.open_releases();
    page.wait_idle();
    assert_eq!(page.model().copy, CopyState::Idle);
    assert_eq!(
        page.model().error.as_deref(),
        Some("Could not collect the diagnostics.")
    );
    let opened = format!("open {RELEASES_URL}");
    assert_eq!(
        engine
            .fixture
            .calls()
            .iter()
            .filter(|c| **c == opened)
            .count(),
        1,
        "{:?}",
        engine.fixture.calls()
    );

    // The clipboard write panics on its own thread: the same.
    engine.copy.store(true, std::sync::atomic::Ordering::SeqCst);
    page.copy_diagnostics();
    page.wait_idle();
    assert_eq!(page.model().copy, CopyState::Idle);
    assert_eq!(
        page.model().error.as_deref(),
        Some("Could not write the clipboard.")
    );

    // And the next copy works.
    page.copy_diagnostics();
    page.wait_idle();
    assert_eq!(page.model().copy, CopyState::Copied);
    assert!(page.model().error.is_none());
}

#[test]
fn the_controller_reads_copies_and_opens_through_the_engine() {
    let engine = Arc::new(FixtureAbout::invented());
    let page = AboutController::with(engine.clone(), Duration::from_millis(20));
    page.start();
    page.wait_idle();
    assert_eq!(page.model().version.as_deref(), Some(fixtures::VERSION));
    // App details shows no notes: the changelog waits for Release notes,
    // is read once, and keeps its round when the tab comes back.
    assert!(page.model().releases.is_empty());
    assert!(!engine.calls().contains(&"changelog".to_string()));
    page.set_tab(Tab::Releases);
    page.wait_idle();
    assert_eq!(page.model().releases.len(), 4);
    let round = page.model().releases_round;
    page.set_tab(Tab::Details);
    page.set_tab(Tab::Releases);
    page.wait_idle();
    assert_eq!(page.model().releases_round, round);
    let reads = engine.calls().iter().filter(|c| *c == "changelog").count();
    assert_eq!(reads, 1);

    // What the button shows, change by change. The page tells of "Copied"
    // before its time starts to run, so a busy machine cannot miss it.
    let shown = Arc::new(std::sync::Mutex::new(Vec::new()));
    let (states, at) = (shown.clone(), page.downgrade());
    page.on_change(move || {
        if let Some(page) = at.upgrade() {
            states.lock().unwrap().push(page.model().copy);
        }
    });
    page.copy_diagnostics();
    page.wait_idle();
    assert_eq!(
        engine.clipboard().as_deref(),
        Some(diagnostics_text(fixtures::REPORT).as_str())
    );
    assert!(
        engine
            .calls()
            .contains(&"copy Scribe diagnostics | Window: native (Slint)".to_string()),
        "{:?}",
        engine.calls()
    );
    // "Copied" goes after its time; a busy machine gets ten seconds.
    for _ in 0..500 {
        if shown.lock().unwrap().len() >= 3 {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        *shown.lock().unwrap(),
        [CopyState::Copying, CopyState::Copied, CopyState::Idle]
    );

    engine.fail_next("The log could not be read.");
    page.copy_diagnostics();
    page.wait_idle();
    assert_eq!(page.model().copy, CopyState::Idle);
    assert_eq!(
        page.model().error.as_deref(),
        Some("The log could not be read.")
    );

    page.open_releases();
    page.wait_idle();
    assert!(engine.calls().contains(&format!("open {RELEASES_URL}")));
    assert_eq!(RELEASES_URL, "https://github.com/n8watkins/scribe/releases");

    page.set_tab(Tab::Setup);
    assert_eq!(page.model().tab, Tab::Setup);
}
