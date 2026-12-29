//! The real Scribe (its engine, without a window) behind its real pipe, with
//! the real program and with clients that don't behave. Each test has a
//! Scribe of its own in a temporary folder, on a pipe of its own, so none of
//! them reaches an installed Scribe.
//!
//! What the tools answer is tested in `scribe-core` (`assistants/tests.rs`).
#![cfg(windows)]

mod common;
#[path = "common/pipe.rs"]
mod pipe;

use std::any::Any;
use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::process::Command;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::{Duration, Instant};

use chrono::Utc;
use common::{error_text, unused_copy, Assistant};
use pipe::{create, scribes_descriptor, this_account};
use scribe_assistant_wire::{
    pipe_name, to_line, Call, Request, Response, ToolError, ABOUT, ANSWER_TIMEOUT,
    MAX_REQUEST_BYTES, PROTOCOL, SEND_TIMEOUT,
};
use scribe_core::{
    assistants::{self, Level},
    backend::BackendState,
    core::{Core, CoreCell, CoreParts},
    data_hygiene::DataDirs,
    db::Database,
    dictation_worker::DictationWorker,
    host::{Flavor, Host, RecordingHost},
    hotkeys::HotkeyRuntimeState,
    note_sync::NoteSyncWorker,
    paths::Paths,
    replacements_file::ReplacementStore,
    speech_engine::measurements_path,
    transcript::Transcript,
    whisper_server::WarmTranscriber,
};
use serde_json::{json, Value};
use tokio::net::windows::named_pipe::ServerOptions;
use windows::core::{HSTRING, PWSTR};
use windows::Win32::Foundation::{
    LocalFree, ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, HANDLE, HLOCAL,
};
use windows::Win32::Security::Authorization::{
    ConvertSecurityDescriptorToStringSecurityDescriptorW,
    ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1,
    SE_KERNEL_OBJECT,
};
use windows::Win32::Security::{
    ImpersonateLoggedOnUser, LogonUserW, RevertToSelf, DACL_SECURITY_INFORMATION,
    LOGON32_LOGON_NETWORK, LOGON32_PROVIDER_DEFAULT, OWNER_SECURITY_INFORMATION,
    PSECURITY_DESCRIPTOR,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
};
use windows::Win32::System::Threading::{
    GetThreadDescription, OpenThread, THREAD_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::System::WindowsProgramming::QueryThreadCycleTime;

const PATIENCE: Duration = Duration::from_secs(40);
/// How late something with a limit in time may be on a busy machine.
const LATE: Duration = Duration::from_secs(3);
/// How many connections Scribe has (`assistants/pipe.rs`).
const CONNECTIONS: usize = 8;

/// The test that counts the threads of this process has it for itself.
static PROCESS: RwLock<()> = RwLock::new(());

struct Scribe {
    core: Core,
    copy: String,
    _dir: tempfile::TempDir,
    _turn: Box<dyn Any>,
}

impl Scribe {
    /// Running, with nothing listening yet.
    fn new(test: &str) -> Self {
        let turn = PROCESS.read().unwrap_or_else(PoisonError::into_inner);
        Self::with_turn(test, Box::new(turn))
    }

    fn with_turn(test: &str, turn: Box<dyn Any>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let [data, cache, logs] = ["data", "cache", "logs"].map(|name| {
            let folder = dir.path().join(name);
            std::fs::create_dir_all(&folder).unwrap();
            folder
        });
        let host: Arc<dyn Host> = Arc::new(RecordingHost::new(
            Paths::from_parts(data.clone(), cache.clone(), logs, None, None),
            Flavor::Stable,
        ));
        let backend = BackendState::new(
            Database::open(data.join("scribe.sqlite3")).unwrap(),
            cache.join("recordings"),
            DataDirs {
                data_dir: data.clone(),
                cache_dir: cache,
            },
        );
        let cell = CoreCell::new();
        let parts = CoreParts {
            warm_transcriber: WarmTranscriber::new(
                host.clone(),
                backend.clone(),
                measurements_path(&data),
            ),
            backend,
            dictation_server: None,
            note_sync: NoteSyncWorker::spawn(cell.clone()),
            dictation_worker: DictationWorker::spawn_on(cell.clone()).unwrap(),
            hotkey_runtime: HotkeyRuntimeState::default(),
            replacements: Arc::new(ReplacementStore::open(data.join("replacements.txt"), &[])),
        };
        let core = Core::new(host, parts);
        cell.fill(&core);
        Self {
            core,
            copy: unused_copy(test),
            _dir: dir,
            _turn: turn,
        }
    }

    /// Running, with an assistant that may read everything. Answers its id
    /// and its key too.
    fn with_assistant(test: &str) -> (Self, String, String) {
        let scribe = Self::new(test);
        scribe.start();
        let (id, key) = scribe.add("Claude");
        (scribe, id, key)
    }

    fn start(&self) {
        self.core.assistants().start(&self.core, &self.copy);
    }

    fn add(&self, name: &str) -> (String, String) {
        let (assistant, key) = assistants::add(&self.core, name, Utc::now()).unwrap();
        let all = Level::Everything;
        assistants::set_levels(&self.core, &assistant.id, all, all).unwrap();
        (assistant.id, key)
    }

    fn has(&self, id: &str, text: &str) {
        let mut entry = Transcript::new_last_buffer(text, None, None, None).unwrap();
        entry.id = id.to_string();
        let db = self.core.backend().db().unwrap();
        db.save_note_transcript(&entry).unwrap();
    }

    fn pipe(&self) -> String {
        pipe_name(&self.copy, &this_account())
    }

    /// A client that has done nothing yet. Waits while all connections are
    /// taken.
    fn connect(&self) -> File {
        let name = self.pipe();
        let started = Instant::now();
        loop {
            match open(&name) {
                Err(error) if is(&error, ERROR_PIPE_BUSY.0) && started.elapsed() < PATIENCE => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                opened => return opened.unwrap(),
            }
        }
    }

    fn call(&self, key: &str, tool: &str, arguments: Value) -> Result<Value, ToolError> {
        let mut pipe = self.connect();
        pipe.write_all(&request(key, tool, arguments)).unwrap();
        let mut line = Vec::new();
        BufReader::new(pipe).read_until(b'\n', &mut line).unwrap();
        let answer: Response = serde_json::from_slice(&line).unwrap();
        answer.result
    }

    fn search(&self, key: &str) -> Result<Value, ToolError> {
        self.call(key, "search_transcripts", json!({}))
    }

    /// A client that asked for an answer larger than what Windows holds for
    /// it, and got the first byte of it: Scribe is in the middle of writing.
    fn half_answered(&self, key: &str) -> File {
        self.has("large", &"😀".repeat(30_000));
        let mut pipe = self.connect();
        pipe.write_all(&request(key, "search_transcripts", json!({})))
            .unwrap();
        pipe.read_exact(&mut [0]).unwrap();
        pipe
    }
}

impl Drop for Scribe {
    fn drop(&mut self) {
        self.core.shutdown();
    }
}

fn request(key: &str, tool: &str, arguments: Value) -> Vec<u8> {
    to_line(&Request {
        protocol: PROTOCOL,
        key: key.to_string(),
        call: Call::Tool {
            name: tool.to_string(),
            arguments,
        },
    })
    .unwrap()
}

fn open(name: &str) -> io::Result<File> {
    OpenOptions::new().read(true).write(true).open(name)
}

fn is(error: &io::Error, code: u32) -> bool {
    error.raw_os_error() == Some(code as i32)
}

/// Reads until Scribe ends the connection. Answers what still came, and when
/// it ended.
fn until_the_end(mut pipe: File) -> Receiver<(Vec<u8>, Instant)> {
    let (ended, end) = mpsc::channel();
    std::thread::spawn(move || {
        let mut all = Vec::new();
        // Ends with an error when Scribe hangs up.
        let _ = pipe.read_to_end(&mut all);
        let _ = ended.send((all, Instant::now()));
    });
    end
}

/// Writes a byte now and then until Scribe ends the connection.
fn until_it_takes_no_more(mut pipe: File) -> Receiver<Instant> {
    let (ended, end) = mpsc::channel();
    std::thread::spawn(move || {
        while pipe.write_all(b" ").is_ok() {
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = ended.send(Instant::now());
    });
    end
}

fn assert_took(took: Duration, limit: Duration, what: &str) {
    // Windows' clocks are not exact to the millisecond.
    let early = Duration::from_millis(100);
    assert!(took + early >= limit, "{what} ended after {took:?}");
    assert!(took < limit + LATE, "{what} ended after {took:?}");
}

#[test]
fn a_real_assistant_reads_saves_and_is_disconnected() {
    let (scribe, id, key) = Scribe::with_assistant("real");
    scribe.has("t1", "Push the nate bulds site after lunch.");
    let mut assistant = Assistant::start(Some(&key), &scribe.copy);

    let answer = assistant.call(1, "search_transcripts", json!({"words": "NATE"}));
    assert_eq!(answer["result"]["isError"], false, "{answer}");
    let text = answer["result"]["content"][0]["text"].as_str().unwrap();
    let found: Value = serde_json::from_str(text).unwrap();
    assert_eq!(found["about"], ABOUT);
    assert_eq!(found["matching"], 1);
    assert_eq!(
        found["entries"][0]["recorded_text"],
        "Push the nate bulds site after lunch."
    );

    let answer = assistant.call(2, "save_note", json!({"transcript_ids": ["t1"]}));
    assert_eq!(answer["result"]["isError"], false, "{answer}");
    let notes = scribe
        .call(&key, "search_transcripts", json!({"kind": "notes"}))
        .unwrap();
    assert_eq!(notes["matching"], 1);
    assert_eq!(notes["entries"][0]["saved_by"], "Claude");

    let answer = assistant.call(3, "save_note", json!({"text": ""}));
    assert_eq!(
        error_text(&answer),
        ToolError::bad_input("text", "must not be empty").message
    );
    let suggestion = json!({"heard": "nate bulds", "written": "n8builds", "reason": "Its name."});
    let suggestions = json!({ "suggestions": [suggestion] });
    let answer = assistant.call(4, "propose_replacements", suggestions);
    assert_eq!(answer["result"]["isError"], false, "{answer}");
    let review = assistants::suggestions::list(&scribe.core, Utc::now()).unwrap();
    assert_eq!(review.waiting[0].suggestion.written, "n8builds");

    assistants::disconnect(&scribe.core, &id, Utc::now()).unwrap();
    let answer = assistant.call(5, "search_transcripts", json!({}));
    assert_eq!(error_text(&answer), ToolError::not_connected().message);
    assistant.finish();
}

// Who gets in.

/// The owner and the access list of a pipe, in Windows' own notation.
fn security_of(pipe: &File) -> String {
    let parts = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    unsafe {
        GetSecurityInfo(
            HANDLE(pipe.as_raw_handle()),
            SE_KERNEL_OBJECT,
            parts,
            None,
            None,
            None,
            None,
            Some(&mut descriptor),
        )
        .ok()
        .unwrap();
    }
    sddl_of(descriptor)
}

/// Frees the descriptor.
fn sddl_of(descriptor: PSECURITY_DESCRIPTOR) -> String {
    let parts = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
    let mut text = PWSTR::null();
    unsafe {
        ConvertSecurityDescriptorToStringSecurityDescriptorW(
            descriptor,
            SDDL_REVISION_1,
            parts,
            &mut text,
            None,
        )
        .unwrap();
        let owned = text.to_string().unwrap();
        let _ = LocalFree(HLOCAL(text.0.cast()));
        let _ = LocalFree(HLOCAL(descriptor.0));
        owned
    }
}

/// The runner is an administrator, whose pipes Windows would give to the
/// Administrators group if Scribe said nothing.
#[test]
fn the_pipe_is_this_accounts_and_no_one_elses() {
    let (scribe, _, _) = Scribe::with_assistant("security");
    let account = this_account();
    // Every right a pipe has (FA) is what Windows makes of GA.
    let expected = format!("O:{account}D:P(A;;FA;;;{account})(A;;FA;;;SY)");
    // Windows writes some accounts by a short name.
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            &HSTRING::from(expected),
            SDDL_REVISION_1,
            &mut descriptor,
            None,
        )
        .unwrap();
    }
    assert_eq!(security_of(&scribe.connect()), sddl_of(descriptor));
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

/// The runner always has what a test needs; another PC may not.
fn only_here(what: &str) -> bool {
    let here = std::env::var_os("CI").is_some();
    if !here {
        eprintln!("skipped: {what}");
    }
    here
}

#[test]
fn no_one_gets_in_over_the_network() {
    let (scribe, _, _) = Scribe::with_assistant("network");
    let over_the_network = |name: &str| open(&name.replace(r"\\.\", r"\\127.0.0.1\"));
    let error = over_the_network(&scribe.pipe()).unwrap_err();
    assert!(!is(&error, ERROR_PIPE_BUSY.0), "{error}");

    // One that takes remote clients is reached that way, so the refusal above
    // was the pipe's.
    if !only_here("needs a PC that shares files with itself") {
        return;
    }
    let runtime = runtime();
    let _in = runtime.enter();
    let name = pipe_name(&unused_copy("network-open"), &this_account());
    let _open = create(
        ServerOptions::new().reject_remote_clients(false),
        &name,
        &scribes_descriptor(&this_account()),
    )
    .unwrap();
    over_the_network(&name).unwrap();
}

/// A Windows account that exists for one test, on the runner only.
struct SecondAccount {
    name: &'static str,
    token: OwnedHandle,
}

impl SecondAccount {
    /// `random` is part of its password.
    fn new(random: &str) -> Self {
        let name = "scribe-test";
        // `net` asks a question about one of more than 14 characters.
        let password = format!("Aa1.{random:.10}");
        net(&["user", name, &password, "/add"]);
        let mut token = HANDLE::default();
        let logged_on = unsafe {
            LogonUserW(
                &HSTRING::from(name),
                &HSTRING::from("."),
                &HSTRING::from(password),
                LOGON32_LOGON_NETWORK,
                LOGON32_PROVIDER_DEFAULT,
                &mut token,
            )
        };
        if let Err(error) = logged_on {
            net(&["user", name, "/delete"]);
            panic!("{error}");
        }
        let token = unsafe { OwnedHandle::from_raw_handle(token.0) };
        Self { name, token }
    }

    fn open(&self, name: &str) -> io::Result<File> {
        unsafe { ImpersonateLoggedOnUser(HANDLE(self.token.as_raw_handle())).unwrap() };
        let opened = open(name);
        unsafe { RevertToSelf().unwrap() };
        opened
    }
}

impl Drop for SecondAccount {
    fn drop(&mut self) {
        net(&["user", self.name, "/delete"]);
    }
}

fn net(arguments: &[&str]) {
    let output = Command::new(r"C:\Windows\System32\net.exe")
        .args(arguments)
        .output()
        .unwrap();
    // Without the arguments, which hold a password.
    assert!(output.status.success(), "net {}", output.status);
}

#[test]
fn another_account_does_not_get_in() {
    if !only_here("makes a Windows account") {
        return;
    }
    let (scribe, _, key) = Scribe::with_assistant("account");
    let other = SecondAccount::new(key.trim_start_matches("scribe_"));
    let error = other.open(&scribe.pipe()).unwrap_err();
    assert!(is(&error, ERROR_ACCESS_DENIED.0), "{error}");

    // It does get into a pipe that lets every account in.
    let runtime = runtime();
    let _in = runtime.enter();
    let name = pipe_name(&unused_copy("account-open"), &this_account());
    let _open = create(&mut ServerOptions::new(), &name, "D:P(A;;GA;;;AU)").unwrap();
    other.open(&name).unwrap();
}

// The name.

#[test]
fn a_name_that_is_taken_is_left_alone() {
    let scribe = Scribe::new("taken");
    let (_, key) = scribe.add("Claude");
    let runtime = runtime();
    let _in = runtime.enter();
    let descriptor = scribes_descriptor(&this_account());
    // It would let Scribe add connections of its own.
    let other = create(&mut ServerOptions::new(), &scribe.pipe(), &descriptor).unwrap();
    scribe.start();
    assert!(!scribe.core.assistants().is_open());
    drop(other);
    // Scribe has no pipe at all, and goes on without it.
    let error = open(&scribe.pipe()).unwrap_err();
    assert!(is(&error, ERROR_FILE_NOT_FOUND.0), "{error}");

    // The next assistant that is added tries again.
    scribe.add("Codex");
    assert!(scribe.core.assistants().is_open());
    scribe.search(&key).unwrap();

    // And now no other program can add a connection to it.
    for first in [true, false] {
        let mut options = ServerOptions::new();
        options.first_pipe_instance(first);
        let error = create(&mut options, &scribe.pipe(), &descriptor).unwrap_err();
        let refused = [ERROR_ACCESS_DENIED, ERROR_PIPE_BUSY];
        assert!(refused.iter().any(|code| is(&error, code.0)), "{error}");
    }
}

#[test]
fn nothing_listens_before_the_first_assistant() {
    let scribe = Scribe::new("first");
    scribe.start();
    let error = open(&scribe.pipe()).unwrap_err();
    assert!(is(&error, ERROR_FILE_NOT_FOUND.0), "{error}");
    let (_, key) = scribe.add("Claude");
    scribe.search(&key).unwrap();
}

// Clients that don't behave.

#[test]
fn slow_and_silent_clients_are_dropped_on_time_and_hold_up_no_one() {
    let (scribe, _, key) = Scribe::with_assistant("slow");
    let started = Instant::now();
    let silent: Vec<_> = (0..CONNECTIONS - 2)
        .map(|_| until_the_end(scribe.connect()))
        .collect();
    // It never comes to the end of its line.
    let mut slow = scribe.connect();
    slow.write_all(br#"{"protocol":1,"#).unwrap();
    let slow = until_it_takes_no_more(slow);

    // One connection is left, and that is enough for the others.
    for _ in 0..5 {
        scribe.search(&key).unwrap();
    }
    assert!(started.elapsed() < LATE, "{:?}", started.elapsed());

    for silent in silent {
        let (answer, ended) = silent.recv_timeout(PATIENCE).unwrap();
        assert_eq!(answer, b"");
        assert_took(ended - started, SEND_TIMEOUT, "a silent client");
    }
    let ended = slow.recv_timeout(PATIENCE).unwrap();
    assert_took(ended - started, SEND_TIMEOUT, "a slow client");

    // All of the connections can be used again.
    let clients: Vec<_> = (0..CONNECTIONS).map(|_| scribe.connect()).collect();
    for mut client in clients {
        client
            .write_all(&request(&key, "search_transcripts", json!({})))
            .unwrap();
        let mut line = Vec::new();
        BufReader::new(client).read_until(b'\n', &mut line).unwrap();
        assert_eq!(line.last(), Some(&b'\n'));
    }
}

#[test]
fn a_client_that_does_not_read_its_answer_is_dropped_on_time() {
    let (scribe, _, key) = Scribe::with_assistant("unread");
    let started = Instant::now();
    let unread = until_it_takes_no_more(scribe.half_answered(&key));
    scribe.search(&key).unwrap();
    assert!(started.elapsed() < LATE, "{:?}", started.elapsed());
    let ended = unread.recv_timeout(PATIENCE).unwrap();
    assert_took(ended - started, ANSWER_TIMEOUT, "an unread answer");
}

#[test]
fn a_request_that_is_too_long_is_not_waited_for() {
    let (scribe, _, key) = Scribe::with_assistant("long");
    let started = Instant::now();
    let mut pipe = scribe.connect();
    // Scribe may hang up before all of it is written.
    let _ = pipe.write_all(&vec![b'x'; MAX_REQUEST_BYTES + 1]);
    let (answer, ended) = until_the_end(pipe).recv_timeout(PATIENCE).unwrap();
    assert_eq!(answer, b"");
    assert!(ended - started < SEND_TIMEOUT, "that was the timeout");
    scribe.search(&key).unwrap();
}

#[test]
fn the_real_program_waits_for_a_free_connection() {
    let (scribe, _, key) = Scribe::with_assistant("full");
    let mut clients: Vec<_> = (0..CONNECTIONS).map(|_| scribe.connect()).collect();
    let error = open(&scribe.pipe()).unwrap_err();
    assert!(is(&error, ERROR_PIPE_BUSY.0), "{error}");
    let mut assistant = Assistant::start(Some(&key), &scribe.copy);
    assistant.send_request(
        1,
        "tools/call",
        json!({"name": "search_transcripts", "arguments": {}}),
    );
    std::thread::sleep(Duration::from_millis(500));
    clients.pop();
    let answer = assistant.receive();
    assert_eq!(answer["result"]["isError"], false, "{answer}");
    drop(clients);
    assistant.finish();
}

// Disconnect and the end.

#[test]
fn disconnect_cuts_an_answer_off_in_the_middle() {
    let (scribe, id, key) = Scribe::with_assistant("cut");
    let (_, other_key) = scribe.add("Codex");
    let started = Instant::now();
    let half = scribe.half_answered(&key);
    assistants::disconnect(&scribe.core, &id, Utc::now()).unwrap();
    let (rest, ended) = until_the_end(half).recv_timeout(PATIENCE).unwrap();
    // Not even what Windows had of it already.
    assert_eq!(rest.len(), 0);
    assert!(ended - started < LATE, "{:?}", ended - started);
    assert_eq!(scribe.search(&key), Err(ToolError::not_connected()));
    scribe.search(&other_key).unwrap();
}

#[test]
fn scribe_stops_at_once_with_connections_open() {
    let (scribe, _, key) = Scribe::with_assistant("stop");
    let half = until_it_takes_no_more(scribe.half_answered(&key));
    let silent = until_the_end(scribe.connect());
    let stopped = Instant::now();
    scribe.core.shutdown();
    assert!(
        stopped.elapsed() < Duration::from_secs(2),
        "{:?}",
        stopped.elapsed()
    );
    let (answer, _) = silent.recv_timeout(PATIENCE).unwrap();
    assert_eq!(answer, b"");
    half.recv_timeout(PATIENCE).unwrap();

    // The name is free for the next start, as soon as the threads of the two
    // calls are gone.
    let runtime = runtime();
    let _in = runtime.enter();
    let descriptor = scribes_descriptor(&this_account());
    let mut first = ServerOptions::new();
    first.first_pipe_instance(true);
    while let Err(error) = create(&mut first, &scribe.pipe(), &descriptor) {
        assert!(stopped.elapsed() < LATE, "{error}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The threads of this process whose name begins with `assistant`.
fn assistant_threads() -> Vec<(String, OwnedHandle)> {
    let mut found = Vec::new();
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0).unwrap();
        let snapshot = OwnedHandle::from_raw_handle(snapshot.0);
        let mut entry = THREADENTRY32 {
            dwSize: size_of::<THREADENTRY32>() as u32,
            ..Default::default()
        };
        let mut more = Thread32First(HANDLE(snapshot.as_raw_handle()), &mut entry);
        while more.is_ok() {
            if entry.th32OwnerProcessID == std::process::id() {
                // One that has just ended can't be opened.
                let thread =
                    OpenThread(THREAD_QUERY_LIMITED_INFORMATION, false, entry.th32ThreadID);
                if let Ok(thread) = thread {
                    let thread = OwnedHandle::from_raw_handle(thread.0);
                    let name = GetThreadDescription(HANDLE(thread.as_raw_handle())).unwrap();
                    let text = name.to_string().unwrap();
                    let _ = LocalFree(HLOCAL(name.0.cast()));
                    if text.starts_with("assistant") {
                        found.push((text, thread));
                    }
                }
            }
            more = Thread32Next(HANDLE(snapshot.as_raw_handle()), &mut entry);
        }
    }
    found
}

/// One thread, and it does not run at all while no assistant calls: Windows
/// counts the processor cycles of each thread.
#[test]
fn waiting_for_assistants_costs_nothing() {
    let turn = PROCESS.write().unwrap_or_else(PoisonError::into_inner);
    let scribe = Scribe::with_turn("idle", Box::new(turn));
    scribe.start();
    assert_eq!(assistant_threads().len(), 0, "no assistant yet");
    let (_, key) = scribe.add("Claude");
    for _ in 0..3 {
        scribe.search(&key).unwrap();
    }
    // The last call's thread ends just after its answer.
    std::thread::sleep(Duration::from_secs(1));

    let cycles = |thread: &dyn AsRawHandle| {
        let mut cycles = 0;
        unsafe { QueryThreadCycleTime(HANDLE(thread.as_raw_handle()), &mut cycles).unwrap() };
        cycles
    };
    // One that only wakes each second, to see that this would show.
    let (stop_waking, stopped) = mpsc::channel::<()>();
    let waking = std::thread::spawn(move || {
        while stopped.recv_timeout(Duration::from_secs(1)) == Err(RecvTimeoutError::Timeout) {}
    });
    let threads = assistant_threads();
    let names: Vec<_> = threads.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["assistants"]);
    std::thread::sleep(Duration::from_millis(500));
    let before = cycles(&threads[0].1);
    let waking_before = cycles(&waking);
    std::thread::sleep(Duration::from_secs(5));
    assert!(cycles(&waking) > waking_before);
    assert_eq!(cycles(&threads[0].1), before, "it ran while idle");
    drop(stop_waking);
    waking.join().unwrap();

    scribe.core.shutdown();
    assert_eq!(assistant_threads().len(), 0, "after the end");
}
