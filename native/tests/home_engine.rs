//! The Home page's real engine (`CoreHome`) on the real engine started
//! headless in a temporary folder, as `main` starts it: every call the page
//! makes answers, none waits on a lock it already holds (the dashboard read
//! once took the database lock twice and hung the page's thread for good,
//! which the fixture engine cannot show). Insert and Copy run with no last
//! transcript, so they answer before they reach the clipboard or the
//! keyboard.

use std::sync::{Arc, mpsc};
use std::time::Duration;

use scribe_core::{
    app_state::{AppStateSnapshot, AppStatus},
    events::CoreEvent,
    host::Flavor,
    settings::GpuAcceleration,
    transcript::Transcript,
};
use scribe_native::{
    data_folder::Folders,
    engine,
    host::{NativeHost, NoWindow},
    pages::home::{
        HomeController,
        engine::{CoreHome, Fix, HomeEngine},
    },
    shutdown::EngineShutdown,
    state::ShellState,
};

/// Says what runs, straight to stderr past the test harness's capture: a
/// call that brings the process down (a crash in a system library on a CI
/// runner) leaves no captured output, but these lines stay.
fn step(what: &str) {
    use std::io::Write as _;
    let _ = std::io::stderr().write_all(format!("home_engine: {what}\n").as_bytes());
}

/// `call`'s answer, on a thread of its own, or a failure when it has not
/// answered by a deadline far past any real answer: a call that takes a
/// lock it holds never answers.
fn answers<T: Send + 'static>(what: &str, call: impl FnOnce() -> T + Send + 'static) -> T {
    step(what);
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = send.send(call());
    });
    receive
        .recv_timeout(Duration::from_secs(20))
        .unwrap_or_else(|_| panic!("{what} never answered (a lock taken twice?)"))
}

