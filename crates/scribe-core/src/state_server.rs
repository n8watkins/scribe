//! The in-process, always-on localhost HTTP + SSE server that offers Scribe's
//! live dictation state to any external tool.
//!
//! This is the canonical transport of the dictation-state interface (the CLI
//! and MCP facades are thin clients over it). It exposes two routes on an
//! ephemeral loopback port:
//!
//!   * `GET /v1/status` - the current snapshot as a point-in-time query,
//!   * `GET /v1/events` - an SSE stream that replays the current snapshot on
//!     connect and then pushes one event per state change.
//!
//! Design notes:
//!   * A plain `std::net::TcpListener` on loopback: one thread blocked in
//!     `accept`, and one short-lived thread per connection (an SSE stream keeps
//!     its own for as long as it is open), with hand-written HTTP and SSE
//!     framing. This matches the app's blocking/`std::thread` model and avoids
//!     an async runtime the codebase does not use. At idle with no consumer
//!     connected that is the server's only thread, and it uses no CPU.
//!   * The status file's heartbeat re-write runs on a thread of its own only
//!     while a dictation cycle is under way (`busy`); at idle the file is
//!     written on state changes alone.
//!   * The server never owns dictation state. It caches the latest snapshot
//!     pushed through the shared `emit_state_snapshot` choke point (exactly as
//!     `status_file` does) and derives `dictating`/`busy` via `dictation_state`,
//!     so there is a single source of truth and the mapping cannot drift.
//!   * Liveness is intrinsic: if Scribe is down the port refuses connections; if
//!     it crashes mid-stream the socket drops and the SSE stream EOFs. A `: ping`
//!     comment every ~10s lets a consumer detect a hung connection.
//!
//! The wire format is frozen in `docs/integrations/dictation-state-contract.md`.

use crate::app_state::{AppStateSnapshot, AppStatus};
use crate::dictation_state::{self, DictationSnapshot};
use crate::host::Host;
use chrono::{DateTime, Utc};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, TrySendError};
use serde::Serialize;
use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

/// Loopback host - never bind a routable interface.
const SERVER_HOST: &str = "127.0.0.1";
/// Discovery-file contract version (see the wire contract, section 5).
const CONTROL_SCHEMA_VERSION: u32 = 1;
/// SSE comment ping cadence, so a consumer can detect a hung connection.
const PING_INTERVAL: Duration = Duration::from_secs(10);
/// How often the status-file fallback is re-written while a dictation cycle
/// is under way, so its `updatedAt` stays fresh during a long recording (the
/// contract documents a ~5s heartbeat).
const STATUS_FILE_HEARTBEAT: Duration = Duration::from_secs(5);
/// Maximum number of simultaneous HTTP requests, including SSE streams.
const MAX_CONNECTIONS: usize = 32;
/// The most a request's line and headers may take; a larger one is refused.
const MAX_REQUEST_HEAD: usize = 16 * 1024;
/// How long a client may take to send its whole request line and headers,
/// so slow clients cannot hold every connection slot.
const HEAD_DEADLINE: Duration = Duration::from_secs(5);
/// How long a write to a client may block before the connection is dropped.
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);
/// After a response, how long and how much of what the client still sends
/// is read and dropped before the connection closes, so the close is a
/// clean one: closing with unread bytes makes Windows send a reset, which
/// can reach the client before the response.
const LINGER: Duration = Duration::from_secs(1);
const LINGER_BYTES: usize = 64 * 1024;
/// The same, for the "busy" answer the accept thread gives itself.
const BUSY_LINGER: Duration = Duration::from_millis(100);
/// The first and the longest wait after a failed accept. The server never
/// gives up: past the cap it tries once a second for as long as it runs.
const ACCEPT_RETRY_FIRST: Duration = Duration::from_millis(10);
const ACCEPT_RETRY_LONGEST: Duration = Duration::from_secs(1);
/// Per-client state updates buffered before a slow SSE client is disconnected.
const SSE_QUEUE_CAPACITY: usize = 16;

const STATUS_PATH: &str = "/v1/status";
const EVENTS_PATH: &str = "/v1/events";

/// The broadcast hub: the latest snapshot plus the set of live SSE subscribers.
///
/// Shared (via `Arc`) between the accept loop, every connection thread, and the
/// heartbeat thread. `publish` is the only writer of `latest`.
struct Hub {
    /// The most recent state snapshot pushed through the choke point. Seeded
    /// with `Idle` so a consumer that connects before the first transition
    /// still gets a valid snapshot.
    latest: Mutex<AppStateSnapshot>,
    /// Live SSE connections, each keyed by a unique id so it can remove itself
    /// on disconnect (`Drop`), plus its sender for broadcast.
    subscribers: Mutex<Vec<(usize, Sender<Vec<u8>>)>>,
    next_id: AtomicUsize,
    active_connections: AtomicUsize,
    /// The server's threads running right now (accept, connections, status
    /// heartbeat), so tests can hold the count to what is used.
    threads: AtomicUsize,
    pid: u32,
    read_token: String,
    /// The running app's version ([`Host::app_version`]), read once when the
    /// server starts: every snapshot's `appVersion`.
    app_version: String,
    /// How long a client has to send its request head: [`HEAD_DEADLINE`]
    /// (a test shortens it).
    head_deadline: Duration,
}

impl Hub {
    fn new(pid: u32, read_token: String, app_version: String) -> Self {
        Self {
            latest: Mutex::new(AppStateSnapshot {
                status: AppStatus::Idle,
                error: None,
                updated_at: Utc::now(),
            }),
            subscribers: Mutex::new(Vec::new()),
            next_id: AtomicUsize::new(0),
            active_connections: AtomicUsize::new(0),
            threads: AtomicUsize::new(0),
            pid,
            read_token,
            app_version,
            head_deadline: HEAD_DEADLINE,
        }
    }

    /// Build the wire snapshot from the current cached state, stamping
    /// `updatedAt` with the caller's clock.
    fn build(&self, state: &AppStateSnapshot) -> DictationSnapshot {
        DictationSnapshot::from_state(state, Utc::now(), self.pid, &self.app_version)
    }

