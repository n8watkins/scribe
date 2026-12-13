//! The installed copy as `main` builds it (`scribe_native::this_copy`), in
//! a temporary folder standing in for the installed Scribe's: whatever it
//! was started with, it takes the global hotkeys, so Home's "Started without
//! --hotkeys" line can never show there. Its own test binary: the hotkey
//! service is one per process.

use std::sync::Arc;

use scribe_core::host::{Flavor, Host};
use scribe_native::{
    args::{self, Args},
    data_folder::Folders,
    host::{NativeHost, NoWindow},
    pages::{
        history::model::Zone,
        home::model::{HOTKEY_ORDER, HomeModel},
        hotkeys::model::HOTKEYS_OFF,
    },
    state::ShellState,
    this_copy::ThisCopy,
};

fn args(line: &str) -> Args {
    args::parse(line.split_whitespace().map(std::ffi::OsString::from))
}

/// The installed copy can never come up in the hotkeys-off state: the host
/// `main` builds for it holds the hotkey service, whatever the command line
/// (no `--hotkeys` is needed, and none can turn it off), and Home, which
/// reads that state (`Host::hotkeys_enabled`, `pages::home::engine`), never
/// says the copy was started without them, even when no shortcut has
/// registered yet.
#[test]
fn the_installed_copy_always_takes_hotkeys_and_home_never_says_otherwise() {
    let dir = tempfile::tempdir().unwrap();
    // One host per process: the line the installed copy is started with at
    // sign-in, without `--hotkeys`.
    let started = args("Scribe.exe --minimized");
    assert!(!started.hotkeys);
    let copy = ThisCopy::decide(&started, || true);
    assert_eq!(copy, ThisCopy::Installed);
    let host = NativeHost::new(
        Folders::under(dir.path()).paths(),
        Flavor::Stable,
        Arc::new(ShellState::new()),
        Box::new(NoWindow),
        copy.hotkeys(&started),
    )
    .expect("the host starts with its hotkey service");
    assert!(host.hotkeys_enabled());
    assert!(Host::hotkeys_enabled(&host), "the engine sees hotkeys on");

    // Every other line the installed exe is started with decides the same.
    for line in [
        "Scribe.exe",
        "Scribe.exe toggle",
        "Scribe.exe --updates",
        "Scribe.exe --no-dialog",
    ] {
        let started = args(line);
        let copy = ThisCopy::decide(&started, || true);
        assert!(copy.hotkeys(&started), "{line}");
    }

    // Home as its engine reads this copy: hotkeys on, and (the worst case)
    // no shortcut registered yet.
    let mut home = HomeModel::new(Zone::Fixed(chrono::FixedOffset::east_opt(0).unwrap()));
    home.hotkeys.off = !Host::hotkeys_enabled(&host);
    home.hotkeys.failed = HOTKEY_ORDER.to_vec();
    assert!(!home.hotkeys.off);
    assert_ne!(home.hotkey_note(), HOTKEYS_OFF);
    assert!(!home.hotkey_note().contains("--hotkeys"));
}

/// The installed copy's updater acts without `--updates`: the Updates
/// card's Install is not refused, and `main` runs the launch check, the
/// six-hourly check, safe mode and the setup at exit on the same switch
/// (pinned in `start_and_exit.rs`). The engine behind it is the one the
/// Tauri app runs (`scribe_core::updates`: its feeds, its key, its
/// "Install updates automatically" and "Get beta versions" settings), so
/// nothing here reads a feed: a test copy without `--updates` keeps Install
/// refused, as before.
#[test]
fn the_installed_copys_updater_acts_without_a_flag() {
    use scribe_native::{engine, update_view::CoreUpdates};

    let dir = tempfile::tempdir().unwrap();
    let host = Arc::new(
        NativeHost::new(
            Folders::under(dir.path()).paths(),
            Flavor::Stable,
            Arc::new(ShellState::new()),
            Box::new(NoWindow),
            false,
        )
        .unwrap(),
    );
    let core = engine::start(host).expect("the engine starts");
    for line in ["Scribe.exe", "Scribe.exe --minimized", "Scribe.exe toggle"] {
        let started = args(line);
        assert!(!started.updates, "{line}");
        let copy = ThisCopy::decide(&started, || true);
        assert!(copy.updates(&started), "{line}");
        assert!(
            CoreUpdates::new(core.clone(), copy.updates(&started)).installs(),
            "{line}"
        );
    }
    for (line, on) in [
        (r"Scribe.exe --data-dir C:\trial", false),
        (
            r"Scribe.exe --data-dir C:\trial --hotkeys --minimized",
            false,
        ),
        (r"Scribe.exe --data-dir C:\trial --updates", true),
    ] {
        let started = args(line);
        let copy = ThisCopy::decide(&started, || true);
        assert_eq!(copy, ThisCopy::Test, "{line}");
        assert_eq!(
            CoreUpdates::new(core.clone(), copy.updates(&started)).installs(),
            on,
            "{line}"
        );
    }
    core.shutdown();
}

