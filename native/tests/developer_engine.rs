//! The Developer page's real engine (`CoreDeveloper`) on the real engine
//! started headless in a temporary folder, as `main` starts it, in Scribe
//! Dev without global hotkeys (as every copy without `--hotkeys`): the page
//! reads the flavor and that this copy takes no hotkeys, and keeps its
//! button off; "Load production defaults" itself stores today's production
//! binds, marks the Dev seeding done and says so to every window, twice in
//! a row, and counts no bind as unregistered in a copy that registers none
//! on purpose. Each call runs on a thread of its own with a deadline, so a
//! lock taken twice would fail here rather than hang.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

use scribe_core::{
    events::CoreEvent,
    host::Flavor,
    settings::{AppSettings, HotkeySettings},
};
use scribe_native::{
    data_folder::Folders,
    engine,
    host::{NativeHost, NoWindow},
    pages::developer::{
        DeveloperController,
        engine::{CoreDeveloper, DeveloperEngine},
    },
    shutdown::EngineShutdown,
    state::ShellState,
};

/// `engine.load_production_defaults()` on a thread of its own, within
/// twenty seconds.
fn load(engine: Arc<CoreDeveloper>) -> usize {
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = send.send(engine.load_production_defaults());
    });
    receive
        .recv_timeout(Duration::from_secs(20))
        .expect("the load answered in time")
        .expect("the load stored the production binds")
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
fn the_page_loads_the_production_binds_on_the_real_engine() {
    let dir = tempfile::tempdir().unwrap();
    let state = Arc::new(ShellState::new());
    // Every SettingsChanged the engine sends, and the last one's hotkeys.
    let changed = Arc::new(AtomicUsize::new(0));
    let last: Arc<Mutex<Option<HotkeySettings>>> = Arc::default();
    {
        let (changed, last) = (changed.clone(), last.clone());
        state.on_event(move |event| {
            if let CoreEvent::SettingsChanged(settings) = event {
                changed.fetch_add(1, Ordering::SeqCst);
                *last.lock().unwrap() = Some(settings.hotkeys.clone());
            }
        });
    }
    let host = Arc::new(
        NativeHost::new(
            Folders::under(dir.path()).paths(),
            Flavor::Dev,
            state,
            Box::new(NoWindow),
            false,
        )
        .unwrap(),
    );
    let core = engine::start(host).expect("the engine starts");
    let stored = || core.backend().db().unwrap().get_settings().unwrap();
    let production = AppSettings::default().hotkeys;
    assert_ne!(
        stored().hotkeys,
        production,
        "a fresh Scribe Dev starts on its own binds, not the production ones"
    );

    // The page reads Scribe Dev and a copy without hotkeys: the card shows
    // with its button off, and a press asks the engine nothing.
    let page = DeveloperController::new(Arc::new(CoreDeveloper(core.clone())));
    page.start();
    wait_for("the page to read the engine", || page.model().dev_flavor);
    assert!(page.model().hotkeys_off);
    page.load_production_defaults();
    page.wait_idle();
    let model = page.model();
    assert!(!model.loading && model.notice.is_none(), "{model:?}");
    assert_ne!(
        stored().hotkeys,
        production,
        "the off button loaded nothing"
    );

    // The engine's load itself: today's production binds, stored and
    // announced, the Dev seeding marked done; none counted as unregistered,
    // since this copy registers no hotkey on purpose. Paste last audio and
    // note get their production keys with it.
    let mut production = production;
    scribe_core::hotkeys::give_new_keys(&mut production, core.host().as_ref(), false);
    let engine = Arc::new(CoreDeveloper(core.clone()));
    assert!(engine.dev_flavor());
    assert!(!engine.hotkeys_enabled());
    let before = changed.load(Ordering::SeqCst);
    assert_eq!(load(engine.clone()), 0);
    let settings = stored();
    assert_eq!(settings.hotkeys, production);
    assert!(settings.dev_hotkeys_seeded);
    wait_for("SettingsChanged", || {
        changed.load(Ordering::SeqCst) > before
    });
    assert_eq!(last.lock().unwrap().as_ref(), Some(&production));

    // A second load works too.
    let before = changed.load(Ordering::SeqCst);
    assert_eq!(load(engine), 0);
    assert_eq!(stored().hotkeys, production);
    wait_for("the second SettingsChanged", || {
        changed.load(Ordering::SeqCst) > before
    });

    drop(page);
    let shutdown = EngineShutdown::new(move || core.shutdown());
    let _ = shutdown.run("test");
}