    /// Record a new snapshot and broadcast it to every live SSE connection.
    ///
    /// Emits a `state` event on every transition and, only on the matching edge
    /// of the `dictating` boolean, a `dictation.started` / `dictation.stopped`.
    /// Both events of a transition are sent as one channel message so a
    /// consumer sees `state` strictly before the edge event.
    fn publish(&self, state: &AppStateSnapshot) {
        // Lock order (latest, then subscribers) matches `subscribe`, so a
        // mid-connect publish is cleanly serialized against the initial replay:
        // a consumer never misses a transition nor sees a duplicate.
        let mut latest = self.latest.lock().unwrap();
        let was_dictating = dictation_state::is_dictating(&latest.status);
        *latest = state.clone();
        let snapshot = self.build(&latest);
        let now_dictating = snapshot.dictating;

        let mut payload = frame_event("state", &snapshot);
        if now_dictating && !was_dictating {
            payload.extend_from_slice(&frame_event("dictation.started", &snapshot));
        } else if !now_dictating && was_dictating {
            payload.extend_from_slice(&frame_event("dictation.stopped", &snapshot));
        }

        // Never let a slow or abandoned consumer grow memory without bound.
        // A disconnected client can reconnect and receive the latest snapshot.
        self.subscribers
            .lock()
            .unwrap()
            .retain(|(_, tx)| match tx.try_send(payload.clone()) {
                Ok(()) => true,
                Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => false,
            });
    }

    /// The current snapshot as the `/v1/status` JSON body.
    fn status_json(&self) -> String {
        let latest = self.latest.lock().unwrap();
        let snapshot = self.build(&latest);
        serde_json::to_string(&snapshot).unwrap_or_else(|_| "{}".to_string())
    }

    /// A clone of the cached state, for the status-file heartbeat re-write.
    fn latest_state(&self) -> AppStateSnapshot {
        self.latest.lock().unwrap().clone()
    }

    /// Register a new SSE connection. Returns its id, its receiver, and the
    /// framed initial `state` event to send before any live update.
    fn subscribe(&self) -> (usize, Receiver<Vec<u8>>, Vec<u8>) {
        let (tx, rx) = crossbeam_channel::bounded(SSE_QUEUE_CAPACITY);
        // Hold `latest` across the snapshot-and-register so the initial replay
        // and the subscriber registration are atomic w.r.t. `publish`.
        let latest = self.latest.lock().unwrap();
        let initial = frame_event("state", &self.build(&latest));
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.subscribers.lock().unwrap().push((id, tx));
        drop(latest);
        (id, rx, initial)
    }

    fn unsubscribe(&self, id: usize) {
        self.subscribers
            .lock()
            .unwrap()
            .retain(|(sid, _)| *sid != id);
    }

    /// Drop every subscriber sender so blocked connection readers observe a
    /// disconnected channel and EOF their streams promptly (used on shutdown).
    fn disconnect_all(&self) {
        self.subscribers.lock().unwrap().clear();
    }

    fn try_acquire_connection(&self) -> bool {
        self.active_connections
            .try_update(Ordering::AcqRel, Ordering::Relaxed, |count| {
                (count < MAX_CONNECTIONS).then_some(count + 1)
            })
            .is_ok()
    }

    fn release_connection(&self) {
        self.active_connections.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Spawns one of the server's threads, counted in [`Hub::threads`] for as
/// long as it runs.
fn spawn_counted(
    hub: &Arc<Hub>,
    name: &str,
    work: impl FnOnce() + Send + 'static,
) -> std::io::Result<()> {
    struct Running(Arc<Hub>);
    impl Drop for Running {
        fn drop(&mut self) {
            self.0.threads.fetch_sub(1, Ordering::AcqRel);
        }
    }
    hub.threads.fetch_add(1, Ordering::AcqRel);
    let running = Running(hub.clone());
    thread::Builder::new()
        .name(name.to_string())
        .spawn(move || {
            let _running = running;
            work();
        })
        .map(|_| ())
}

/// Frame a snapshot as a single SSE event. Compact JSON has no newlines, so a
/// single `data:` line is always valid.
fn frame_event(event: &str, snapshot: &DictationSnapshot) -> Vec<u8> {
    let data = serde_json::to_string(snapshot).unwrap_or_else(|_| "{}".to_string());
    format!("event: {event}\ndata: {data}\n\n").into_bytes()
}

/// RAII handle for a live SSE subscription: removing it from the hub on drop
/// reaps the connection on any exit path (client disconnect, server shutdown,
/// or a panic in the connection thread).
struct Subscription {
    hub: Arc<Hub>,
    id: usize,
}

impl Drop for Subscription {
    fn drop(&mut self) {
        self.hub.unsubscribe(self.id);
    }
}

/// Releases one of the bounded connection slots on every thread exit path.
struct ConnectionPermit {
    hub: Arc<Hub>,
}

impl Drop for ConnectionPermit {
    fn drop(&mut self) {
        self.hub.release_connection();
    }
}

/// The managed handle to the running server. Held in Tauri state; `publish`
/// feeds it from the choke point and `shutdown` tears it down on exit. Clones
/// share the one server (Tauri state and `core::Core` hold the same one).
#[derive(Clone)]
pub struct DictationServer {
    hub: Arc<Hub>,
    http: HttpServer,
    heartbeat: Arc<Heartbeat>,
    control_path: PathBuf,
    base_url: String,
}

impl DictationServer {
    /// Broadcast a fresh state snapshot to all SSE consumers, and run the
    /// status file's heartbeat while a dictation cycle is under way. Called
    /// from `dictation_state::emit_state_snapshot`, after the status file has
    /// been written with this snapshot.
    pub fn publish(&self, snapshot: &AppStateSnapshot) {
        self.hub.publish(snapshot);
        self.heartbeat.follow();
    }

    /// The loopback origin the server is bound to (for diagnostics).
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// Stop accepting connections, close live SSE streams, and remove the
    /// discovery file. Best-effort and safe to call once at exit.
    pub fn shutdown(&self) {
        self.heartbeat.stop();
        self.http.stop();
        self.hub.disconnect_all();
        if let Err(error) = std::fs::remove_file(&self.control_path) {
            if error.kind() != std::io::ErrorKind::NotFound {
                log::warn!("Could not remove control file on shutdown: {error}");
            }
        }
        log::info!("Dictation-state server shut down");
    }
}

/// The bound listener's address and its stop switch.
#[derive(Clone)]
struct HttpServer {
    addr: SocketAddr,
    shutdown: Arc<AtomicBool>,
}

impl HttpServer {
    /// Stops the accept thread: sets the switch, then wakes the thread out of
    /// `accept` with a connection of its own. Safe to call more than once.
    fn stop(&self) {
        if self.shutdown.swap(true, Ordering::AcqRel) {
            return;
        }
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_secs(1));
    }
}

/// Bind the loopback server and spawn its accept thread. Kept separate from
/// `start` so it can be exercised in tests without a host.
fn spawn_http(hub: Arc<Hub>) -> Result<HttpServer, String> {
    let listener = TcpListener::bind((SERVER_HOST, 0))
        .map_err(|error| format!("could not bind dictation-state server: {error}"))?;
    let addr = listener
        .local_addr()
        .map_err(|error| format!("could not read the dictation-state server's address: {error}"))?;
    let shutdown = Arc::new(AtomicBool::new(false));
    let server = HttpServer {
        addr,
        shutdown: shutdown.clone(),
    };
    let accept_hub = hub.clone();
    spawn_counted(&hub, "dictation-state-server", move || {
        accept_loop(listener, accept_hub, shutdown)
    })
    .map_err(|error| format!("could not spawn dictation-state server thread: {error}"))?;
    Ok(server)
}

/// Accept connections until shutdown, handing each to its own thread. A
/// long-lived SSE connection therefore never blocks `/v1/status` requests.
/// Blocks in `accept` between connections; [`HttpServer::stop`] wakes it.
/// Consecutive failed accepts, and how long to wait after each.
#[derive(Default)]
struct AcceptErrors {
    count: u32,
}

impl AcceptErrors {
    /// Counts a failure and returns the wait before the next try: doubling
    /// from [`ACCEPT_RETRY_FIRST`], capped at [`ACCEPT_RETRY_LONGEST`].
    fn failed(&mut self) -> Duration {
        let wait = ACCEPT_RETRY_FIRST
            .saturating_mul(1u32 << self.count.min(16))
            .min(ACCEPT_RETRY_LONGEST);
        self.count = self.count.saturating_add(1);
        wait
    }

