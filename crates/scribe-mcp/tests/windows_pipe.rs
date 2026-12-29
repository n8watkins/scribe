//! The real program against a stand-in for Scribe on a real named pipe, made
//! the way the design says (`docs/ASSISTANT-ACCESS.md`, "The pipe"). Each
//! test has a pipe of its own, so none of them reaches an installed Scribe.
//!
//! What this can't show is a second Windows account: the runner has one. The
//! nearest thing is a pipe owned by the Administrators group, which is an
//! owner other than this account.
#![cfg(windows)]

mod common;

use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use common::{error_text, unused_copy, Assistant};
use scribe_assistant_wire::{pipe_name, to_line, ToolError, ANSWER_TIMEOUT, SEND_TIMEOUT};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use windows::core::HSTRING;
use windows::Win32::Foundation::{LocalFree, ERROR_INVALID_OWNER, HLOCAL};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};

const PATIENCE: Duration = Duration::from_secs(40);

/// What the stand-in does with a tool call. It answers a hello, but for
/// `AllTaken`.
#[derive(Clone, Copy, PartialEq)]
enum Reply {
    Finds,
    /// Has one connection, and keeps it busy with the first request.
    AllTaken,
    /// Keeps the connection open and says nothing.
    Nothing,
    /// Closes the connection without an answer.
    HangsUp,
    /// Answers in the next version of the protocol.
    NextVersion,
}

#[derive(Debug, PartialEq)]
enum Seen {
    Request(Value),
    /// The program closed a tool call's connection.
    Closed,
}

struct StandIn {
    seen: Receiver<Seen>,
}

/// This account's SID, from Windows' own tool and not from the code under
/// test.
fn this_account() -> String {
    let output = std::process::Command::new(r"C:\Windows\System32\whoami.exe")
        .args(["/user", "/fo", "csv", "/nh"])
        .output()
        .unwrap();
    let line = String::from_utf8_lossy(&output.stdout);
    let sid = line.trim().rsplit(',').next().unwrap().trim_matches('"');
    assert!(sid.starts_with("S-1-"), "{line}");
    sid.to_string()
}

/// The descriptor the design gives Scribe's pipe.
fn scribes_descriptor(account: &str) -> String {
    format!("O:{account}D:P(A;;GA;;;{account})(A;;GA;;;SY)")
}

fn create(name: &str, sddl: &str, first: bool) -> std::io::Result<NamedPipeServer> {
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            &HSTRING::from(sddl),
            SDDL_REVISION_1,
            &mut descriptor,
            None,
        )
        .unwrap();
        let mut attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: false.into(),
        };
        let server = ServerOptions::new()
            .first_pipe_instance(first)
            .create_with_security_attributes_raw(name, (&raw mut attributes).cast());
        let _ = LocalFree(HLOCAL(descriptor.0));
        server
    }
}

impl StandIn {
    /// Answers on `copy`'s pipe, on a thread of its own, until the test ends.
    fn start(copy: &str, reply: Reply) -> Self {
        let account = this_account();
        Self::start_with(copy, &scribes_descriptor(&account), reply).unwrap()
    }

    fn start_with(copy: &str, sddl: &str, reply: Reply) -> std::io::Result<Self> {
        let name = pipe_name(copy, &this_account());
        let sddl = sddl.to_string();
        let (saw, seen) = mpsc::channel();
        let (created, was_created) = mpsc::channel();
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async move {
                let mut server = match create(&name, &sddl, true) {
                    Ok(server) => {
                        created.send(Ok(())).unwrap();
                        server
                    }
                    Err(error) => {
                        created.send(Err(error)).unwrap();
                        return;
                    }
                };
                loop {
                    server.connect().await.unwrap();
                    if reply == Reply::AllTaken {
                        return answer(server, reply, saw).await;
                    }
                    // The next connection has to be ready before this one is
                    // answered, or the pipe is gone for a moment.
                    let connected = server;
                    server = create(&name, &sddl, false).unwrap();
                    tokio::spawn(answer(connected, reply, saw.clone()));
                }
            });
        });
        was_created.recv().unwrap()?;
        Ok(Self { seen })
    }

    fn next(&self) -> Seen {
        self.seen.recv_timeout(PATIENCE).expect("nothing arrived")
    }

    /// The hello comes by itself, before or after the first call.
    fn next_call(&self) -> Value {
        loop {
            match self.next() {
                Seen::Request(request) if request["call"].get("hello").is_some() => {}
                Seen::Request(request) => return request,
                Seen::Closed => panic!("closed before a call"),
            }
        }
    }
}

