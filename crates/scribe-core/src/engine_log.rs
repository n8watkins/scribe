//! A speech engine's error output (stderr) in Scribe's log, so an engine
//! that fails to start, loses its graphics card or crashes leaves a reason
//! behind.
//!
//! Bounded and free of dictated words:
//! - Only stderr is read. whisper-server prints transcribed segments to
//!   stdout (and only with `--print-realtime`, which Scribe never passes),
//!   and the Parakeet sidecar answers on stdout, so neither reaches this.
//! - Lines whisper-server prints for every request (`system_info: ...`,
//!   `processing 'audio.wav' ...`) and blank lines are dropped, and any line
//!   that looks like a timed transcript segment (`[00:00:00.000 --> ...]`)
//!   is dropped too, in case a future engine prints one there.
//! - Each process logs at most [`MAX_LOGGED_LINES`] lines of at most
//!   [`MAX_LINE_CHARS`] characters; after that one line says the rest was
//!   left out.

use std::io::{BufRead, BufReader, Read};

/// Lines one engine process may add to the log over its whole life. The
/// startup of whisper-server takes about 40; the rest is room for warnings
/// and the last words of a crash.
pub const MAX_LOGGED_LINES: usize = 200;
/// Longer lines are cut to this many characters.
pub const MAX_LINE_CHARS: usize = 300;

/// Reads `stderr` on a thread of its own until the process closes it, and
/// logs each kept line as `<engine>: <line>`. Returns false when the thread
/// could not start (the output is then dropped; the engine runs anyway).
pub fn forward_stderr(engine: &'static str, stderr: impl Read + Send + 'static) -> bool {
    let spawned = std::thread::Builder::new()
        .name(format!("{engine}-log"))
        .spawn(move || {
            forward(stderr, &mut |line| log::info!("{engine}: {line}"));
        });
    if let Err(error) = spawned {
        log::warn!("Could not start the {engine} log thread. {error}");
        return false;
    }
    true
}

/// Reads `reader` to the end and hands each kept line to `sink`, within the
/// bounds in the module docs. Separate from the thread so tests can drive it.
fn forward(reader: impl Read, sink: &mut dyn FnMut(&str)) {
    let mut reader = BufReader::new(reader);
    let mut logged = 0usize;
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        // Bytes, not `lines()`: engine output on Windows is not always UTF-8,
        // and one bad byte must not end the forwarding.
        match reader.read_until(b'\n', &mut buffer) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        if logged > MAX_LOGGED_LINES {
            // Keep draining, so a full pipe never blocks the engine.
            continue;
        }
        let text = String::from_utf8_lossy(&buffer);
        let Some(line) = keep(&text) else {
            continue;
        };
        if logged == MAX_LOGGED_LINES {
            sink("(further engine output is not logged)");
        } else {
            sink(&truncate(line));
        }
        logged += 1;
    }
}

/// The line to log, or None for one that is dropped (see the module docs).
pub(crate) fn keep(raw: &str) -> Option<&str> {
    let line = raw.trim();
    if line.is_empty() {
        return None;
    }
    let routine = line.starts_with("system_info:")
        || line.contains(": processing '")
        || line.starts_with("Received request:")
        || line.starts_with("Successfully loaded ")
        || line.starts_with("Running whisper.cpp inference");
    let segment = line.starts_with('[') && line.contains("-->");
    (!routine && !segment).then_some(line)
}

fn truncate(line: &str) -> String {
    match line.char_indices().nth(MAX_LINE_CHARS) {
        Some((cut, _)) => format!("{}...", &line[..cut]),
        None => line.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(input: &[u8]) -> Vec<String> {
        let mut lines = Vec::new();
        forward(input, &mut |line| lines.push(line.to_string()));
        lines
    }

    #[test]
    fn keeps_startup_and_error_lines() {
        let lines = run(b"ggml_vulkan: Found 1 Vulkan devices:\r\n\
            whisper_model_load: model size    =  487.00 MB\n\
            \n\
            error: failed to read audio data\n");
        assert_eq!(
            lines,
            [
                "ggml_vulkan: Found 1 Vulkan devices:",
                "whisper_model_load: model size    =  487.00 MB",
                "error: failed to read audio data",
            ]
        );
    }

    #[test]
    fn drops_per_request_lines_and_anything_like_a_transcript() {
        let lines = run(b"system_info: n_threads = 8 / 16 | AVX = 1\n\
            operator (): processing 'audio.wav' (57040 samples, 3.6 sec), 8 threads\n\
            [00:00:00.000 --> 00:00:03.000]   Please send the draft.\n\
            Received request: audio.wav\n");
        assert!(lines.is_empty(), "{lines:?}");
    }

    #[test]
    fn stops_logging_after_the_line_budget_but_reads_to_the_end() {
        let mut input = Vec::new();
        for index in 0..(MAX_LOGGED_LINES + 50) {
            input.extend_from_slice(format!("warning {index}\n").as_bytes());
        }
        let lines = run(&input);
        assert_eq!(lines.len(), MAX_LOGGED_LINES + 1);
        assert_eq!(
            lines[MAX_LOGGED_LINES - 1],
            format!("warning {}", MAX_LOGGED_LINES - 1)
        );
        assert_eq!(
            lines[MAX_LOGGED_LINES],
            "(further engine output is not logged)"
        );
    }

    #[test]
    fn cuts_long_lines_and_survives_bad_bytes() {
        let long = "x".repeat(MAX_LINE_CHARS + 40);
        let mut input = long.clone().into_bytes();
        input.extend_from_slice(b"\nbad \xff byte\n");
        let lines = run(&input);
        assert_eq!(lines[0], format!("{}...", &long[..MAX_LINE_CHARS]));
        assert_eq!(lines[1], "bad \u{fffd} byte");
    }

    #[test]
    fn a_last_line_without_a_newline_is_kept() {
        assert_eq!(
            run(b"ggml_vulkan: device lost"),
            ["ggml_vulkan: device lost"]
        );
    }
}
