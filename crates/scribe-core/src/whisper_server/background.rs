//! Text for all-day listening, made with the model dictation has loaded.
//!
//! **Dictation goes first.** Nothing is started while a dictation is under
//! way. A phrase that was started before may finish while the user still
//! talks. Only when a dictation (or a file) needs the engine itself does the
//! phrase make room, and a caller never waits for all of one:
//! - whisper-server stops its work when the connection of a request closes,
//!   and keeps its model;
//! - the Parakeet program can't be stopped in the middle, only ended, and
//!   then the model has to be loaded again. So it gets as long to finish as a
//!   load took the last time ([`patience`]).
//!
//! **It leaves no trace on dictation:** it never loads another model, counts
//! no failure, tries nothing a second way, and does not count as use, so a
//! model the user wants unloaded after a while still is. It has nothing to do
//! with the statistics, and no text is ever logged.

use std::{
    io::{Read, Write},
    net::{Shutdown, TcpStream},
    sync::atomic::AtomicUsize,
};

use scribe_ambient::NoText;

use super::*;

/// How often a request to the Parakeet program looks whether it has to end.
const LOOK: Duration = Duration::from_millis(20);
/// The longest one phrase may take. It is 25 seconds of sound at most.
const PHRASE_LIMIT: Duration = Duration::from_secs(120);
/// When "Keep the speech model loaded" is on and it is not there, it is asked
/// for no more often than this.
const ASK_TO_LOAD: Duration = Duration::from_secs(10 * 60);

/// What the callers that go first and the phrase being worked on know of each
/// other.
#[derive(Default)]
pub(super) struct Background {
    /// A phrase holds the engine.
    working: AtomicBool,
    /// How many callers wait for the engine, which go first.
    waiting: AtomicUsize,
    /// Scribe closes: nothing is started any more.
    closed: AtomicBool,
    /// The connection to whisper-server of the phrase being worked on.
    request: Mutex<Option<TcpStream>>,
    asked_to_load: Mutex<Option<Instant>>,
}

impl Background {
    /// Takes the engine for a caller that goes before any phrase.
    pub(super) fn go_first<'a>(&self, inner: &'a Mutex<Inner>) -> MutexGuard<'a, Inner> {
        if let Some(free) = try_lock(inner) {
            return free;
        }
        let since = Instant::now();
        // In this order: a phrase puts its connection down first and then
        // looks for who waits.
        self.waiting.fetch_add(1, Ordering::SeqCst);
        let behind_a_phrase = self.working.load(Ordering::SeqCst);
        self.close_request();
        let guard = lock(inner);
        self.waiting.fetch_sub(1, Ordering::SeqCst);
        if behind_a_phrase {
            log::info!(
                "Waited {} ms for all-day listening to make room",
                since.elapsed().as_millis()
            );
        }
        guard
    }

    fn close_request(&self) {
        if let Some(request) = lock(&self.request).as_ref() {
            let _ = request.shutdown(Shutdown::Both);
        }
    }

    fn someone_waits(&self) -> bool {
        self.waiting.load(Ordering::SeqCst) > 0
    }
}

/// Marks the engine as held by a phrase while it lives.
struct Working<'a>(&'a Background);

impl<'a> Working<'a> {
    fn new(background: &'a Background) -> Self {
        background.working.store(true, Ordering::SeqCst);
        Self(background)
    }
}

impl Drop for Working<'_> {
    fn drop(&mut self) {
        *lock(&self.0.request) = None;
        self.0.working.store(false, Ordering::SeqCst);
    }
}

/// How long the Parakeet program may go on with a phrase while a dictation
/// waits: as long as loading its model took the last time.
fn patience(last_load_ms: Option<u64>) -> Duration {
    Duration::from_millis(last_load_ms.unwrap_or(2_000).clamp(500, 10_000))
}

