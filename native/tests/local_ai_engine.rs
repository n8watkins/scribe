//! The Local AI page's real engine (`CoreLocalAi`) on the real engine
//! started headless in a temporary folder, as `main` starts it: every call
//! the page makes answers by a deadline, a refused save says why, and Test
//! connection reads a model list from a server this test runs on the
//! loopback address (no other server and no network is reached). Transform
//! selection runs only while Local AI is off, so it is refused before it
//! touches the focus, the clipboard or a server.

use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use scribe_core::host::Flavor;
use scribe_native::{
    data_folder::Folders,
    engine,
    host::{NativeHost, NoWindow},
    pages::local_ai::{
        LocalAiController,
        engine::{CoreLocalAi, LocalAiEngine, Patch},
        model::{Field, Test},
    },
    shutdown::EngineShutdown,
    state::ShellState,
};

/// Says what runs, straight to stderr past the test harness's capture, so
/// a call that brings the process down still leaves its name.
fn step(what: &str) {
    let _ = std::io::stderr().write_all(format!("local_ai_engine: {what}\n").as_bytes());
}

/// `call`'s answer, on a thread of its own, or a failure when it has not
/// answered by a deadline far past any real answer (the engine's own
/// timeouts are 5 seconds for a model list).
fn answers<T: Send + 'static>(what: &str, call: impl FnOnce() -> T + Send + 'static) -> T {
    step(what);
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = send.send(call());
    });
    receive
        .recv_timeout(Duration::from_secs(20))
        .unwrap_or_else(|_| panic!("{what} never answered"))
}

/// A server on the loopback address that answers one `GET /v1/models` with
/// two invented models; its address.
fn model_server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut request = [0u8; 2048];
            let _ = stream.read(&mut request);
            let body = r#"{"data":[{"id":"invented-small"},{"id":"invented-large"}]}"#;
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    format!("http://127.0.0.1:{port}/v1")
}

/// An address on the loopback with nothing listening.
fn closed_address() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    format!("http://127.0.0.1:{port}/v1")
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
    let page = Arc::new(CoreLocalAi(core.clone()));
    let call = {
        let page = page.clone();
        move |what: &'static str, f: Box<dyn FnOnce(&CoreLocalAi) -> String + Send>| {
            let page = page.clone();
            answers(what, move || f(&page))
        }
    };

    // The first read: today's defaults, Local AI off.
    let read = call(
        "the settings",
        Box::new(|p| format!("{:?}", p.settings().map(|s| s.enabled).map_err(|e| e.code))),
    );
    assert_eq!(read, "Ok(false)");

    // Each field saves and comes back stored.
    let server = model_server();
    let address = server.clone();
    let saved = call(
        "save the address",
        Box::new(move |p| {
            p.patch(&Patch::Endpoint(address))
                .map(|s| s.endpoint)
                .unwrap_or_else(|e| e.code)
        }),
    );
    assert_eq!(saved, server);
    let model = call(
        "save the model",
        Box::new(|p| {
            p.patch(&Patch::Model("invented-small".into()))
                .map(|s| s.model)
                .unwrap_or_else(|e| e.code)
        }),
    );
    assert_eq!(model, "invented-small");

    // Turning Local AI on with an address that is not http(s) is refused
    // with today's words; turning it on with this one is not.
    let refused = call(
        "save a bad address while on",
        Box::new(|p| {
            p.patch(&Patch::Enabled(true)).map(|_| ()).unwrap();
            let answer = p.patch(&Patch::Endpoint("localhost:1234".into()));
            let _ = p.patch(&Patch::Enabled(false));
            format!("{:?}", answer.map(|_| ()).map_err(|e| (e.code, e.message)))
        }),
    );
    assert_eq!(
        refused,
        "Err((\"invalid_settings\", \"notesAnalysisEndpoint must be an http(s) URL when notes analysis is enabled.\"))"
    );

    // Test connection: the loopback server's models, and a closed port.
    let probed = call(
        "Test connection",
        Box::new(move |p| {
            let probe = p.status(&format!("{server}/"));
            format!(
                "{} {} {:?}",
                probe.reachable,
                probe.endpoint == server,
                probe.models
            )
        }),
    );
    assert_eq!(probed, "true true [\"invented-small\", \"invented-large\"]");
    let closed = closed_address();
    let down = call(
        "Test connection, nobody there",
        Box::new(move |p| {
            let probe = p.status(&closed);
            // The page tells "nothing answered" by these words
            // (`LocalAiModel::down_line`).
            let error = probe.error.unwrap_or_default();
            format!(
                "{} {}",
                probe.reachable,
                error.starts_with("Could not reach")
            )
        }),
    );
    assert_eq!(down, "false true");

    // Transform selection while off: refused before anything else.
    let transform = call(
        "Transform selection while off",
        Box::new(|p| {
            format!(
                "{:?}",
                p.transform("Shorter").map(|_| ()).map_err(|e| e.code)
            )
        }),
    );
    assert_eq!(transform, "Err(\"local_ai_off\")");

    // The whole page on it: it opens and reads, a field saves on leaving,
    // and Test connection answers, each by the deadline.
    let engine: Arc<dyn LocalAiEngine> = page.clone();
    let shown = answers("the page", move || {
        let local = LocalAiController::new(engine);
        local.start();
        local.wait_idle();
        let opened = local.model();
        local.edit(Field::Model, "invented-large");
        local.leave(Field::Model);
        local.test();
        local.wait_idle();
        let after = local.model();
        let tested = matches!(after.test, Test::Done(_));
        format!(
            "{:?} {} {} {:?} {}",
            opened.error, opened.model, after.settings.model, after.error, tested
        )
    });
    assert_eq!(shown, "None invented-small invented-large None true");

    step("the engine shuts down");
    drop(call);
    drop(page);
    // As the shell quits (`engine::stop`).
    let shutdown = EngineShutdown::new(move || engine::stop(&core));
    let _ = shutdown.run("test");
    step("done");
}