#[test]
fn every_call_of_the_page_answers_on_the_real_engine() {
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
    step("the engine starts");
    let core = engine::start(host).expect("the engine starts");
    let page = Arc::new(CoreHome(core.clone()));
    let call = |what: &'static str| {
        let page = page.clone();
        move |f: fn(&CoreHome) -> String| answers(what, move || f(&page))
    };

    // The first read, with no last transcript (the usual start).
    let first = call("the dashboard")(|p| format!("{:?}", p.dashboard().map(|d| d.last)));
    assert_eq!(first, "Ok(None)");
    // Insert and Copy with nothing to insert: they say so.
    let paste = call("Insert")(|p| format!("{:?}", p.paste_last().map(|_| ()).map_err(|e| e.code)));
    assert!(paste.starts_with("Err("), "{paste}");
    let copy = call("Copy")(|p| format!("{:?}", p.copy_last().map(|_| ()).map_err(|e| e.code)));
    assert!(copy.starts_with("Err("), "{copy}");

    // A saved dictation is the last transcript.
    {
        let db = core.backend().db().unwrap();
        let t = Transcript::new_last_buffer(
            "Water the fern on the windowsill.",
            Some(1_200),
            Some("small.en-q5_1".into()),
            None,
        )
        .unwrap();
        db.save_last_transcript_with_history(&t, true).unwrap();
    }
    let last = call("the dashboard")(|p| {
        p.dashboard()
            .map(|d| d.last.map(|t| t.word_count))
            .map_or_else(|e| e.code, |w| format!("{w:?}"))
    });
    assert_eq!(last, "Some(6)");
    // With the days of the last six months, whose switch is on.
    let days = call("the dashboard's days")(|p| {
        p.dashboard()
            .map(|d| d.days.map(|days| days.on))
            .map_or_else(|e| e.code, |on| format!("{on:?}"))
    });
    assert_eq!(days, "Some(true)");

    // Everything else the page reads; a machine without a microphone or a
    // graphics card answers too.
    for (what, f) in [
        (
            "the microphones",
            (|p| format!("{:?}", p.microphones().map(|m| m.len()).map_err(|e| e.code)))
                as fn(&CoreHome) -> String,
        ),
        ("the models", |p| {
            format!("{:?}", p.models().map(|m| m.len()).map_err(|e| e.code))
        }),
        ("the speech engine", |p| {
            format!("{:?}", p.engine_status().map(|_| ()).map_err(|e| e.code))
        }),
        ("the hotkeys", |p| {
            format!(
                "{:?}",
                p.hotkeys().map(|h| h.failed.len()).map_err(|e| e.code)
            )
        }),
        ("the replacements", |p| {
            format!("{:?}", p.replacements().map(|r| r.rows).map_err(|e| e.code))
        }),
        ("the GPU probe", |p| {
            format!("{:?}", p.gpu().map(|g| g.available).map_err(|e| e.code))
        }),
    ] {
        let answer = call(what)(f);
        assert!(
            what == "the microphones" || what == "the GPU probe" || answer.starts_with("Ok("),
            "{what}: {answer}"
        );
    }

    // The fixes save; the settings come back with them.
    let live = call("Turn on Live transcription")(|p| {
        p.fix(&Fix::LiveOn)
            .map(|s| s.incremental_transcription_enabled)
            .map_or_else(|e| e.code, |on| on.to_string())
    });
    assert_eq!(live, "true");
    let stats = call("Turn on usage stats")(|p| {
        p.fix(&Fix::StatsOn)
            .map(|s| s.keep_usage_stats)
            .map_or_else(|e| e.code, |on| on.to_string())
    });
    assert_eq!(stats, "true");
    let gpu = call("Turn on GPU")(|p| {
        p.fix(&Fix::GpuOn)
            .map(|s| s.gpu_acceleration != GpuAcceleration::Off)
            .map_or_else(|e| e.code, |on| on.to_string())
    });
    assert_eq!(gpu, "true");
    let mic = call("Make this my microphone")(|p| {
        p.fix(&Fix::Microphone("invented-mic".into()))
            .map(|s| s.selected_mic_id)
            .map_or_else(|e| e.code, |id| format!("{id:?}"))
    });
    assert_eq!(mic, "Some(\"invented-mic\")");

    // Clear empties the last transcript; the next read says so.
    let clear = call("Clear")(|p| format!("{:?}", p.clear_last().map_err(|e| e.code)));
    assert_eq!(clear, "Ok(())");
    let after = call("the dashboard")(|p| format!("{:?}", p.dashboard().map(|d| d.last.is_some())));
    assert_eq!(after, "Ok(false)");

    // The whole page on it: it opens, reads everything and settles, and an
    // event and Refresh read again, each by the deadline.
    let engine: Arc<dyn HomeEngine> = page.clone();
    let shown = answers("the page", move || {
        let home = HomeController::new(engine);
        home.start();
        home.wait_idle();
        step("the page opened");
        let opened = home.model();
        home.on_event(&CoreEvent::AppState(AppStateSnapshot {
            status: AppStatus::Idle,
            error: None,
            updated_at: chrono::Utc::now(),
        }));
        home.refresh();
        home.wait_idle();
        let after = home.model();
        // This copy takes no global hotkeys (the host's last argument, as
        // `main` without `--hotkeys`): the card says so, and no row blames
        // another app (it once said "6 hotkeys aren't working. Another app
        // may use them.").
        let failing = after.hotkey_rows().iter().filter(|r| r.failed).count();
        format!(
            "{} {:?} {} {} {:?} | {} | {failing} failing | warns {}",
            opened.loaded,
            opened.error,
            opened.models.is_some(),
            after.loaded,
            after.error,
            after.hotkey_note(),
            after.hotkey_note_warns()
        )
    });
    assert_eq!(
        shown,
        "true None true true None | Started without --hotkeys: this copy takes no hotkeys. | 0 failing | warns false"
    );

    step("the engine shuts down");
    drop(page);
    let shutdown = EngineShutdown::new(move || core.shutdown());
    let _ = shutdown.run("test");
    step("done");
}