impl WarmTranscriber {
    /// The text of a phrase of 16 kHz sound. The Parakeet program is handed
    /// the sound in `file`, which is gone when this returns.
    pub(crate) fn transcribe_in_background(
        &self,
        samples: &[f32],
        file: &Path,
    ) -> Result<String, NoText> {
        let shared = &self.shared;
        let settings = current_settings(shared).ok_or(NoText::NotNow)?;
        let mut request = selected_request(shared, &settings).ok_or(NoText::NotNow)?;
        request.filler = None;
        let config = EngineConfig::for_request(&request);
        if self.has_to_wait() || dictation_in_progress(shared) {
            return Err(NoText::NotNow);
        }
        let mut inner = try_lock(&self.inner).ok_or(NoText::NotNow)?;
        let there = inner
            .slot
            .resident_mut()
            .is_some_and(|resident| resident.config() == &config && !resident.has_exited());
        if !there {
            drop(inner);
            self.ask_to_load();
            return Err(NoText::NotNow);
        }
        if unused_for_too_long(shared, &inner) {
            return Err(NoText::NotNow);
        }
        let _working = Working::new(&shared.background);
        let patience = patience(
            inner
                .measurements
                .get(&config.model_id)
                .and_then(|measured| measured.load_ms),
        );
        let wav = wav(samples).map_err(NoText::Failed)?;
        let answer = match inner.slot.resident_mut() {
            Some(EngineProcess::Whisper(server)) => {
                self.ask_whisper(server.port, &server.request_path, &request, &wav)
            }
            Some(EngineProcess::Parakeet(sidecar)) => {
                let answer = self.ask_parakeet(sidecar, file, &wav, patience);
                if answer.is_none() {
                    // Its answer would be taken for the next one's.
                    inner.slot.unload();
                    shared.after_unload();
                    self.publish(None);
                }
                answer.unwrap_or_else(|| Err("no answer in time".to_string()))
            }
            None => return Err(NoText::NotNow),
        };
        // A request that was cut off reports a failure, which it was not.
        answer.map_err(|error| match self.has_to_wait() {
            true => NoText::NotNow,
            false => NoText::Failed(error),
        })
    }

    /// Nobody wants the phrase being worked on any more: what can be stopped
    /// is, and the next one is started as ever.
    pub(crate) fn drop_background_phrase(&self) {
        self.shared.background.close_request();
    }

    /// Scribe closes: ends the phrase being worked on, and starts no other.
    pub(crate) fn end_background(&self) {
        self.shared.background.closed.store(true, Ordering::SeqCst);
        self.shared.background.close_request();
    }

    fn has_to_wait(&self) -> bool {
        let background = &self.shared.background;
        background.someone_waits()
            || background.closed.load(Ordering::SeqCst)
            || self.shared.quitting()
    }

    /// The model should be loaded and is not: it ended by itself, or the last
    /// load failed. A dictation would load it too.
    fn ask_to_load(&self) {
        {
            let mut asked = lock(&self.shared.background.asked_to_load);
            if asked.is_some_and(|at| at.elapsed() < ASK_TO_LOAD) {
                return;
            }
            *asked = Some(Instant::now());
        }
        self.load_if_kept();
    }

