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

    // All-day listening is not set up: `main` starts it all the same, and
    // nothing of it is on.
    assert!(!settings.listening_set_up);
    core.listening().start(&core);
    core.listening().toggle();
    assert!(core.listening().status().is_none());
    assert!(host.state().view().listening.is_none());
    assert!(!root.join("cache/ambient").exists());
    // Hotkeys lists its two actions, with the keys Windows let Scribe pick,
    // which stay free for other apps.
    let keys = &settings.hotkeys;
    let given = |key: &str| cfg!(windows).then(|| key.to_string());
    assert_eq!(keys.toggle_listening, given("Ctrl+Alt+Shift+L"));
    assert_eq!(keys.delete_last_minutes, given("Ctrl+Alt+Shift+Backspace"));
    let listed = scribe_core::hotkeys::saved_status(&core).unwrap().bindings;
    assert_eq!(listed.len(), 10);
    let of_listening: Vec<_> = listed
        .iter()
        .filter(|row| row.action.is_for_listening())
        .collect();
    assert_eq!(of_listening.len(), 2);
    for row in of_listening {
        assert!(!row.registered && row.error.is_none(), "{row:?}");
        let why = row.disabled_reason.as_deref();
        assert_eq!(why, Some(scribe_core::hotkeys::LISTENING_NOT_SET_UP));
    }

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

/// The version whose "What's new" line the window shows, asked as it asks:
/// after the engine started.
fn whats_new(root: &Path) -> Option<String> {
    let core = engine::start(host_in(root, Flavor::Stable)).expect("the engine starts");
    let pending = scribe_core::release_notes::pending_version(&core).unwrap();
    core.shutdown();
    pending
}

/// Someone who has never used Scribe is not told what changed in it, on
/// the first start or a later one. (The engine reads the settings as it
/// starts, which saves the defaults: that used to make every install look
/// like an older one.)
#[test]
fn a_new_install_is_not_shown_whats_new() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(whats_new(dir.path()), None);
    assert_eq!(whats_new(dir.path()), None);
}

/// An upgrade still shows it: from a version whose line was closed, and
/// from one that never recorded any (its line was never closed, or it is
/// older than the line).
#[test]
fn an_upgrade_is_shown_whats_new() {
    for closed in [Some("0.20.0"), None] {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        {
            let db = scribe_core::db::Database::open(data.join("scribe.sqlite3")).unwrap();
            db.save_settings(&scribe_core::settings::AppSettings::default())
                .unwrap();
            if let Some(version) = closed {
                db.set_whats_new_seen_version(version).unwrap();
            }
        }
        for _ in 0..2 {
            assert_eq!(
                whats_new(dir.path()).as_deref(),
                Some(APP_VERSION),
                "closed before: {closed:?}"
            );
        }
    }
}

/// A pre-rebrand Dev folder beside `root`'s data folder (`data/`), made
/// from a database the engine wrote with "Minimize to tray" flipped, plus
/// one clip. Returns the old folder and the flipped setting's value.
fn pre_rebrand_folder_in(root: &Path) -> (std::path::PathBuf, bool) {
    let earlier = tempfile::tempdir().unwrap();
    let flipped = !scribe_core::settings::AppSettings::default().minimize_to_tray;
    {
        let core = engine::start(host_in(earlier.path(), Flavor::Dev)).expect("the engine starts");
        let db = core.backend().db().unwrap();
        let mut settings = db.get_settings().unwrap();
        settings.minimize_to_tray = flipped;
        db.save_settings(&settings).unwrap();
        drop(db);
        core.shutdown();
    }
    let old = root.join("com.natkins.localdictate.dev");
    std::fs::create_dir_all(old.join("clips")).unwrap();
    for suffix in ["", "-wal", "-shm"] {
        let from = earlier.path().join(format!("data/scribe.sqlite3{suffix}"));
        if from.exists() {
            std::fs::copy(&from, old.join(format!("localdictate.sqlite3{suffix}"))).unwrap();
        }
    }
    std::fs::write(old.join("clips/old.wav"), b"clip").unwrap();
    (old, flipped)
}