async fn answer(pipe: NamedPipeServer, reply: Reply, saw: Sender<Seen>) {
    let mut pipe = BufReader::new(pipe);
    let mut line = Vec::new();
    let _ = pipe.read_until(b'\n', &mut line).await;
    if line.is_empty() {
        // Connected and left again, which is what a wrong owner gets.
        let _ = saw.send(Seen::Closed);
        return;
    }
    assert_eq!(line.last(), Some(&b'\n'));
    let request: Value = serde_json::from_slice(&line).unwrap();
    let hello = request["call"].get("hello").is_some();
    let _ = saw.send(Seen::Request(request));

    let answer = match reply {
        Reply::AllTaken => Value::Null,
        _ if hello => json!({"protocol": 1, "result": {"Ok": {}}}),
        Reply::Finds => json!({"protocol": 1, "result": {"Ok": {"about": "a", "matching": 14}}}),
        Reply::NextVersion => json!({"protocol": 2, "outcome": "?"}),
        Reply::HangsUp => return,
        Reply::Nothing => Value::Null,
    };
    if !answer.is_null() {
        pipe.write_all(&to_line(&answer).unwrap()).await.unwrap();
    }
    // Ends when the program closes its side.
    let _ = pipe.read_to_end(&mut Vec::new()).await;
    if !hello {
        let _ = saw.send(Seen::Closed);
    }
}

#[test]
fn a_call_goes_over_the_pipe_and_comes_back() {
    let copy = unused_copy("call");
    let scribe = StandIn::start(&copy, Reply::Finds);
    let mut assistant = Assistant::start(Some("scribe_k"), &copy);

    // By itself, before the assistant says anything.
    assert_eq!(
        scribe.next(),
        Seen::Request(json!({"protocol": 1, "key": "scribe_k", "call": {
            "hello": {"program_version": env!("CARGO_PKG_VERSION")}}}))
    );

    for id in 1..=3 {
        let answer = assistant.call(id, "search_transcripts", json!({"words": "é\n\"x\""}));
        assert_eq!(answer["result"]["isError"], false, "{answer}");
        assert_eq!(
            answer["result"]["content"][0]["text"],
            r#"{"about":"a","matching":14}"#
        );
        assert_eq!(
            scribe.next_call(),
            json!({"protocol": 1, "key": "scribe_k", "call": {"tool": {
                "name": "search_transcripts", "arguments": {"words": "é\n\"x\""}}}})
        );
        assert_eq!(scribe.next(), Seen::Closed);
    }
    assistant.finish();
}

#[test]
fn cancelling_closes_the_pipe_and_the_call_stays_unanswered() {
    let copy = unused_copy("cancel");
    let scribe = StandIn::start(&copy, Reply::Nothing);
    let mut assistant = Assistant::start(Some("scribe_k"), &copy);
    assistant.send_request(
        1,
        "tools/call",
        json!({"name": "save_note", "arguments": {}}),
    );
    scribe.next_call();
    let cancelled = Instant::now();
    assistant.send(
        json!({"jsonrpc": "2.0", "method": "notifications/cancelled",
                          "params": {"requestId": 1, "reason": "stopped"}}),
    );
    assert_eq!(scribe.next(), Seen::Closed);
    assert!(cancelled.elapsed() < ANSWER_TIMEOUT, "that was the timeout");

    // The next thing on stdout is the next request's answer.
    assistant.request(2, "tools/list", json!({}));
    assistant.finish();
}

