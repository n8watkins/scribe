//! The About page's real engine (`CoreAbout`) on the real engine started
//! headless in a temporary folder, as `main` starts it: the page opens on
//! the running version and the changelog bundled with this build, the
//! diagnostics report is the engine's own (naming this copy and its
//! version), and a link that is not one of Scribe's pages on GitHub is
//! refused before anything opens. Each call runs on a thread of its own
//! with a deadline, so a lock taken twice would fail here rather than
//! hang. The clipboard and the browser are left to the Windows proof
//! (`native/scripts/about.ps1`): a test must not write the machine's
//! clipboard or open its browser.

use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use scribe_core::host::Flavor;
use scribe_native::{
    data_folder::Folders,
    engine,
    host::{NativeHost, NoWindow},
    pages::about::{
        AboutController,
        engine::{AboutEngine, BUNDLED_CHANGELOG, CoreAbout},
        model::Tab,
    },
    shutdown::EngineShutdown,
    state::ShellState,
};

/// `call` on a thread of its own, within twenty seconds.
fn within<R: Send + 'static>(what: &str, call: impl FnOnce() -> R + Send + 'static) -> R {
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = send.send(call());
    });
    receive
        .recv_timeout(Duration::from_secs(20))
        .unwrap_or_else(|_| panic!("{what} answered in time"))
}

/// Waits for `done`, with a deadline.
fn wait_for(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn the_page_reads_the_version_releases_and_report_from_the_real_engine() {
    let dir = tempfile::tempdir().unwrap();
    let host = Arc::new(
        NativeHost::new(
            Folders::under(dir.path()).paths(),
            Flavor::Dev,
            Arc::new(ShellState::new()),
            Box::new(NoWindow),
            false,
        )
        .unwrap(),
    );
    let core = engine::start(host).expect("the engine starts");
    let engine = Arc::new(CoreAbout(core.clone()));

    // The version is the host's own, and the page shows it with every
    // release of the bundled changelog.
    let version = within("the version", {
        let engine = engine.clone();
        move || engine.version()
    });
    assert_eq!(version, core.host().app_version());
    assert!(!version.is_empty());
    let changelog = within("the changelog", {
        let engine = engine.clone();
        move || engine.changelog()
    });
    assert_eq!(changelog, BUNDLED_CHANGELOG);
    let releases = BUNDLED_CHANGELOG
        .lines()
        .filter(|line| line.starts_with("## "))
        .count();
    assert!(releases > 0, "the bundled changelog has releases");

    let page = AboutController::new(engine.clone());
    page.set_tab(Tab::Releases);
    page.start();
    wait_for("the page to read the engine", || {
        let model = page.model();
        model.version.is_some() && !model.releases.is_empty()
    });
    let model = page.model();
    assert_eq!(model.version.as_deref(), Some(version.as_str()));
    assert_eq!(model.releases.len(), releases);
    assert_eq!(
        model.releases.iter().filter(|r| model.installed(r)).count(),
        usize::from(model.releases.iter().any(|r| r.version == version)),
        "only the running version is marked installed"
    );

    // The report is the engine's: it names this copy and its version.
    let report = within("the diagnostics", {
        let engine = engine.clone();
        move || engine.diagnostics()
    })
    .expect("the engine collects its report");
    assert!(report.contains(&version), "{report}");

    // A link that is not one of Scribe's own pages is refused, and nothing
    // opens.
    let refused = within("a foreign link", {
        let engine = engine.clone();
        move || engine.open_url("https://example.com/releases")
    })
    .expect_err("a foreign link is refused");
    assert_eq!(refused.code, "invalid_url");

    drop(page);
    drop(engine);
    let shutdown = EngineShutdown::new(move || core.shutdown());
    let _ = shutdown.run("test");
}