    /// Counts a success; the number of failures before it, if there were
    /// any (the server recovered).
    fn succeeded(&mut self) -> Option<u32> {
        let failed = std::mem::take(&mut self.count);
        (failed > 0).then_some(failed)
    }
}

fn accept_loop(listener: TcpListener, hub: Arc<Hub>, shutdown: Arc<AtomicBool>) {
    let mut errors = AcceptErrors::default();
    for stream in listener.incoming() {
        if shutdown.load(Ordering::Acquire) {
            break;
        }
        let mut stream = match stream {
            Ok(stream) => {
                if let Some(failed) = errors.succeeded() {
                    log::info!("Dictation-state server accepting again after {failed} failures");
                }
                stream
            }
            Err(error) => {
                // Usually a connection that failed before it was accepted
                // (reset by its client); the listener itself is fine. A run
                // of them means it is not: wait longer each time, up to a
                // second, and keep trying for as long as the server runs.
                if errors.count == 0 {
                    log::warn!("Dictation-state server accept failing: {error}");
                }
                thread::sleep(errors.failed());
                continue;
            }
        };
        if !hub.try_acquire_connection() {
            // Read what the client already sent (briefly: this is the accept
            // thread), so the answer is not lost to a reset.
            let _ = stream.set_read_timeout(Some(BUSY_LINGER));
            let _ = drain(&mut stream, BUSY_LINGER);
            let _ = stream.set_write_timeout(Some(BUSY_LINGER));
            let _ = respond_and_close(
                &mut stream,
                503,
                "Service Unavailable",
                TEXT,
                "Service Unavailable",
                BUSY_LINGER,
            );
            continue;
        }
        let permit_hub = hub.clone();
        let connection_hub = hub.clone();
        if let Err(error) = spawn_counted(&hub, "dictation-state-conn", move || {
            let _permit = ConnectionPermit { hub: permit_hub };
            handle_connection(stream, connection_hub);
        }) {
            // The closure never ran, so its permit guard released the slot
            // when it was dropped.
            log::warn!("Could not spawn dictation-state connection thread: {error}");
        }
    }
    log::info!("Dictation-state server accept loop stopped");
}

const TEXT: &str = "text/plain; charset=UTF-8";

/// What the server reads of a request: its method, its target (path and
/// query) and its `Authorization` header.
#[derive(Debug, PartialEq, Eq)]
struct RequestHead {
    method: String,
    target: String,
    authorization: Option<String>,
}

/// Reads the request line and headers from `stream`, within `limit`
/// ([`HEAD_DEADLINE`]) in all.
fn read_head(stream: &mut TcpStream, limit: Duration) -> Option<RequestHead> {
    let deadline = std::time::Instant::now() + limit;
    let mut timed = TimedReader { stream, deadline };
    read_head_from(&mut timed)
}

/// Reads from a stream until a deadline: each read may block only for the
/// time left.
struct TimedReader<'a> {
    stream: &'a mut TcpStream,
    deadline: std::time::Instant,
}

impl Read for TimedReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let left = self
            .deadline
            .saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        self.stream.set_read_timeout(Some(left))?;
        self.stream.read(buf)
    }
}

/// The end of the request head: the blank line, with CRLF line ends or bare
/// LF ones (as tiny_http accepted).
fn head_end(head: &[u8]) -> Option<usize> {
    let crlf = head.windows(4).position(|window| window == b"\r\n\r\n");
    let lf = head.windows(2).position(|window| window == b"\n\n");
    match (crlf, lf) {
        (Some(crlf), Some(lf)) => Some(crlf.min(lf)),
        (crlf, lf) => crlf.or(lf),
    }
}

/// Reads the request line and headers, up to the blank line. None when the
/// client sent something that is not an HTTP request, too much of it, or
/// nothing in time.
fn read_head_from(stream: &mut impl Read) -> Option<RequestHead> {
    let mut head = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    let end = loop {
        if let Some(end) = head_end(&head) {
            if end > MAX_REQUEST_HEAD {
                return None;
            }
            break end;
        }
        if head.len() > MAX_REQUEST_HEAD {
            return None;
        }
        let read = stream.read(&mut chunk).ok()?;
        if read == 0 {
            return None;
        }
        head.extend_from_slice(&chunk[..read]);
    };
    parse_head(std::str::from_utf8(&head[..end]).ok()?)
}

fn parse_head(head: &str) -> Option<RequestHead> {
    let mut lines = head
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line));
    let mut request_line = lines.next()?.split(' ');
    let method = request_line.next()?.to_string();
    let target = request_line.next()?.to_string();
    if !request_line.next()?.starts_with("HTTP/") {
        return None;
    }
    let authorization = lines.find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.trim()
            .eq_ignore_ascii_case("authorization")
            .then(|| value.trim().to_string())
    });
    Some(RequestHead {
        method,
        target,
        authorization,
    })
}

/// Writes a whole response and closes the connection cleanly.
fn respond(
    stream: &mut TcpStream,
    code: u16,
    reason: &str,
    content_type: &str,
    body: &str,
) -> std::io::Result<()> {
    respond_and_close(stream, code, reason, content_type, body, LINGER)
}