/// Puts a leftover editor copy where the start-up clean-up clears them, and
/// returns a check that is true once that thread has removed it: the
/// clean-up's last step, so the rebrand repair before it has run too.
fn clean_up_marker(root: &Path) -> impl Fn() -> bool {
    let leftover = root.join("cache/scribe-export/leftover.txt");
    std::fs::create_dir_all(leftover.parent().unwrap()).unwrap();
    std::fs::write(&leftover, b"leftover").unwrap();
    move || !leftover.exists()
}

/// By default (no `--updates`) the pre-rebrand migration does not run: the
/// old folder beside the data folder is neither read nor deleted, and the
/// clean-up thread is never given it. The second start has the migration's
/// "complete" marker, so the clean-up would delete the old folder if it were
/// given it: only the option keeps the folder alive.
#[test]
fn a_pre_rebrand_folder_is_left_alone_by_default() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (old, flipped) = pre_rebrand_folder_in(root);
    let before = files_under(&old);

    // No copy: the migration does not run.
    let cleaned = clean_up_marker(root);
    let core = engine::start_with(host_in(root, Flavor::Dev), engine::StartOptions::default())
        .expect("the engine starts");
    let settings = core.backend().db().unwrap().get_settings().unwrap();
    assert_ne!(settings.minimize_to_tray, flipped, "nothing was carried");
    assert!(!root.join("data/clips/old.wav").exists());
    assert!(!scribe_core::rebrand::migration_complete(
        &root.join("data")
    ));
    wait_for("the start-up clean-up to finish", &cleaned);
    core.shutdown();
    assert_eq!(files_under(&old), before, "the old folder is untouched");

    // No delete: with the migration marked complete, the clean-up would
    // remove the old folder if it were given it. `engine::start` is the same
    // default.
    std::fs::write(
        root.join("data")
            .join(scribe_core::rebrand::MIGRATED_MARKER),
        b"migrated\n",
    )
    .unwrap();
    let cleaned = clean_up_marker(root);
    let core = engine::start(host_in(root, Flavor::Dev)).expect("the engine starts again");
    wait_for("the start-up clean-up to finish", &cleaned);
    core.shutdown();
    assert_eq!(files_under(&old), before, "the old folder is untouched");
}

/// With `--updates` the pre-rebrand migration runs as in the Tauri setup
/// (`scribe_core::rebrand`), looking for the old folder next to this copy's
/// data folder, which is inside the folder the shell was given: the old
/// database, clips and models are carried into this copy's folder, and the
/// clean-up thread then removes the old folder, as the Tauri app's does: a
/// folder inside the one the shell was given (`data_folder` refuses a folder
/// that holds a real pre-rebrand folder).
#[test]
fn with_updates_a_pre_rebrand_folder_beside_the_data_folder_is_carried_forward() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (old, flipped) = pre_rebrand_folder_in(root);

    let options = engine::StartOptions {
        pre_rebrand_migration: true,
        ..engine::StartOptions::default()
    };
    let core = engine::start_with(host_in(root, Flavor::Dev), options).expect("the engine starts");
    let settings = core.backend().db().unwrap().get_settings().unwrap();
    assert_eq!(
        settings.minimize_to_tray, flipped,
        "the old settings came along"
    );
    assert_eq!(
        std::fs::read(root.join("data/clips/old.wav")).unwrap(),
        b"clip"
    );
    assert!(scribe_core::rebrand::migration_complete(&root.join("data")));
    wait_for("the clean-up to remove the old folder", || !old.exists());
    assert!(root.join("data/scribe.sqlite3").exists());
    core.shutdown();
}

