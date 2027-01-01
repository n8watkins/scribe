//! The tray menu's items on the real engine, headless: the same `perform`
//! the Windows tray runs for each click, on an engine started in a
//! temporary data folder as `main` starts it.

use std::path::Path;
use std::sync::Arc;

use scribe_core::{ambient::shown, host::Flavor};
use scribe_native::{
    data_folder::Folders,
    engine,
    host::{NativeHost, NoWindow},
    on_screen::Main,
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

    // All-day listening is not set up, so there is no engine behind its
    // items and nothing of it is shown: they do nothing, and never panic.
    for action in [
        TrayAction::Main(Main::Listening(shown::Main::TurnOn)),
        TrayAction::Main(Main::Listening(shown::Main::Answer)),
        TrayAction::PauseFor15Minutes,
        TrayAction::PauseForAnHour,
        TrayAction::PauseForGuest,
        TrayAction::DeleteLastMinutes,
        TrayAction::OpenTimeline,
    ] {
        perform(action, &host, false);
    }
    assert_eq!(core.listening().status(), None);
    assert_eq!(host.state().view().listening, None);

    // Quit asks the shell to exit, which then stops the engine.
    assert_eq!(host.exit_code(), None);
    perform(TrayAction::Quit, &host, false);
    assert_eq!(host.exit_code(), Some(0));
    core.shutdown();
}

/// General's "Launch at startup" switch and the tray's item both reach the
/// host's sign-in entry through `settings_store::set_launch_at_startup`.
/// The engine refuses every debug build before the host
/// (`autostart_dev_build`), so this test lets it through
/// (`let_debug_builds_reach_the_host`) to prove the path:
///
/// - in a copy that is not the installed Scribe, both meet the host's own
///   refusal (`SIGN_IN_REFUSED`) and neither changes the setting;
/// - in the installed copy (here a fake registry, never the real one),
///   General's switch writes the entry and the tray's tick changes it.
#[test]
fn generals_switch_and_the_tray_write_launch_at_startup_one_way() {
    use scribe_core::{autostart, settings_store};
    use scribe_desktop::autostart::{Entry, MemoryRunKeys, SignInEntry};
    use scribe_native::host::SIGN_IN_REFUSED;
    use scribe_native::pages::general::engine::{CoreGeneral, GeneralEngine, Switch};

    autostart::let_debug_builds_reach_the_host();

    // Not the installed copy: the host refuses, whichever path asks.
    let dir = tempfile::tempdir().unwrap();
    let host = host_in(dir.path());
    assert!(!host.sign_in_allowed());
    let core = engine::start(host.clone()).expect("the engine starts");
    let general = CoreGeneral(core.clone());
    let from_tray = settings_store::set_launch_at_startup(&core, true).unwrap_err();
    let from_general = general.set(Switch::LaunchAtStartup, true).unwrap_err();
    assert_eq!(from_tray.code, "autostart_failed");
    assert!(
        from_tray.message.ends_with(SIGN_IN_REFUSED),
        "{}",
        from_tray.message
    );
    assert_eq!(from_general.code, from_tray.code);
    assert_eq!(from_general.message, from_tray.message);
    assert!(!general.settings().unwrap().launch_at_startup);
    // Nor does it re-read Windows' Startup apps switch.
    assert!(follow_windows_switch(Some(core.clone()), host.sign_in_allowed()).is_none());
    core.shutdown();

    // The installed copy, on a fake registry.
    let dir = tempfile::tempdir().unwrap();
    let keys = MemoryRunKeys::with_startup_list();
    let exe = r"C:\Program Files\Scribe Dev\scribe-native.exe";
    let host = Arc::new(
        NativeHost::new(
            Folders::under(dir.path()).paths(),
            Flavor::Dev,
            Arc::new(ShellState::new()),
            Box::new(NoWindow),
            false,
        )
        .expect("the host starts")
        .with_sign_in(SignInEntry::new(
            Entry::new("Scribe Dev", exe, &[autostart::SIGN_IN_FLAG]),
            keys.clone(),
        )),
    );
    assert!(host.sign_in_allowed());
    assert!(host.state().sign_in_allowed());
    let core = engine::start(host.clone()).expect("the engine starts");
    let general = CoreGeneral(core.clone());
    let written = format!("\"{exe}\" --minimized");

    // General's switch writes the entry.
    assert!(
        general
            .set(Switch::LaunchAtStartup, true)
            .unwrap()
            .launch_at_startup
    );
    assert_eq!(keys.commands().get("Scribe Dev"), Some(&written));

    // The tray's tick, off then on, goes the same way.
    perform(TrayAction::LaunchAtStartup, &host, false)
        .expect("the setting is written on a thread of its own")
        .join()
        .unwrap();
    assert!(!general.settings().unwrap().launch_at_startup);
    // (Off Windows the engine reads the entry through the host, so it knows
    // the value is this copy's and removes it; on Windows it reads the real
    // registry, where this invented entry is not, and leaves the fake alone.)
    #[cfg(not(windows))]
    assert!(keys.commands().is_empty());
    perform(TrayAction::LaunchAtStartup, &host, true)
        .expect("the setting is written on a thread of its own")
        .join()
        .unwrap();
    assert!(general.settings().unwrap().launch_at_startup);
    assert_eq!(keys.commands().get("Scribe Dev"), Some(&written));
    assert_eq!(keys.commands().len(), 1);

    // The re-read of Windows' Startup apps switch (tray hover, window focus)
    // starts nothing without an engine; with one, in the installed copy, it
    // reads on a thread of its own (off Windows the engine leaves the
    // setting as it is).
    assert!(follow_windows_switch(None, true).is_none());
    follow_windows_switch(Some(core.clone()), host.sign_in_allowed())
        .expect("the installed copy re-reads")
        .join()
        .unwrap();
    #[cfg(not(windows))]
    assert!(general.settings().unwrap().launch_at_startup);
    core.shutdown();
}