/// [`respond`], reading what the client still sends for up to `linger`
/// after the response, so the close is not a reset.
fn respond_and_close(
    stream: &mut TcpStream,
    code: u16,
    reason: &str,
    content_type: &str,
    body: &str,
    linger: Duration,
) -> std::io::Result<()> {
    let response = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    write_flush(stream, response.as_bytes())?;
    stream.shutdown(Shutdown::Write)?;
    drain(stream, linger)
}

/// Reads and drops what the client sends, until it closes, [`LINGER_BYTES`]
/// have come, or `linger` has passed.
fn drain(stream: &mut TcpStream, linger: Duration) -> std::io::Result<()> {
    let mut timed = TimedReader {
        stream,
        deadline: std::time::Instant::now() + linger,
    };
    let mut chunk = [0u8; 4096];
    let mut total = 0;
    while total < LINGER_BYTES {
        match timed.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(read) => total += read,
        }
    }
    Ok(())
}

/// Route one connection's request. Every route requires the read token.
fn handle_connection(mut stream: TcpStream, hub: Arc<Hub>) {
    let _ = stream.set_write_timeout(Some(WRITE_TIMEOUT));
    let Some(request) = read_head(&mut stream, hub.head_deadline) else {
        let _ = respond(&mut stream, 400, "Bad Request", TEXT, "Bad Request");
        return;
    };
    let authorized = request_token(&request)
        .map(|token| token == hub.read_token)
        .unwrap_or(false);

    // Strip any query string before matching the path.
    let path = request.target.split('?').next().unwrap_or("");
    let is_get = request.method == "GET";

    if is_get && (path == STATUS_PATH || path == EVENTS_PATH) && !authorized {
        let _ = respond(&mut stream, 401, "Unauthorized", TEXT, "Unauthorized");
    } else if is_get && path == STATUS_PATH {
        let _ = respond(
            &mut stream,
            200,
            "OK",
            "application/json",
            &hub.status_json(),
        );
    } else if is_get && path == EVENTS_PATH {
        serve_events(stream, hub);
    } else {
        let _ = respond(&mut stream, 404, "Not Found", TEXT, "Not Found");
    }
}

/// Open an SSE stream.
///
/// With no `Content-Length` and no chunked encoding, the body is delimited by
/// connection close, which is exactly the SSE lifecycle: the stream stays open
/// until Scribe exits or the consumer disconnects. Each frame is flushed as it
/// is written, so small events reach the consumer at once.
fn serve_events(mut stream: TcpStream, hub: Arc<Hub>) {
    let (id, rx, initial) = hub.subscribe();
    // Reaps the subscription on every exit path.
    let _subscription = Subscription {
        hub: hub.clone(),
        id,
    };

    let head = concat!(
        "HTTP/1.1 200 OK\r\n",
        "Content-Type: text/event-stream\r\n",
        "Cache-Control: no-cache\r\n",
        "Connection: keep-alive\r\n",
        // Defeat any intermediary's response buffering; harmless direct.
        "X-Accel-Buffering: no\r\n",
        "\r\n",
    );
    if write_flush(&mut stream, head.as_bytes()).is_err() {
        return;
    }

    // Replay the current snapshot immediately, then stream every subsequent
    // event, emitting a comment ping on idle so the connection keeps proving
    // itself alive and a broken pipe is noticed within one ping interval.
    let mut frame = initial;
    loop {
        if write_flush(&mut stream, &frame).is_err() {
            return; // consumer disconnected
        }
        frame = match rx.recv_timeout(PING_INTERVAL) {
            Ok(bytes) => bytes,
            Err(RecvTimeoutError::Timeout) => b": ping\n\n".to_vec(),
            Err(RecvTimeoutError::Disconnected) => return, // server shut down
        };
    }
}

fn write_flush<W: Write>(writer: &mut W, bytes: &[u8]) -> std::io::Result<()> {
    writer.write_all(bytes)?;
    writer.flush()
}

/// Extract the read token from `Authorization: Bearer <token>` (primary) or a
/// `?token=<token>` query parameter (fallback for browser `EventSource`).
fn request_token(request: &RequestHead) -> Option<String> {
    if let Some(value) = &request.authorization {
        let token = value
            .strip_prefix("Bearer ")
            .or_else(|| value.strip_prefix("bearer "));
        if let Some(token) = token {
            return Some(token.trim().to_string());
        }
    }
    let query = request.target.split_once('?').map(|(_, q)| q)?;
    query
        .split('&')
        .find_map(|pair| pair.strip_prefix("token=").map(|token| token.to_string()))
}

/// The discovery-file payload written to `~/.scribe/control.json`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ControlFile {
    schema_version: u32,
    app: &'static str,
    app_version: String,
    pid: u32,
    transport: &'static str,
    base_url: String,
    endpoints: Endpoints,
    read_token: String,
    updated_at: DateTime<Utc>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Endpoints {
    status: &'static str,
    events: &'static str,
}

/// Resolve the discovery-file path: `~/.scribe/control.json` for stable, and
/// `control.dev.json` for the Dev flavor so the two can run side by side without
/// clobbering each other. Creates `~/.scribe/` if needed.
fn control_file_path(host: &dyn Host) -> Result<PathBuf, String> {
    let home = host
        .paths()
        .home_dir()
        .ok_or_else(|| "could not resolve home dir: no home folder".to_string())?;
    let dir = home.join(".scribe");
    std::fs::create_dir_all(&dir)
        .map_err(|error| format!("could not create ~/.scribe: {error}"))?;
    restrict_directory_permissions(&dir)?;
    let name = if host.flavor().is_dev() {
        "control.dev.json"
    } else {
        "control.json"
    };
    Ok(dir.join(name))
}

/// Atomically write the discovery file (temp + rename), then best-effort lock it
/// down to the owner on Unix. `app_version` is the host's
/// [`Host::app_version`].
fn write_control_file(
    path: &Path,
    base_url: &str,
    read_token: &str,
    pid: u32,
    app_version: &str,
) -> Result<(), String> {
    let payload = ControlFile {
        schema_version: CONTROL_SCHEMA_VERSION,
        app: dictation_state::APP_NAME,
        app_version: app_version.to_string(),
        pid,
        transport: "http-sse",
        base_url: base_url.to_string(),
        endpoints: Endpoints {
            status: STATUS_PATH,
            events: EVENTS_PATH,
        },
        read_token: read_token.to_string(),
        updated_at: Utc::now(),
    };
    let json = serde_json::to_vec_pretty(&payload)
        .map_err(|error| format!("could not serialize control file: {error}"))?;
    let staging = path.with_extension(format!("json.{pid}.tmp"));
    std::fs::write(&staging, &json)
        .map_err(|error| format!("could not stage control file: {error}"))?;
    if let Err(error) = std::fs::rename(&staging, path) {
        let _ = std::fs::remove_file(&staging);
        return Err(format!("could not finalize control file: {error}"));
    }
    restrict_file_permissions(path)?;
    Ok(())
}