/// The installed copy carries a pre-rebrand folder forward with no flag,
/// exactly as the Tauri setup does (`scribe_core::rebrand`, shared): the old
/// database, settings and clips come along, the clean-up then removes the
/// old folder, and it happens once: a later start (here with a stray old
/// folder back, which the clean-up removes, as the Tauri app's does) copies
/// nothing over what the user has since changed. The temporary folder stands
/// in for the installed Scribe's (`Paths::resolve`), whose parent holds the
/// old folder in a real pre-rebrand install.
#[test]
fn the_installed_copy_carries_a_pre_rebrand_folder_forward_once() {
    use scribe_native::{args::Args, this_copy::ThisCopy};

    let started = Args::default();
    assert!(!started.updates);
    let copy = ThisCopy::decide(&started, || true);
    assert_eq!(copy, ThisCopy::Installed);
    let options = copy.start_options(&started);
    assert!(options.pre_rebrand_migration);

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (old, flipped) = pre_rebrand_folder_in(root);
    let core = engine::start_with(host_in(root, Flavor::Dev), options).expect("the engine starts");
    let db = core.backend().db().unwrap();
    let mut settings = db.get_settings().unwrap();
    assert_eq!(
        settings.minimize_to_tray, flipped,
        "the old settings came along"
    );
    assert_eq!(
        std::fs::read(root.join("data/clips/old.wav")).unwrap(),
        b"clip"
    );
    assert!(scribe_core::rebrand::migration_complete(&root.join("data")));
    wait_for("the clean-up to remove the old folder", || !old.exists());
    // The user changes the setting back in the native app.
    settings.minimize_to_tray = !flipped;
    db.save_settings(&settings).unwrap();
    drop(db);
    core.shutdown();

    // A stray old folder again: nothing is copied a second time.
    let (old, _) = pre_rebrand_folder_in(root);
    std::fs::write(old.join("clips/second.wav"), b"again").unwrap();
    let core = engine::start_with(host_in(root, Flavor::Dev), copy.start_options(&started))
        .expect("the engine starts again");
    let settings = core.backend().db().unwrap().get_settings().unwrap();
    assert_eq!(
        settings.minimize_to_tray, !flipped,
        "the user's change is kept"
    );
    assert!(!root.join("data/clips/second.wav").exists());
    wait_for("the clean-up to remove the stray old folder", || {
        !old.exists()
    });
    core.shutdown();
}

/// A start that fails once the engine runs stops the engine itself: the
/// caller gets no `Core` to shut down. Here the stored hotkeys are invalid
/// (two actions on one key), which `hotkeys::setup` refuses before it
/// registers anything, so no key is taken on the computer running the test.
/// The only test of this file with hotkeys on: the hotkey service is one per
/// process.
#[test]
fn a_start_that_fails_after_the_engine_runs_stops_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let control = root.join("home/.scribe/control.json");
    let had_server = {
        let host = host_in(root, Flavor::Stable);
        let core = engine::start(host).expect("the engine starts");
        let had_server = core.dictation_server().is_some();
        assert_eq!(had_server, control.exists());
        let mut settings = core.backend().db().unwrap().get_settings().unwrap();
        settings.hotkeys.toggle_dictation = settings.hotkeys.hold_to_talk.clone();
        core.backend()
            .db()
            .unwrap()
            .save_settings(&settings)
            .unwrap();
        core.shutdown();
        had_server
    };
    assert!(!control.exists());

    let host = Arc::new(
        NativeHost::new(
            Folders::under(root).paths(),
            Flavor::Stable,
            Arc::new(ShellState::new()),
            Box::new(NoWindow),
            true,
        )
        .expect("the host starts with hotkeys"),
    );
    let error = match engine::start(host.clone()) {
        Ok(core) => {
            core.shutdown();
            panic!("the engine started with two actions on one hotkey");
        }
        Err(error) => error.to_string(),
    };
    assert!(error.starts_with("The hotkeys: "), "{error}");
    // The engine was stopped on the way out: its discovery file is gone
    // (it was written, wherever the server could start), the status file
    // says Idle, and nothing holds the engine any more.
    assert!(
        !control.exists(),
        "the discovery file outlived the failed start (server started before: {had_server})"
    );
    let status: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("cache/status.json")).unwrap())
            .unwrap();
    assert_eq!(status["status"], "Idle");
    wait_for("the engine to be dropped", || host.cell().get().is_none());
}

