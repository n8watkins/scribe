//! The tray menu's items on the real engine, headless: the same `perform`
//! the Windows tray runs for each click, on an engine started in a
//! temporary data folder as `main` starts it.

use std::path::Path;
use std::sync::Arc;

use scribe_core::host::Flavor;
use scribe_native::{
    data_folder::Folders,
    engine,
    host::{NativeHost, NoWindow},
    state::ShellState,
    tray_menu::{TrayAction, follow_windows_switch, perform},
};

fn host_in(root: &Path) -> Arc<NativeHost> {
    Arc::new(
        NativeHost::new(
            Folders::under(root).paths(),
            Flavor::Dev,
            Arc::new(ShellState::new()),
            Box::new(NoWindow),
            false,
        )
        .expect("the host starts"),
    )
}

#[test]
fn the_menu_items_reach_the_engine() {
    let dir = tempfile::tempdir().unwrap();
    let host = host_in(dir.path());
    let core = engine::start(host.clone()).expect("the engine starts");

    // The check mark starts from the stored setting: off in Scribe Dev.
    assert!(!host.state().view().launch_at_startup);

    // Ticking "Launch at startup" is refused before the switch (the shell
    // never writes the sign-in entry), and the tick goes back to the stored
    // value: the setting is unchanged.
    let writing = perform(TrayAction::LaunchAtStartup, &host, true)
        .expect("the setting is written on a thread of its own");
    writing.join().unwrap();
    let stored = core
        .backend()
        .db()
        .and_then(|db| db.get_settings())
        .unwrap()
        .launch_at_startup;
    assert!(!stored, "the refused tick changed the setting");
    assert!(!host.state().view().launch_at_startup);

    // The window items ask for the window, which this host has none of:
    // logged, never a panic.
    for action in [
        TrayAction::OpenScribe,
        TrayAction::OpenHistory,
        TrayAction::Settings,
    ] {
        perform(action, &host, false);
    }

    // Stop and Paste with nothing recorded or transcribed: the worker takes
    // them and nothing starts.
    perform(TrayAction::StopDictation, &host, false);
    perform(TrayAction::PasteLastTranscript, &host, false);

    // Quit asks the shell to exit, which then stops the engine.
    assert_eq!(host.exit_code(), None);
    perform(TrayAction::Quit, &host, false);
    assert_eq!(host.exit_code(), Some(0));
    core.shutdown();
}

/// General's "Launch at startup" switch calls the function the tray's item
/// calls (`settings_store::set_launch_at_startup`), so in a copy that is not
/// the installed Scribe both meet the same refusal and neither changes the
/// setting. No test copy is the installed one, so no registry is touched.
#[test]
fn generals_switch_and_the_tray_write_launch_at_startup_one_way() {
    use scribe_core::settings_store;
    use scribe_native::pages::general::engine::{CoreGeneral, GeneralEngine, Switch};

    let dir = tempfile::tempdir().unwrap();
    let host = host_in(dir.path());
    assert!(!host.sign_in_allowed());
    let core = engine::start(host.clone()).expect("the engine starts");
    let general = CoreGeneral(core.clone());

    let from_tray = settings_store::set_launch_at_startup(&core, true).unwrap_err();
    let from_general = general.set(Switch::LaunchAtStartup, true).unwrap_err();
    assert_eq!(from_general.code, from_tray.code);
    assert_eq!(from_general.message, from_tray.message);
    assert!(!general.settings().unwrap().launch_at_startup);

    // The re-read of Windows' Startup apps switch (tray hover, window focus)
    // starts nothing without an engine, and on Windows reads the entry only
    // in the installed copy; here, off Windows, it starts nothing at all.
    assert!(follow_windows_switch(None).is_none());
    let reading = follow_windows_switch(Some(core.clone()));
    #[cfg(windows)]
    reading.expect("a thread checks and reads").join().unwrap();
    #[cfg(not(windows))]
    assert!(reading.is_none());
    assert!(!general.settings().unwrap().launch_at_startup);
    core.shutdown();
}