#[cfg(unix)]
fn restrict_file_permissions(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        .map_err(|error| format!("could not restrict control file permissions: {error}"))
}

#[cfg(unix)]
fn restrict_directory_permissions(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
        .map_err(|error| format!("could not restrict control directory permissions: {error}"))
}

#[cfg(windows)]
fn restrict_file_permissions(path: &Path) -> Result<(), String> {
    restrict_windows_acl(path, "control file")
}

#[cfg(windows)]
fn restrict_directory_permissions(path: &Path) -> Result<(), String> {
    restrict_windows_acl(path, "control directory")
}

/// Replace inherited Windows permissions with full control for the owner,
/// Local System, and local administrators. The protected DACL prevents a broad
/// parent-directory grant from exposing the discovery token to another user.
#[cfg(windows)]
fn restrict_windows_acl(path: &Path, description: &str) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows::Win32::Security::{
        SetFileSecurityW, DACL_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
        PSECURITY_DESCRIPTOR,
    };

    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            w!("D:P(A;;FA;;;OW)(A;;FA;;;SY)(A;;FA;;;BA)"),
            SDDL_REVISION_1,
            &mut descriptor,
            None,
        )
        .map_err(|error| format!("could not build {description} ACL: {error}"))?;
    }

    let wide_path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let result = unsafe {
        SetFileSecurityW(
            PCWSTR(wide_path.as_ptr()),
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            descriptor,
        )
    };
    unsafe {
        let _ = LocalFree(HLOCAL(descriptor.0));
    }
    result
        .ok()
        .map_err(|error| format!("could not restrict {description} permissions: {error}"))
}

#[cfg(not(any(unix, windows)))]
fn restrict_file_permissions(_path: &Path) -> Result<(), String> {
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn restrict_directory_permissions(_path: &Path) -> Result<(), String> {
    Ok(())
}

/// The status file's heartbeat: while a dictation cycle is under way, a
/// thread re-writes the file every `interval` so its `updatedAt` stays fresh
/// during a long recording. At idle there is no thread and no write; the
/// file changes only with the state (`dictation_state::publish_snapshot`).
struct Heartbeat {
    host: Arc<dyn Host>,
    hub: Arc<Hub>,
    interval: Duration,
    /// The running thread's line: dropping it ends the thread at once.
    running: Mutex<Option<Sender<()>>>,
    stopped: AtomicBool,
}

impl Heartbeat {
    fn new(host: Arc<dyn Host>, hub: Arc<Hub>, interval: Duration) -> Self {
        Self {
            host,
            hub,
            interval,
            running: Mutex::new(None),
            stopped: AtomicBool::new(false),
        }
    }

    /// Starts the thread when a dictation cycle begins and ends it when the
    /// cycle is over. Reads the hub's latest state under its own lock, so two
    /// states published at once from two threads leave it following the one
    /// that came last.
    fn follow(&self) {
        let mut running = self.running.lock().unwrap();
        let busy = dictation_state::is_busy(&self.hub.latest_state().status);
        if !busy || self.stopped.load(Ordering::Acquire) {
            // Dropping the sender wakes the thread, which ends.
            running.take();
            return;
        }
        if running.is_some() {
            return;
        }
        let (sender, stop) = crossbeam_channel::bounded::<()>(0);
        let host = self.host.clone();
        let hub = self.hub.clone();
        let interval = self.interval;
        let spawned = spawn_counted(&self.hub, "dictation-status-heartbeat", move || {
            // Blocks until the next beat or until the cycle ends.
            while let Err(RecvTimeoutError::Timeout) = stop.recv_timeout(interval) {
                // The cycle may have ended a moment ago (`follow` is about
                // to end this thread): nothing to keep fresh then.
                let state = hub.latest_state();
                if dictation_state::is_busy(&state.status) {
                    // Refresh, never overwrite: a newer state written
                    // meanwhile stays (`status_file::refresh`).
                    crate::status_file::refresh(host.as_ref(), &state);
                }
            }
        });
        match spawned {
            Ok(()) => *running = Some(sender),
            Err(error) => log::warn!("Could not start the status file heartbeat: {error}"),
        }
    }

    /// Ends the thread for good (at shutdown).
    fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        self.running.lock().unwrap().take();
    }
}

/// Stand up the dictation-state server: bind the loopback port, start the accept
/// thread, and publish the discovery file. Called once from the shell's setup.
/// The status file's heartbeat keeps the host, so it is shared.
pub fn start(host: Arc<dyn Host>) -> Result<DictationServer, String> {
    start_with(host, STATUS_FILE_HEARTBEAT)
}