/// Without `--updates` the Updates card's Install is refused before the
/// engine is asked: nothing is downloaded, no install record is written, the
/// shell is not asked to exit, and the card says why.
#[test]
fn install_is_refused_without_updates() {
    use scribe_native::update_view::{
        CoreUpdates, INSTALLS_OFF, INSTALLS_OFF_MESSAGE, UpdateEngine, UpdateScreens,
    };

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let host = host_in(root, Flavor::Stable);
    let core = engine::start(host.clone()).expect("the engine starts");
    let cache = root.join("cache");

    let engine = Arc::new(CoreUpdates::new(core.clone(), false));
    let refused = engine.install().expect_err("Install is refused");
    assert_eq!(refused.code, INSTALLS_OFF);
    assert_eq!(refused.message, INSTALLS_OFF_MESSAGE);

    // The card's own path (the button calls `install`, which runs this on a
    // thread of its own).
    let screens = UpdateScreens::new(engine);
    screens.install_now();
    assert_eq!(screens.model().panel().status, INSTALLS_OFF_MESSAGE);

    // The updater never started: no download, no setup handed over.
    assert_eq!(
        core.updates().snapshot(core.host().as_ref()).activity,
        scribe_core::updates::UpdateActivity::Idle
    );
    assert_eq!(host.exit_code(), None, "the shell was not asked to exit");
    assert!(core.updates().take_pending_install().is_none());
    assert!(
        !cache.join(scribe_core::updates::INSTALL_RECORD).exists(),
        "no install record"
    );
    core.shutdown();
}

/// Deleting what is past its window is optional work: when it cannot be
/// done (a full disk, another program holding the database), Scribe starts
/// all the same and the entries stay for a later start. A trigger that
/// refuses every delete stands in for the full disk.
#[test]
fn a_failed_clean_up_never_stops_the_start() {
    let dir = tempfile::tempdir().unwrap();
    let old = |text: &str| {
        let mut entry =
            scribe_core::transcript::Transcript::new_last_buffer(text, None, None, None).unwrap();
        entry.created_at -= chrono::Duration::days(400);
        entry
    };
    let core = engine::start(host_in(dir.path(), Flavor::Stable)).expect("the engine starts");
    {
        let db = core.backend().db().unwrap();
        let mut settings = db.get_settings().unwrap();
        settings.history_retention_days = Some(30);
        settings.notes_retention_days = Some(30);
        db.save_settings(&settings).unwrap();
        let mut note = old("an old note");
        note.is_note = true;
        db.save_note_transcript(&note).unwrap();
        db.save_note_transcript(&old("an old dictation")).unwrap();
    }
    core.shutdown();
    drop(core);
    let conn = rusqlite::Connection::open(dir.path().join("data/scribe.sqlite3")).unwrap();
    conn.execute_batch(
        "CREATE TRIGGER full BEFORE DELETE ON transcripts
         BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END;",
    )
    .unwrap();

    let core = engine::start(host_in(dir.path(), Flavor::Stable))
        .expect("the engine starts with a clean-up that fails");
    let count = |core: &scribe_core::core::Core| {
        let db = core.backend().db().unwrap();
        db.list_recent_transcripts(10).unwrap().len()
    };
    assert_eq!(count(&core), 2);
    core.shutdown();
    drop(core);

    conn.execute_batch("DROP TRIGGER full").unwrap();
    let core = engine::start(host_in(dir.path(), Flavor::Stable)).expect("the engine starts");
    assert_eq!(count(&core), 0, "a later start does it");
    core.shutdown();
}
