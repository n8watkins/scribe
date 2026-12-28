//! `scribe watch` across a restart of Scribe: the real binary, a control file
//! and a mock server per run of Scribe. Every start of Scribe answers on a new
//! port with a new token, and says so only in the control file.

#[allow(dead_code)]
mod support;

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use scribe_cli::client::DEFAULT_ANSWER_TIMEOUT;
use support::{frame, MockServer};

/// Kills the watcher when the test ends, however it ends.
struct Watcher {
    child: Child,
    lines: Receiver<String>,
}

impl Drop for Watcher {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Watcher {
    fn start(control: &Path, args: &[&str]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_scribe"))
            .arg("--control")
            .arg(control)
            .arg("watch")
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let (sender, lines) = mpsc::channel();
        let out = child.stdout.take().unwrap();
        let err = child.stderr.take().unwrap();
        let to_err = sender.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                let _ = sender.send(format!("out: {line}"));
            }
        });
        std::thread::spawn(move || {
            for line in BufReader::new(err).lines().map_while(Result::ok) {
                let _ = to_err.send(format!("err: {line}"));
            }
        });
        Self { child, lines }
    }

    /// The lines up to and with the first that has `wanted` in it.
    fn until(&self, wanted: &str) -> Vec<String> {
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut seen = Vec::new();
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(line) => {
                    let found = line.contains(wanted);
                    seen.push(line);
                    if found {
                        return seen;
                    }
                }
                Err(_) => panic!("no line with '{wanted}' in 8 s; seen: {seen:#?}"),
            }
        }
    }
}

/// One run of Scribe: its server, on a port of its own, with one snapshot.
fn scribe(token: &str, status: &str) -> MockServer {
    let snapshot = format!(
        r#"{{"schemaVersion":1,"app":"scribe","status":"{status}","dictating":false,"busy":false}}"#
    );
    MockServer::builder()
        .token(token)
        .event_connection(vec![frame("state", &snapshot)])
        .start()
}

/// The control file as a running Scribe writes it.
fn write_control(path: &Path, server: &MockServer, pid: u32) {
    let body = format!(
        r#"{{"schemaVersion":1,"app":"scribe","pid":{pid},"baseUrl":"{}","readToken":"{}"}}"#,
        server.base_url, server.token
    );
    std::fs::write(path, body).unwrap();
}

#[test]
fn watch_goes_on_with_the_new_scribe_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let control = dir.path().join("control.json");
    let first = scribe("first-token", "FirstRun");
    write_control(&control, &first, std::process::id());

    let watcher = Watcher::start(&control, &[]);
    watcher.until("FirstRun");

    drop(first);
    let second = scribe("second-token", "SecondRun");
    write_control(&control, &second, std::process::id());
    watcher.until("SecondRun");
}

/// The old port taken by something that accepts and says nothing.
#[test]
fn watch_goes_on_when_the_old_port_accepts_and_never_answers() {
    let dir = tempfile::tempdir().unwrap();
    let control = dir.path().join("control.json");
    let silent = TcpListener::bind("127.0.0.1:0").unwrap();
    let body = format!(
        r#"{{"schemaVersion":1,"app":"scribe","pid":{},"baseUrl":"http://{}","readToken":"old"}}"#,
        std::process::id(),
        silent.local_addr().unwrap()
    );
    std::fs::write(&control, body).unwrap();

    let watcher = Watcher::start(&control, &["--human"]);
    // Kept open, never answered.
    let _connection = silent.accept().unwrap();
    let second = scribe("second-token", "SecondRun");
    write_control(&control, &second, std::process::id());
    let seen = watcher.until("SecondRun");
    assert!(
        seen.iter().any(|line| line.contains("does not answer")),
        "{seen:#?}"
    );
}

/// The limit is on the answer alone: a stream that was answered may then be
/// quiet for longer than that.
#[test]
fn watch_keeps_a_quiet_stream_open() {
    let dir = tempfile::tempdir().unwrap();
    let control = dir.path().join("control.json");
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let body = format!(
        r#"{{"schemaVersion":1,"app":"scribe","pid":{},"baseUrl":"http://{}","readToken":"token"}}"#,
        std::process::id(),
        server.local_addr().unwrap()
    );
    std::fs::write(&control, body).unwrap();

    let watcher = Watcher::start(&control, &[]);
    let (mut stream, _) = server.accept().unwrap();
    // The whole request first: a client gives up on a connection that answers
    // before it has asked.
    let mut request = BufReader::new(stream.try_clone().unwrap()).lines();
    while !request.next().unwrap().unwrap().is_empty() {}
    let state = |status: &str| {
        let snapshot = format!(r#"{{"status":"{status}","dictating":false,"busy":false}}"#);
        frame("state", &snapshot)
    };
    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
    stream.write_all(head.as_bytes()).unwrap();
    // A frame cut in half by the quiet comes out whole.
    let quiet = state("AfterTheQuiet");
    let (start, rest) = quiet.split_at(quiet.len() / 2);
    stream
        .write_all(state("BeforeTheQuiet").as_bytes())
        .unwrap();
    stream.write_all(start.as_bytes()).unwrap();
    watcher.until("BeforeTheQuiet");
    std::thread::sleep(DEFAULT_ANSWER_TIMEOUT + Duration::from_secs(2));
    stream.write_all(rest.as_bytes()).unwrap();
    let seen = watcher.until("AfterTheQuiet");
    assert_eq!(seen.len(), 1, "{seen:#?}");
}

#[test]
fn watch_says_once_that_scribe_is_not_running_and_waits_for_it() {
    let dir = tempfile::tempdir().unwrap();
    let control = dir.path().join("control.json");

    for args in [&["--human"][..], &[][..]] {
        let _ = std::fs::remove_file(&control);
        let watcher = Watcher::start(&control, args);
        watcher.until("Scribe is not running");
        // Its other stream's line of the same moment, then past several looks
        // at the control file.
        std::thread::sleep(Duration::from_millis(300));
        while watcher.lines.try_recv().is_ok() {}
        std::thread::sleep(Duration::from_millis(4_500));

        let started = scribe("token", "Started");
        write_control(&control, &started, std::process::id());
        let seen = watcher.until("Started");
        let offline: Vec<_> = seen
            .iter()
            .filter(|line| line.to_lowercase().contains("offline") || line.contains("not running"))
            .collect();
        assert!(offline.is_empty(), "said again while waiting: {offline:?}");
        // Quit: the control file goes, and it is said again.
        std::fs::remove_file(&control).unwrap();
        drop(started);
        watcher.until("Scribe is not running");
    }
}