fn start_with(host: Arc<dyn Host>, heartbeat: Duration) -> Result<DictationServer, String> {
    let pid = std::process::id();
    let read_token = uuid::Uuid::new_v4().to_string();
    let app_version = host.app_version();
    let hub = Arc::new(Hub::new(pid, read_token.clone(), app_version.clone()));

    let http = spawn_http(hub.clone())?;
    let base_url = format!("http://{}", http.addr);

    let control_path = match control_file_path(host.as_ref()).and_then(|path| {
        write_control_file(&path, &base_url, &read_token, pid, &app_version).map(|()| path)
    }) {
        Ok(path) => path,
        Err(error) => {
            http.stop();
            return Err(error);
        }
    };

    let heartbeat = Arc::new(Heartbeat::new(host, hub.clone(), heartbeat));

    log::info!("Dictation-state server listening on {base_url}");
    Ok(DictationServer {
        hub,
        http,
        heartbeat,
        control_path,
        base_url,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    /// A Dev build's version: not the engine crate's `CARGO_PKG_VERSION`.
    const DEV_VERSION: &str = "0.16.4-57";

    fn recording(now: DateTime<Utc>) -> AppStateSnapshot {
        AppStateSnapshot {
            status: AppStatus::Recording,
            error: None,
            updated_at: now,
        }
    }

    fn idle(now: DateTime<Utc>) -> AppStateSnapshot {
        AppStateSnapshot {
            status: AppStatus::Idle,
            error: None,
            updated_at: now,
        }
    }

    /// Bind a server backed by a fresh hub and return (base_url, token, hub,
    /// server) for a test to drive.
    fn test_server() -> (String, String, Arc<Hub>, HttpServer) {
        let token = "test-token-1234".to_string();
        let hub = Arc::new(Hub::new(4242, token.clone(), DEV_VERSION.to_string()));
        let server = spawn_http(hub.clone()).expect("bind test server");
        (format!("http://{}", server.addr), token, hub, server)
    }

    /// Waits up to five seconds for `hub` to run `count` threads, and
    /// returns how many it runs.
    fn threads_settle(hub: &Hub, count: usize) -> usize {
        let started = std::time::Instant::now();
        while hub.threads.load(Ordering::Acquire) != count
            && started.elapsed() < Duration::from_secs(5)
        {
            thread::sleep(Duration::from_millis(5));
        }
        hub.threads.load(Ordering::Acquire)
    }

    /// At idle the server runs one thread, blocked in `accept`; a status
    /// request runs one more only while it is answered, an SSE stream one for
    /// as long as it is open, and stopping ends them all.
    #[test]
    fn the_server_runs_only_the_threads_it_uses() {
        let (base, token, hub, server) = test_server();
        assert_eq!(threads_settle(&hub, 1), 1, "threads at idle");

        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap();
        for _ in 0..3 {
            let ok = client
                .get(format!("{base}{STATUS_PATH}"))
                .header("Authorization", format!("Bearer {token}"))
                .send()
                .unwrap();
            assert_eq!(ok.status().as_u16(), 200);
        }
        assert_eq!(threads_settle(&hub, 1), 1, "after status requests");

        let mut stream = client
            .get(format!("{base}{EVENTS_PATH}"))
            .header("Authorization", format!("Bearer {token}"))
            .send()
            .unwrap();
        let _initial = read_available(&mut stream);
        assert_eq!(threads_settle(&hub, 2), 2, "with one SSE stream open");

        server.stop();
        hub.disconnect_all();
        drop(stream);
        assert_eq!(threads_settle(&hub, 0), 0, "after stopping");
        // The port is closed once the accept thread is gone.
        assert!(TcpStream::connect_timeout(&server.addr, Duration::from_secs(1)).is_err());
    }

    /// Requests the server cannot read are refused and routes it does not
    /// serve are 404, with or without the token.
    #[test]
    fn malformed_requests_and_unknown_routes_are_refused() {
        let (base, token, _hub, server) = test_server();
        let client = reqwest::blocking::Client::new();
        let missing = client
            .get(format!("{base}/v1/nope"))
            .header("Authorization", format!("Bearer {token}"))
            .send()
            .unwrap();
        assert_eq!(missing.status().as_u16(), 404);
        let post = client
            .post(format!("{base}{STATUS_PATH}"))
            .header("Authorization", format!("Bearer {token}"))
            .send()
            .unwrap();
        assert_eq!(post.status().as_u16(), 404);

        let mut raw = TcpStream::connect(server.addr).unwrap();
        raw.write_all(b"not http at all\r\n\r\n").unwrap();
        let mut answer = String::new();
        raw.read_to_string(&mut answer).unwrap();
        assert!(answer.starts_with("HTTP/1.1 400 "), "{answer}");
        server.stop();
    }

    /// A client that sends its head too slowly is answered 400 after the
    /// overall deadline, not held for longer; a refusal that leaves a body
    /// unread still reaches the client as the status, not a reset.
    #[test]
    fn slow_heads_time_out_and_refusals_arrive_whole() {
        let mut hub = Hub::new(4242, "token".to_string(), DEV_VERSION.to_string());
        assert_eq!(hub.head_deadline, Duration::from_secs(5), "as shipped");
        hub.head_deadline = Duration::from_millis(500);
        let hub = Arc::new(hub);
        let server = spawn_http(hub.clone()).expect("bind test server");
        let base = format!("http://{}", server.addr);

        // A client that never finishes its head is answered 400 (without
        // the deadline this read would wait for ever), after the deadline:
        // the bound (4 s, room for a busy runner) tells it from the 5 s of
        // a deadline that is not the hub's. The clock starts before the
        // connection, since the deadline starts when the server accepts it.
        let sent = std::time::Instant::now();
        let mut slow = TcpStream::connect(server.addr).unwrap();
        slow.write_all(b"GET /v1/status HTTP/1.1\r\n").unwrap();
        let mut answer = String::new();
        slow.read_to_string(&mut answer).unwrap();
        let took = sent.elapsed();
        assert!(answer.starts_with("HTTP/1.1 400 "), "{answer}");
        assert!(
            (hub.head_deadline..Duration::from_secs(4)).contains(&took),
            "answered after {took:?}"
        );

        // A large body the server never reads, on a refused request.
        let client = reqwest::blocking::Client::new();
        let refused = client
            .post(format!("{base}{STATUS_PATH}"))
            .body(vec![b'x'; 32 * 1024])
            .send()
            .unwrap();
        assert_eq!(refused.status().as_u16(), 404);
        assert_eq!(threads_settle(&hub, 1), 1);
        server.stop();
    }

    /// Failed accepts wait longer each time up to a second, never give up,
    /// and start over once one succeeds.
    #[test]
    fn accept_failures_back_off_and_never_stop() {
        let mut errors = AcceptErrors::default();
        assert_eq!(errors.succeeded(), None);
        let waits: Vec<_> = (0..10_000).map(|_| errors.failed()).collect();
        assert_eq!(waits[0], ACCEPT_RETRY_FIRST);
        assert!(waits.windows(2).all(|pair| pair[0] <= pair[1]));
        assert_eq!(waits[9_999], ACCEPT_RETRY_LONGEST);
        assert_eq!(errors.succeeded(), Some(10_000));
        assert_eq!(errors.failed(), ACCEPT_RETRY_FIRST);
    }

    #[test]
    fn the_request_head_is_parsed() {
        let head = parse_head(
            "GET /v1/status?token=abc HTTP/1.1\r\nHost: x\r\nauthorization:  Bearer tok \r\nAccept: */*",
        )
        .unwrap();
        assert_eq!(head.method, "GET");
        assert_eq!(head.target, "/v1/status?token=abc");
        assert_eq!(head.authorization.as_deref(), Some("Bearer tok"));
        assert_eq!(request_token(&head).as_deref(), Some("tok"));

        let query_only = parse_head("GET /v1/events?a=1&token=xyz HTTP/1.1").unwrap();
        assert_eq!(request_token(&query_only).as_deref(), Some("xyz"));
        assert!(parse_head("GET /v1/status").is_none());
        assert!(parse_head("").is_none());

        // A head larger than the limit is refused.
        let huge = format!(
            "GET / HTTP/1.1\r\nX: {}\r\n\r\n",
            "a".repeat(MAX_REQUEST_HEAD)
        );
        assert!(read_head_from(&mut huge.as_bytes()).is_none());

        // Bare LF line ends, as tiny_http took them.
        let lf =
            read_head_from(&mut &b"GET /v1/status HTTP/1.1\nAuthorization: Bearer tok\n\n"[..])
                .unwrap();
        assert_eq!(lf.target, "/v1/status");
        assert_eq!(request_token(&lf).as_deref(), Some("tok"));
    }

    /// The status file is written on each state change at once, re-written
    /// on the heartbeat only while a dictation cycle is under way, and not at
    /// all at idle; the heartbeat's thread exists only during the cycle.
    #[test]
    fn the_status_file_is_written_at_idle_only_when_the_state_changes() {
        use crate::host::Flavor;
        let root = tempfile::tempdir().unwrap();
        let host = host_with_home(root.path(), Flavor::Stable, Some(root.path().join("home")));
        let beat = Duration::from_millis(40);
        let server = start_with(host.clone(), beat).unwrap();
        let file = root.path().join("cache").join("status.json");
        let read = || std::fs::read_to_string(&file).unwrap();
        // What `dictation_state::publish_snapshot` does for each new state.
        let change = |state: AppStateSnapshot| {
            crate::status_file::publish(host.as_ref(), &state);
            server.publish(&state);
        };

        // Startup writes Idle once (the shells call `publish_idle`).
        crate::status_file::publish_idle(host.as_ref());
        let at_start = read();
        assert_eq!(threads_settle(&server.hub, 1), 1, "threads at idle");
        thread::sleep(beat * 10);
        assert_eq!(read(), at_start, "the file was written at idle");

        // A dictation: the new state is in the file at once, then kept fresh.
        change(recording(Utc::now()));
        let recording_file = read();
        assert!(recording_file.contains("\"Recording\""), "{recording_file}");
        assert_eq!(threads_settle(&server.hub, 2), 2, "heartbeat thread");
        let started = std::time::Instant::now();
        while read() == recording_file && started.elapsed() < Duration::from_secs(5) {
            thread::sleep(Duration::from_millis(5));
        }
        let refreshed = read();
        assert_ne!(refreshed, recording_file, "no heartbeat while recording");
        assert!(refreshed.contains("\"Recording\""), "{refreshed}");

        // Back to idle: written at once, then never again; the heartbeat's
        // thread ends.
        change(idle(Utc::now()));
        assert!(read().contains("\"Idle\""));
        assert_eq!(threads_settle(&server.hub, 1), 1, "threads back at idle");
        let at_idle = read();
        thread::sleep(beat * 10);
        assert_eq!(read(), at_idle, "the file was written at idle");

        server.shutdown();
        assert_eq!(threads_settle(&server.hub, 0), 0, "threads after shutdown");
    }

    #[test]
    fn status_requires_a_valid_token() {
        let (base, token, _hub, shutdown) = test_server();
        let client = reqwest::blocking::Client::new();

        let missing = client.get(format!("{base}{STATUS_PATH}")).send().unwrap();
        assert_eq!(missing.status().as_u16(), 401);

        let wrong = client
            .get(format!("{base}{STATUS_PATH}"))
            .header("Authorization", "Bearer nope")
            .send()
            .unwrap();
        assert_eq!(wrong.status().as_u16(), 401);

        let ok = client
            .get(format!("{base}{STATUS_PATH}"))
            .header("Authorization", format!("Bearer {token}"))
            .send()
            .unwrap();
        assert_eq!(ok.status().as_u16(), 200);
        shutdown.stop();
    }

    #[test]
    fn status_serves_the_current_snapshot() {
        let (base, token, hub, shutdown) = test_server();
        hub.publish(&recording(Utc::now()));

        let client = reqwest::blocking::Client::new();
        let text = client
            .get(format!("{base}{STATUS_PATH}"))
            .header("Authorization", format!("Bearer {token}"))
            .send()
            .unwrap()
            .text()
            .unwrap();
        let body: serde_json::Value = serde_json::from_str(&text).unwrap();

        assert_eq!(body["schemaVersion"], 1);
        assert_eq!(body["app"], "scribe");
        assert_eq!(body["appVersion"], DEV_VERSION);
        assert_eq!(body["status"], "Recording");
        assert_eq!(body["dictating"], true);
        assert_eq!(body["busy"], true);
        assert_eq!(body["pid"], 4242);
        shutdown.stop();
    }

    #[test]
    fn status_token_accepted_via_query_fallback() {
        let (base, token, _hub, shutdown) = test_server();
        let client = reqwest::blocking::Client::new();
        let ok = client
            .get(format!("{base}{STATUS_PATH}?token={token}"))
            .send()
            .unwrap();
        assert_eq!(ok.status().as_u16(), 200);
        shutdown.stop();
    }

    #[test]
    fn events_replays_initial_snapshot_then_streams_a_transition() {
        let (base, token, hub, shutdown) = test_server();
        // Seed a known starting state before anyone connects.
        hub.publish(&idle(Utc::now()));

        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap();
        let mut stream = client
            .get(format!("{base}{EVENTS_PATH}"))
            .header("Authorization", format!("Bearer {token}"))
            .send()
            .unwrap();
        assert_eq!(stream.status().as_u16(), 200);
        assert_eq!(
            stream
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok()),
            Some("text/event-stream")
        );

        // The initial replay must be a `state` event carrying the current
        // (Idle) snapshot, delivered without a separate query.
        let initial = read_available(&mut stream);
        assert!(initial.contains("event: state"), "got: {initial}");
        assert!(initial.contains("\"status\":\"Idle\""), "got: {initial}");
        assert!(
            initial.contains(&format!("\"appVersion\":\"{DEV_VERSION}\"")),
            "got: {initial}"
        );

        // A live transition into Recording must push `state` then the
        // `dictation.started` edge event, in that order.
        hub.publish(&recording(Utc::now()));
        let update = read_available(&mut stream);
        assert!(update.contains("event: state"), "got: {update}");
        assert!(update.contains("event: dictation.started"), "got: {update}");
        assert!(update.contains("\"dictating\":true"), "got: {update}");
        assert_eq!(
            update
                .matches(&format!("\"appVersion\":\"{DEV_VERSION}\""))
                .count(),
            2,
            "both events carry the app's version: {update}"
        );
        let state_at = update.find("event: state").unwrap();
        let edge_at = update.find("event: dictation.started").unwrap();
        assert!(state_at < edge_at, "state must precede the edge event");

        shutdown.stop();
        hub.disconnect_all();
    }

    #[test]
    fn events_edge_fires_only_on_the_dictating_boundary() {
        let (base, token, hub, shutdown) = test_server();
        hub.publish(&recording(Utc::now()));

        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap();
        let mut stream = client
            .get(format!("{base}{EVENTS_PATH}"))
            .header("Authorization", format!("Bearer {token}"))
            .send()
            .unwrap();
        let _initial = read_available(&mut stream);

        // Recording -> Stopping keeps `dictating` true: only a `state` event,
        // no edge event.
        hub.publish(&AppStateSnapshot {
            status: AppStatus::Stopping,
            error: None,
            updated_at: Utc::now(),
        });
        let update = read_available(&mut stream);
        assert!(update.contains("event: state"), "got: {update}");
        assert!(
            !update.contains("dictation.started") && !update.contains("dictation.stopped"),
            "no edge event expected when dictating stays true: {update}"
        );

        shutdown.stop();
        hub.disconnect_all();
    }

    #[test]
    fn slow_sse_subscribers_are_bounded_and_disconnected() {
        let hub = Hub::new(4242, "token".to_string(), DEV_VERSION.to_string());
        let (_id, receiver, _initial) = hub.subscribe();

        for _ in 0..=SSE_QUEUE_CAPACITY {
            hub.publish(&recording(Utc::now()));
        }

        assert_eq!(receiver.len(), SSE_QUEUE_CAPACITY);
        assert!(hub.subscribers.lock().unwrap().is_empty());
    }

    #[test]
    fn connection_slots_enforce_the_limit_and_can_be_reused() {
        let hub = Hub::new(4242, "token".to_string(), DEV_VERSION.to_string());
        for _ in 0..MAX_CONNECTIONS {
            assert!(hub.try_acquire_connection());
        }
        assert!(!hub.try_acquire_connection());

        hub.release_connection();
        assert!(hub.try_acquire_connection());
    }

    #[cfg(unix)]
    #[test]
    fn control_paths_are_owner_only_on_unix() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("scribe-acl-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        restrict_directory_permissions(&dir).unwrap();
        let file = dir.join("control.json");
        std::fs::write(&file, "{}").unwrap();
        restrict_file_permissions(&file).unwrap();

        assert_eq!(
            std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn host_with_home(
        root: &Path,
        flavor: crate::host::Flavor,
        home: Option<PathBuf>,
    ) -> Arc<crate::host::RecordingHost> {
        Arc::new(
            crate::host::RecordingHost::new(
                crate::paths::Paths::from_parts(
                    root.join("data"),
                    root.join("cache"),
                    root.join("logs"),
                    None,
                    home,
                ),
                flavor,
            )
            .with_app_version(DEV_VERSION),
        )
    }

    /// The discovery file's name follows the host's flavour and its folder is
    /// the host's home, with no Tauri app.
    #[test]
    fn start_with_publishes_the_discovery_file_under_the_hosts_home() {
        use crate::host::Flavor;
        for (flavor, name) in [
            (Flavor::Stable, "control.json"),
            (Flavor::Dev, "control.dev.json"),
        ] {
            let root = tempfile::tempdir().unwrap();
            let host = host_with_home(root.path(), flavor, Some(root.path().join("home")));
            let server = start(host.clone()).unwrap();
            let file = root.path().join("home").join(".scribe").join(name);
            let value: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
            assert_eq!(value["baseUrl"], server.base_url());
            assert_eq!(value["pid"], std::process::id());
            // The host's version, which a Dev build overrides, not the
            // engine crate's.
            assert_eq!(value["appVersion"], DEV_VERSION);
            // The server's own snapshots carry the same version.
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&server.hub.status_json()).unwrap()
                    ["appVersion"],
                DEV_VERSION
            );
            assert!(host.calls().is_empty());
            server.shutdown();
            assert!(!file.exists(), "shutdown removes the discovery file");
            assert!(host.events().is_empty());
        }
    }

    #[test]
    fn start_with_fails_without_a_home_folder() {
        let root = tempfile::tempdir().unwrap();
        let host = host_with_home(root.path(), crate::host::Flavor::Stable, None);
        let error = start(host).err().expect("no home folder, no server");
        assert!(error.contains("could not resolve home dir"), "{error}");
    }

    #[cfg(windows)]
    #[test]
    fn control_paths_have_protected_dacls_on_windows() {
        let dir = std::env::temp_dir().join(format!("scribe-acl-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        restrict_directory_permissions(&dir).unwrap();
        let file = dir.join("control.json");
        std::fs::write(&file, "{}").unwrap();
        restrict_file_permissions(&file).unwrap();

        assert!(windows_dacl_is_protected(&dir).unwrap());
        assert!(windows_dacl_is_protected(&file).unwrap());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Read one chunk of bytes from a streaming response into a String. The
    /// server writes each event as its own frame and flushes, so a single read
    /// returns a whole event (or events) frame.
    fn read_available(stream: &mut reqwest::blocking::Response) -> String {
        let mut buf = [0u8; 4096];
        let n = stream.read(&mut buf).expect("read sse chunk");
        String::from_utf8_lossy(&buf[..n]).to_string()
    }

    #[cfg(windows)]
    fn windows_dacl_is_protected(path: &Path) -> Result<bool, String> {
        use std::os::windows::ffi::OsStrExt;
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::{LocalFree, HLOCAL};
        use windows::Win32::Security::Authorization::{GetNamedSecurityInfoW, SE_FILE_OBJECT};
        use windows::Win32::Security::{
            GetSecurityDescriptorControl, DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
            SE_DACL_PROTECTED,
        };

        let wide_path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        let status = unsafe {
            GetNamedSecurityInfoW(
                PCWSTR(wide_path.as_ptr()),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                None,
                None,
                None,
                None,
                &mut descriptor,
            )
        };
        status
            .ok()
            .map_err(|error| format!("could not read test ACL: {error}"))?;

        let mut control = 0u16;
        let mut revision = 0u32;
        let result =
            unsafe { GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) };
        unsafe {
            let _ = LocalFree(HLOCAL(descriptor.0));
        }
        result.map_err(|error| format!("could not inspect test ACL: {error}"))?;
        Ok(control & SE_DACL_PROTECTED.0 != 0)
    }
}
