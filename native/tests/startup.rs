//! The shell's start-up, headless: the real engine is built on the native
//! host in a temporary data folder, exactly as `main` builds it, with no
//! window, no microphone and no model download.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use scribe_core::{
    app_state::{AppStateSnapshot, AppStatus},
    events::CoreEvent,
    host::{Flavor, Host},
};
use scribe_native::{
    data_folder::Folders,
    engine,
    host::{APP_VERSION, NativeHost, NoWindow},
    shutdown::{EngineShutdown, Outcome},
    state::ShellState,
};

fn host_in(root: &Path, flavor: Flavor) -> Arc<NativeHost> {
    Arc::new(
        NativeHost::new(
            Folders::under(root).paths(),
            flavor,
            Arc::new(ShellState::new()),
            Box::new(NoWindow),
            false,
        )
        .expect("the host starts"),
    )
}

/// Every file under `root`, relative to it, with `/` between the parts.
fn files_under(root: &Path) -> Vec<String> {
    fn walk(dir: &Path, root: &Path, found: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, root, found);
            } else {
                let relative = path.strip_prefix(root).unwrap();
                found.push(relative.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    let mut found = Vec::new();
    walk(root, root, &mut found);
    found.sort();
    found
}

fn wait_for(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn the_engine_starts_and_stops_under_the_native_host() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let host = host_in(root, Flavor::Dev);

    let core = engine::start(host.clone()).expect("the engine starts");

    // The engine runs under this host, with this shell's version and folders.
    assert_eq!(core.flavor(), Flavor::Dev);
    assert_eq!(core.host().app_version(), APP_VERSION);
    assert_eq!(core.paths().data_dir(), root.join("data"));
    assert!(
        host.cell().get().is_some(),
        "the workers can find the engine"
    );

    // What it wrote is where an installed copy keeps it, under the one folder.
    let files = files_under(root);
    for expected in [
        "data/scribe.sqlite3",
        "data/replacements.txt",
        "cache/status.json",
    ] {
        assert!(files.iter().any(|f| f == expected), "{expected}: {files:?}");
    }
    let status: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("cache/status.json")).unwrap())
            .unwrap();
    assert_eq!(status["status"], "Idle");
    assert_eq!(status["appVersion"], APP_VERSION);
    // The dictation-state discovery file is in this copy's own home folder,
    // under its flavor's name; it is best-effort, so only checked when the
    // server could start.
    let control = root.join("home/.scribe/control.dev.json");
    assert_eq!(core.dictation_server().is_some(), control.exists());

    // A first run of the Dev flavor: seeded, and never started at sign-in.
    let settings = core.backend().db().unwrap().get_settings().unwrap();
    assert!(settings.dev_hotkeys_seeded);
    assert!(!settings.launch_at_startup);

    // The window's state is live: the speech engine published its status at
    // start-up, and an engine event changes what is shown.
    let view = host.state().view();
    assert_eq!(view.status, "Idle");
    assert_eq!(view.last_transcript, "");
    wait_for("the speech engine's line", || {
        !host.state().view().engine.is_empty()
    });
    core.emit(CoreEvent::AppState(AppStateSnapshot {
        status: AppStatus::Recording,
        error: None,
        updated_at: Default::default(),
    }));
    assert_eq!(host.state().view().status, "Recording");

    // Before the switch the engine is handed no hotkey and no sign-in entry.
    assert!(!host.hotkeys_enabled());
    assert_eq!(host.launch_at_login(), Ok(false));
    assert_eq!(host.exit_code(), None, "nothing asked the shell to exit");

    // The shell's exit path: the engine stops in time, and takes its
    // discovery file with it.
    let shutdown = EngineShutdown::new({
        let core = core.clone();
        move || core.shutdown()
    });
    assert_eq!(shutdown.run("test"), Outcome::Finished);
    assert!(!control.exists(), "the discovery file is removed at exit");
    let status: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("cache/status.json")).unwrap())
            .unwrap();
    assert_eq!(status["status"], "Idle");
}

#[test]
fn a_second_start_in_the_same_folder_finds_what_the_first_left() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    {
        let host = host_in(root, Flavor::Stable);
        let core = engine::start(host).expect("the engine starts");
        let mut settings = core.backend().db().unwrap().get_settings().unwrap();
        // Stable is not seeded with the Dev hotkeys.
        assert!(!settings.dev_hotkeys_seeded);
        settings.minimize_to_tray = !settings.minimize_to_tray;
        core.backend()
            .db()
            .unwrap()
            .save_settings(&settings)
            .unwrap();
        core.shutdown();
    }
    let host = host_in(root, Flavor::Stable);
    let before = scribe_core::settings::AppSettings::default().minimize_to_tray;
    let core = engine::start(host).expect("the engine starts again");
    let settings = core.backend().db().unwrap().get_settings().unwrap();
    assert_eq!(settings.minimize_to_tray, !before);
    core.shutdown();
}
