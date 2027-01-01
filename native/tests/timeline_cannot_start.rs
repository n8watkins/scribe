//! The Timeline page on the real engine, started headless in a temporary
//! folder, when all-day listening is set up and can't start: the voice
//! detector's file is not beside this program. So no microphone is opened.
//! One test, so this process has one engine.

use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use scribe_core::host::Flavor;
use scribe_native::{
    data_folder::Folders,
    engine,
    host::{NativeHost, NoWindow},
    pages::{
        history::{fixtures::FixturePlayer, model::Zone, outstanding::Outstanding},
        timeline::{
            TimelineController,
            engine::CoreTimeline,
            model::{Main, TimelineModel},
            notices::WindowNotices,
        },
    },
    shutdown::EngineShutdown,
    state::ShellState,
};

/// Looks as the open page does, until it shows `what`.
fn until(page: &TimelineController, what: &str, shows: impl Fn(&TimelineModel) -> bool) {
    let patience = Instant::now() + Duration::from_secs(30);
    loop {
        page.refresh();
        page.wait_idle();
        let model = page.model();
        if shows(&model) {
            return;
        }
        assert!(
            Instant::now() < patience,
            "never {what}: {:?}, {:?}",
            model.header(),
            model.last_text()
        );
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn the_page_says_that_listening_could_not_start() {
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
    let patch = serde_json::json!({ "listeningSetUp": true });
    scribe_core::settings_store::patch_settings_now(&core, patch.as_object().unwrap()).unwrap();

    let page = TimelineController::keeping(
        Arc::new(CoreTimeline(core.clone())),
        Arc::new(FixturePlayer::new(None, false)),
        Arc::new(WindowNotices::new(|| {})),
        Zone::Local,
        Outstanding::default(),
    );
    page.start();
    page.ask_last_minutes_now();

    until(&page, "that it could not start", |model| {
        model.header().text.starts_with("Listening couldn't start")
    });
    let model = page.model();
    assert_ne!(model.header().main, Main::SetUp, "it is set up");
    assert!(!model.last_text().starts_with("Nothing to delete"));

    page.close();
    drop(page);
    let shutdown = EngineShutdown::new(move || engine::stop(&core));
    let _ = shutdown.run("test");
}
