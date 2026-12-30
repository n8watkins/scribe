//! The Stats page's real engine (`CoreStats`) on the real engine started
//! headless in a temporary folder, as `main` starts it: a new user's empty
//! totals, the switch off and on again, and the names the page needs beside
//! the numbers. Every call answers on a thread of its own, so one that waits
//! on a lock it already holds fails here. What is counted, and when, is
//! `scribe_core::usage_stats`'s own tests.

use std::sync::{Arc, mpsc};
use std::time::Duration;

use scribe_core::{host::Flavor, text_replace::TextReplacement, usage_stats::replacement_key};
use scribe_native::{
    data_folder::Folders,
    engine,
    host::{NativeHost, NoWindow},
    pages::stats::{
        StatsController,
        engine::{CoreStats, StatsEngine},
        model::View,
    },
    shutdown::EngineShutdown,
    state::ShellState,
};

/// `call`'s answer, or a failure when it has none by a deadline far past any
/// real one.
fn answers<T: Send + 'static>(what: &str, call: impl FnOnce() -> T + Send + 'static) -> T {
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = send.send(call());
    });
    receive
        .recv_timeout(Duration::from_secs(20))
        .unwrap_or_else(|_| panic!("{what} never answered (a lock taken twice?)"))
}

#[test]
fn the_page_s_calls_answer_on_the_real_engine() {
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
    let read = || {
        let page = CoreStats(core.clone());
        answers("the read", move || page.read()).unwrap()
    };

    let first = read();
    assert!(first.stats.on, "on for a new user");
    assert!(first.stats.totals.is_empty() && first.stats.app_names.is_empty());
    assert_eq!(first.since, Some(first.today), "it counts from today on");
    assert!(first.rules.is_empty());
    assert!(
        first.models.contains_key("small.en-q5_1"),
        "{:?}",
        first.models
    );
    // The default, which is another one in this flavor.
    let settings = core.backend().db().unwrap().get_settings().unwrap();
    assert_eq!(first.paste_again, settings.hotkeys.paste_last_transcript);

    // A replacement is found under the key it is counted under.
    core.replacements()
        .add(&[TextReplacement {
            from: "invented word".into(),
            to: "Invented Word".into(),
        }])
        .unwrap();
    assert_eq!(
        read().rules.get(&replacement_key("invented word")),
        Some(&("invented word".to_string(), "Invented Word".to_string()))
    );

    // Off on Your data, then on again with the page's own button.
    let mut off = serde_json::Map::new();
    off.insert("keepUsageStats".into(), false.into());
    scribe_core::settings_store::patch_settings_now(&core, &off).unwrap();
    assert!(!read().stats.on);
    let page = StatsController::settling(Arc::new(CoreStats(core.clone())), Duration::ZERO);
    page.refresh();
    page.wait_idle();
    assert_eq!(page.model().view(), Some(View::Off));
    page.turn_on();
    // The switch, then the read it asks for.
    page.wait_idle();
    page.wait_idle();
    assert_eq!(page.model().error, None);
    assert_eq!(page.model().view(), Some(View::New));
    assert!(
        core.backend()
            .db()
            .unwrap()
            .get_settings()
            .unwrap()
            .keep_usage_stats
    );
    drop(page);

    let shutdown = EngineShutdown::new(move || core.shutdown());
    let _ = shutdown.run("test");
}
