//! An assistant for the tests: starts the real program and talks JSON-RPC to
//! it over stdin and stdout, one message per line.
//!
//! It always names a copy of Scribe that doesn't exist or belongs to the
//! test, so no test ever reaches the Scribe installed on this PC.

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use scribe_assistant_wire::{COPY_VARIABLE, KEY_VARIABLE};
use serde_json::{json, Value};

/// Longer than the program's own limits (5 and 10 seconds).
const PATIENCE: Duration = Duration::from_secs(40);

pub struct Assistant {
    program: Child,
    stdin: Option<ChildStdin>,
    /// Lines of stdout. Closed when the program ends.
    stdout: Receiver<String>,
    stderr: Option<JoinHandle<String>>,
}

/// A copy's name no running Scribe has.
pub fn unused_copy(test: &str) -> String {
    format!("com.natkins.scribe.test.{}.{test}", std::process::id())
}

impl Assistant {
    pub fn start(key: Option<&str>, copy: &str) -> Self {
        let mut command = Command::new(env!("CARGO_BIN_EXE_scribe-mcp"));
        command
            .env_remove(KEY_VARIABLE)
            .env(COPY_VARIABLE, copy)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(key) = key {
            command.env(KEY_VARIABLE, key);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut program = command.spawn().unwrap();

        let (line_read, stdout) = mpsc::channel();
        let lines = BufReader::new(program.stdout.take().unwrap()).lines();
        std::thread::spawn(move || {
            for line in lines {
                if line_read.send(line.unwrap()).is_err() {
                    break;
                }
            }
        });
        let mut errors = program.stderr.take().unwrap();
        let stderr = std::thread::spawn(move || {
            let mut text = String::new();
            let _ = errors.read_to_string(&mut text);
            text
        });
        Self {
            stdin: program.stdin.take(),
            program,
            stdout,
            stderr: Some(stderr),
        }
    }

    pub fn send(&mut self, message: Value) {
        let stdin = self.stdin.as_mut().unwrap();
        writeln!(stdin, "{message}").unwrap();
        stdin.flush().unwrap();
    }

    /// The next line of stdout, which has to be a JSON-RPC message.
    pub fn receive(&mut self) -> Value {
        let line = self.stdout.recv_timeout(PATIENCE).expect("no answer");
        let message: Value = serde_json::from_str(&line)
            .unwrap_or_else(|error| panic!("not MCP on stdout ({error}): {line}"));
        assert_eq!(message["jsonrpc"], "2.0", "{line}");
        message
    }

    /// Sends a request in the form of the 2026-07-28 protocol, which has no
    /// handshake, and returns its answer.
    pub fn request(&mut self, id: u32, method: &str, params: Value) -> Value {
        self.send_request(id, method, params);
        let answer = self.receive();
        assert_eq!(answer["id"], id, "{answer}");
        answer
    }

    pub fn send_request(&mut self, id: u32, method: &str, mut params: Value) {
        params["_meta"] = json!({
            "io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientInfo": {"name": "test", "version": "1"},
            "io.modelcontextprotocol/clientCapabilities": {},
        });
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
    }

    pub fn call(&mut self, id: u32, tool: &str, arguments: Value) -> Value {
        self.request(
            id,
            "tools/call",
            json!({"name": tool, "arguments": arguments}),
        )
    }

    /// Closes stdin, as an assistant does at its end. The program has to end
    /// by itself, without an error and without another word on stdout.
    pub fn finish(mut self) {
        drop(self.stdin.take());
        let started = Instant::now();
        let status = loop {
            if let Some(status) = self.program.try_wait().unwrap() {
                break status;
            }
            assert!(started.elapsed() < PATIENCE, "the program did not end");
            std::thread::sleep(Duration::from_millis(20));
        };
        let errors = self.stderr.take().unwrap().join().unwrap();
        assert_eq!(errors, "", "on stderr");
        assert!(status.success(), "{status}");
        assert_eq!(self.stdout.recv_timeout(PATIENCE).ok(), None, "on stdout");
    }
}

/// A test that failed must not leave the program running.
impl Drop for Assistant {
    fn drop(&mut self) {
        let _ = self.program.kill();
        let _ = self.program.wait();
    }
}

/// The text of a tool result that is marked as an error.
pub fn error_text(answer: &Value) -> &str {
    assert_eq!(answer["result"]["isError"], true, "{answer}");
    let content = answer["result"]["content"].as_array().unwrap();
    assert_eq!(content.len(), 1, "{answer}");
    content[0]["text"].as_str().unwrap()
}
