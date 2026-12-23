//! A stand-in HTTP server for the unit tests, and a way to run one test in a
//! process of its own with that server as its proxy. The proxy variables are
//! the whole process's, so they are never set in the tests' own.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

/// Set in the process [`run_behind`] starts.
const CHILD: &str = "SCRIBE_TEST_BEHIND_A_PROXY";

/// Answers every request alike and keeps what it was sent. Stops when
/// dropped.
pub(crate) struct Server {
    pub(crate) addr: SocketAddr,
    seen: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    /// On a free port of 127.0.0.1. `answer` makes the body from the request.
    pub(crate) fn start(
        status: &'static str,
        answer: impl Fn(&str) -> String + Send + 'static,
    ) -> Self {
        Self::on("127.0.0.1:0", status, answer).unwrap()
    }

    pub(crate) fn on(
        addr: &str,
        status: &'static str,
        answer: impl Fn(&str) -> String + Send + 'static,
    ) -> std::io::Result<Self> {
        let listener = TcpListener::bind(addr)?;
        let addr = listener.local_addr()?;
        let seen = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = std::thread::spawn({
            let (seen, stop) = (seen.clone(), stop.clone());
            move || {
                for stream in listener.incoming() {
                    if stop.load(Ordering::SeqCst) {
                        return;
                    }
                    let Ok(mut stream) = stream else { continue };
                    let Some(request) = read_request(&mut stream) else {
                        continue;
                    };
                    let body = answer(&request);
                    // Kept first, so a caller with its answer finds it.
                    seen.lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push(request);
                    let _ = write!(
                        stream,
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                }
            }
        });
        Ok(Self {
            addr,
            seen,
            stop,
            thread: Some(thread),
        })
    }

    pub(crate) fn seen(&self) -> Vec<String> {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// One whole request (the head, then Content-Length bytes), or `None` when
/// the caller hung up.
fn read_request(stream: &mut TcpStream) -> Option<String> {
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .ok()?;
    let mut request = Vec::new();
    let mut buffer = [0_u8; 16384];
    loop {
        let read = stream.read(&mut buffer).ok()?;
        if read == 0 {
            return None;
        }
        request.extend_from_slice(&buffer[..read]);
        let text = String::from_utf8_lossy(&request);
        let Some(head) = text.find("\r\n\r\n") else {
            continue;
        };
        let length = text[..head]
            .lines()
            .find_map(|line| {
                line.to_ascii_lowercase()
                    .strip_prefix("content-length:")
                    .and_then(|value| value.trim().parse::<usize>().ok())
            })
            .unwrap_or(0);
        if request.len() >= head + 4 + length {
            return Some(text.into_owned());
        }
    }
}

/// Whether this process is the one [`run_behind`] started.
pub(crate) fn behind_a_proxy() -> bool {
    std::env::var_os(CHILD).is_some()
}

/// Runs the unit test `name` (its full path) alone in a process of its own,
/// with every proxy variable naming `proxy` and no exception for this PC,
/// and fails with its output when it fails. The test tells the two apart
/// with [`behind_a_proxy`].
pub(crate) fn run_behind(proxy: &Server, name: &str) {
    let address = format!("http://{}", proxy.addr);
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", name, "--nocapture", "--test-threads=1"])
        .env(CHILD, "1")
        .env_remove("NO_PROXY")
        .env_remove("no_proxy")
        // With it set, reqwest ignores HTTP_PROXY (it would be a CGI header).
        .env_remove("REQUEST_METHOD");
    for variable in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] {
        command.env(variable, &address);
        command.env(variable.to_ascii_lowercase(), &address);
    }
    let output = command.output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("1 passed"),
        "{name} failed behind a proxy:\n{stdout}\n{}\nthe proxy got: {:?}",
        String::from_utf8_lossy(&output.stderr),
        proxy
            .seen()
            .iter()
            .map(|request| request.lines().next().unwrap_or_default().to_string())
            .collect::<Vec<_>>()
    );
}