    fn ask_whisper(
        &self,
        port: u16,
        request_path: &str,
        request: &WhisperRequest,
        wav: &[u8],
    ) -> Result<String, String> {
        let failed = |error: std::io::Error| format!("whisper-server request failed. {error}");
        let mut stream = TcpStream::connect((SERVER_HOST, port)).map_err(failed)?;
        stream
            .set_read_timeout(Some(PHRASE_LIMIT))
            .map_err(failed)?;
        *lock(&self.shared.background.request) = Some(stream.try_clone().map_err(failed)?);
        // Whoever came before the line above could not close it.
        if self.has_to_wait() {
            return Err("not started".to_string());
        }
        stream
            .write_all(&post(port, request_path, &inference_fields(request), wav))
            .map_err(failed)?;
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).map_err(failed)?;
        let text = json_of(&answer)?;
        let parsed: InferenceResponse = serde_json::from_slice(text).map_err(|error| {
            format!(
                "Could not parse whisper-server response: {}.",
                CommandError::json_problem(&error)
            )
        })?;
        Ok(whisper::normalize_transcript_text(&parsed.text))
    }

    /// `None` when it was given up on: its answer may still come.
    fn ask_parakeet(
        &self,
        sidecar: &mut ParakeetProcess,
        path: &Path,
        wav: &[u8],
        patience: Duration,
    ) -> Option<Result<String, String>> {
        let _gone = RemoveFile(path);
        let sent = fs::write(path, wav)
            .map_err(|error| format!("Could not write a phrase. {error}"))
            .and_then(|()| sidecar.send(path));
        if let Err(error) = sent {
            return Some(Err(error));
        }
        let started = Instant::now();
        let mut waited_for = None;
        loop {
            if let Some(reply) = sidecar.reply_within(LOOK) {
                return Some(reply.map(|reply| whisper::normalize_transcript_text(&reply.text)));
            }
            let background = &self.shared.background;
            if background.someone_waits() {
                let since = *waited_for.get_or_insert_with(Instant::now);
                if since.elapsed() >= patience {
                    return None;
                }
            } else if self.has_to_wait() || started.elapsed() >= PHRASE_LIMIT {
                return None;
            }
        }
    }
}

struct RemoveFile<'a>(&'a Path);

impl Drop for RemoveFile<'_> {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.0);
    }
}

/// With "Keep the speech model loaded" off: whether the model should be
/// unloaded by now. The watchdog needs the engine to itself for that, which
/// one phrase after the other would never leave it.
fn unused_for_too_long(shared: &Shared, inner: &Inner) -> bool {
    let after = lock(&shared.live)
        .selection
        .as_ref()
        .and_then(|selection| selection.unload_after);
    after.is_some_and(|after| inner.last_used.is_none_or(|used| used.elapsed() >= after))
}

/// 16-bit sound at 16 kHz, as dictation sends it.
fn wav(samples: &[f32]) -> Result<Vec<u8>, String> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: crate::audio::TARGET_SAMPLE_RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let failed = |error: hound::Error| format!("Could not prepare a phrase. {error}");
    let mut file = std::io::Cursor::new(Vec::new());
    let mut writer = hound::WavWriter::new(&mut file, spec).map_err(failed)?;
    for sample in samples {
        let sample = (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16;
        writer.write_sample(sample).map_err(failed)?;
    }
    writer.finalize().map_err(failed)?;
    Ok(file.into_inner())
}

/// The request `transcribe_via_server` makes, written by hand: reqwest's
/// blocking client gives no way to close a connection from another thread.
fn post(port: u16, request_path: &str, fields: &[(&str, String)], wav: &[u8]) -> Vec<u8> {
    let boundary = uuid::Uuid::new_v4().simple().to_string();
    let mut body = Vec::with_capacity(wav.len() + 1024);
    for (name, value) in fields {
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
            )
            .as_bytes(),
        );
    }
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"audio.wav\"\r\nContent-Type: audio/wav\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(wav);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    let mut request = format!(
        "POST {request_path}/inference HTTP/1.1\r\nHost: {SERVER_HOST}:{port}\r\nConnection: close\r\nContent-Type: multipart/form-data; boundary={boundary}\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    request.extend_from_slice(&body);
    request
}

/// The body of a whole HTTP answer that says 200. Neither it nor anything of
/// it is in the error.
fn json_of(answer: &[u8]) -> Result<&[u8], String> {
    const END: &[u8] = b"\r\n\r\n";
    let end = answer
        .windows(END.len())
        .position(|window| window == END)
        .ok_or("whisper-server gave no answer.")?;
    let status = answer[..end]
        .split(|byte| *byte == b' ')
        .nth(1)
        .and_then(|status| std::str::from_utf8(status).ok()?.parse::<u16>().ok());
    match status {
        Some(200) => Ok(&answer[end + END.len()..]),
        Some(status) => Err(format!("whisper-server answered with HTTP {status}.")),
        None => Err("whisper-server gave an answer that is not HTTP.".to_string()),
    }
}

#[cfg(test)]
mod tests;