#[test]
fn a_scribe_that_says_nothing_is_busy_after_the_limit() {
    let copy = unused_copy("silent");
    let _scribe = StandIn::start(&copy, Reply::Nothing);
    let mut assistant = Assistant::start(Some("scribe_k"), &copy);
    let started = Instant::now();
    let answer = assistant.call(1, "search_transcripts", json!({}));
    assert_eq!(error_text(&answer), ToolError::busy().message);
    let took = started.elapsed();
    assert!(took >= ANSWER_TIMEOUT, "{took:?}");
    assert!(took < ANSWER_TIMEOUT + SEND_TIMEOUT, "{took:?}");
    assistant.finish();
}

/// The hello holds the only connection, so the call waits for one, and gives
/// up before the hello does.
#[test]
fn a_scribe_with_every_connection_taken_is_busy() {
    let copy = unused_copy("taken");
    let scribe = StandIn::start(&copy, Reply::AllTaken);
    let mut assistant = Assistant::start(Some("scribe_k"), &copy);
    scribe.next();
    let started = Instant::now();
    let answer = assistant.call(1, "search_transcripts", json!({}));
    assert_eq!(error_text(&answer), ToolError::busy().message);
    let took = started.elapsed();
    assert!(took >= SEND_TIMEOUT, "{took:?}");
    assert!(took < ANSWER_TIMEOUT, "{took:?}");
    assistant.finish();
}

#[test]
fn a_scribe_that_hangs_up_is_not_running() {
    let copy = unused_copy("hangs-up");
    let _scribe = StandIn::start(&copy, Reply::HangsUp);
    let mut assistant = Assistant::start(Some("scribe_k"), &copy);
    let answer = assistant.call(1, "search_transcripts", json!({}));
    assert_eq!(error_text(&answer), ToolError::not_running().message);
    assistant.finish();
}

#[test]
fn a_newer_scribe_asks_for_a_restart_of_the_assistant() {
    let copy = unused_copy("version");
    let _scribe = StandIn::start(&copy, Reply::NextVersion);
    let mut assistant = Assistant::start(Some("scribe_k"), &copy);
    let answer = assistant.call(1, "search_transcripts", json!({}));
    assert_eq!(error_text(&answer), ToolError::version().message);
    assistant.finish();
}

/// Someone else took the name while Scribe was closed, and lets this account
/// in. The key must not arrive.
#[test]
fn a_pipe_with_another_owner_gets_nothing() {
    let copy = unused_copy("owner");
    let sddl = format!("O:BAD:P(A;;GA;;;{})(A;;GA;;;BA)", this_account());
    let scribe = match StandIn::start_with(&copy, &sddl, Reply::Finds) {
        Ok(scribe) => scribe,
        Err(error) if error.raw_os_error() == Some(ERROR_INVALID_OWNER.0 as i32) => {
            // Only an administrator may make such a pipe. The runner is one.
            assert!(std::env::var_os("CI").is_none(), "{error}");
            eprintln!("skipped: needs an administrator");
            return;
        }
        Err(error) => panic!("{error}"),
    };
    let mut assistant = Assistant::start(Some("scribe_k"), &copy);
    let answer = assistant.call(1, "search_transcripts", json!({}));
    assert_eq!(error_text(&answer), ToolError::wrong_owner().message);
    assistant.finish();
    // The hello and the call both connected and left without a byte.
    assert_eq!([scribe.next(), scribe.next()], [Seen::Closed, Seen::Closed]);
}

/// The same, but the other side doesn't even let this account in.
#[test]
fn a_pipe_that_refuses_this_account_is_not_scribes() {
    let copy = unused_copy("refused");
    let sddl = format!("O:{}D:P(A;;GA;;;SY)", this_account());
    let _scribe = StandIn::start_with(&copy, &sddl, Reply::Finds).unwrap();
    let mut assistant = Assistant::start(Some("scribe_k"), &copy);
    let answer = assistant.call(1, "search_transcripts", json!({}));
    assert_eq!(error_text(&answer), ToolError::wrong_owner().message);
    assistant.finish();
}