/// The installed copy's first start on data the Tauri app left (here the
/// same engine wrote it, as the Tauri app does, then stopped): the database
/// and the replacements are backed up before the engine opens them, the
/// copy is a database the engine reads with the user's settings in it, and
/// the start goes on as usual; the next start takes no second backup.
#[test]
fn the_first_installed_start_backs_up_the_tauri_apps_data() {
    use scribe_core::before_native::{self as switch_backup, Outcome};
    use scribe_native::engine;

    let dir = tempfile::tempdir().unwrap();
    let flipped = !scribe_core::settings::AppSettings::default().minimize_to_tray;
    let host_in = || {
        Arc::new(
            NativeHost::new(
                Folders::under(dir.path()).paths(),
                Flavor::Stable,
                Arc::new(ShellState::new()),
                Box::new(NoWindow),
                false,
            )
            .unwrap(),
        )
    };
    {
        let core = engine::start(host_in()).expect("the engine starts");
        let db = core.backend().db().unwrap();
        let mut settings = db.get_settings().unwrap();
        settings.minimize_to_tray = flipped;
        db.save_settings(&settings).unwrap();
        drop(db);
        core.shutdown();
    }
    let data = dir.path().join("data");
    // The Tauri app's engine (no options) does not mark the data as the
    // native app's.
    assert!(!switch_backup::native_opened(&data));
    let now = std::time::SystemTime::now();
    assert_eq!(
        switch_backup::at_start(&data, "0.21.0", now),
        Outcome::Taken
    );
    // The installed copy's engine marks it as soon as the database opens.
    let installed = ThisCopy::Installed.start_options(&args("Scribe.exe"));
    let core =
        engine::start_with(host_in(), installed).expect("the engine starts after the backup");
    core.shutdown();
    assert!(switch_backup::native_opened(&data));
    assert_eq!(switch_backup::at_start(&data, "0.21.0", now), Outcome::Kept);

    // The copy opens as Scribe's database, with the user's settings.
    let elsewhere = tempfile::tempdir().unwrap();
    let copy = elsewhere.path().join("scribe.sqlite3");
    std::fs::copy(
        data.join(switch_backup::FOLDER)
            .join(switch_backup::DATABASE),
        &copy,
    )
    .unwrap();
    let db = scribe_core::db::Database::open(copy).expect("the copy opens");
    assert_eq!(db.get_settings().unwrap().minimize_to_tray, flipped);
    assert!(
        data.join(switch_backup::FOLDER)
            .join(switch_backup::REPLACEMENTS)
            .is_file()
    );
}

/// A first start whose backup failed, then ran the engine: no later start
/// backs up the data the native app has since written. A test copy's engine
/// never marks its folder.
#[test]
fn no_backup_after_the_installed_engine_opened_the_data() {
    use scribe_core::before_native::{self, Outcome};
    use scribe_native::engine;

    for (copy, marked) in [(ThisCopy::Installed, true), (ThisCopy::Test, false)] {
        let dir = tempfile::tempdir().unwrap();
        let host = Arc::new(
            NativeHost::new(
                Folders::under(dir.path()).paths(),
                Flavor::Stable,
                Arc::new(ShellState::new()),
                Box::new(NoWindow),
                false,
            )
            .unwrap(),
        );
        let core = engine::start_with(host, copy.start_options(&args("Scribe.exe")))
            .expect("the engine starts");
        core.shutdown();
        let data = dir.path().join("data");
        assert_eq!(before_native::native_opened(&data), marked, "{copy:?}");
        if marked {
            let now = std::time::SystemTime::now();
            assert_eq!(
                before_native::at_start(&data, "0.21.0", now),
                Outcome::GaveUp
            );
            assert!(!data.join(before_native::FOLDER).exists());
        }
    }
}
