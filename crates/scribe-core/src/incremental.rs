//! Incremental transcription: while the user is still talking, finished
//! phrases are cut at natural pauses, made into 16 kHz WAV segments in
//! memory (a file only for a path that reads one: Parakeet, or the
//! whisper-cli fallback), and transcribed in the background through the shared
//! [`WarmTranscriber`](crate::whisper_server::WarmTranscriber). On
//! stop only the tail phrase remains to transcribe, so stop-to-text latency
//! stays near-instant regardless of recording length.
//!
//! Architecture per recording session:
//! - The recording worker owns a [`WorkerLink`] (segmenter + sender). It cuts
//!   segments and hands their WAVs to the coordinator in order.
//! - A coordinator thread receives the segments, transcribes each one,
//!   accumulates the texts in order, and emits
//!   `scribe:partial-transcript` events as it goes.
//! - The dictation stop path looks the session up in the [`Registry`] and
//!   waits (bounded) for the assembled text. Any failure anywhere degrades
//!   gracefully to the existing full-clip transcription path.

use std::{
    collections::HashMap,
    fs,
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use crossbeam_channel::{bounded, unbounded, Receiver, RecvTimeoutError, Sender};
use serde::Serialize;

use crate::{
    audio::{self, AUTO_STOP_SPEECH_RMS, SILENCE_RMS_THRESHOLD},
    backend::BackendState,
    core::Core,
    error::CommandError,
    events::CoreEvent,
    host::Host,
    model_manager,
    whisper::{WavBytes, WhisperRequest},
};

// The pause threshold and length cap are now per-recording settings
// (`segment_pause_*` / `segment_max_ms`), passed into `Segmenter::new` from
// `start_session`. Why they are the dominant lever on "too much punctuation
// when I pause": each finalized segment is transcribed as a standalone clip, so
// Whisper closes it with sentence-final punctuation, and `join_segments` then
// concatenates them — planting a period/comma exactly where the cut happened. A
// short pause threshold (the old 350 ms) cut on nearly every mid-sentence
// hesitation, manufacturing sentence breaks all over normal speech; a longer
// one (default 3 s) lines segments up with deliberate sentence-ending pauses.
// Cutting stays pause-based (never a fixed time slice, which would cut mid-word
// and hand Whisper a truncated fragment); the length cap is only a safety net
// for speech with no qualifying pause, bounded to Whisper's ~30 s window so a
// segment can never be truncated.

/// When pause-based cutting is disabled, how much trailing audio to keep while
/// bounding the buffer at the length cap during speechless input. Independent
/// of the user's pause threshold.
const SILENCE_KEEP_MS: u64 = 1_000;
/// Trailing silence appended to each segment WAV. Whisper tends to drop the
/// final word when the audio ends abruptly mid-/right-after speech, which the
/// tail segment otherwise does.
const SEGMENT_TAIL_PAD_MS: u64 = 300;
/// How long the dictation stop path waits for the coordinator's assembled
/// text before falling back to full-clip transcription.
pub const RESULT_TIMEOUT: Duration = Duration::from_secs(15);

pub const PARTIAL_TRANSCRIPT_EVENT: &str = "scribe:partial-transcript";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartialTranscriptEvent {
    pub session_id: String,
    pub text: String,
    pub segments: u32,
    pub finalized: bool,
}

/// Emits a `scribe:partial-transcript` event. The dictation stop path
/// uses this for the final `finalized: true` event; the coordinator emits the
/// in-progress ones.
pub fn emit_partial_transcript(
    host: &dyn Host,
    session_id: &str,
    text: &str,
    segments: u32,
    finalized: bool,
) {
    host.emit(CoreEvent::PartialTranscript(PartialTranscriptEvent {
        session_id: session_id.to_string(),
        text: text.to_string(),
        segments,
        finalized,
    }));
}

/// Cuts a stream of audio chunks into transcribable segments. A segment is
/// finalized once it contains speech (any chunk RMS at or above
/// [`AUTO_STOP_SPEECH_RMS`]) and ends in `pause_ms` of continuous silence (when
/// pause-based cutting is enabled), or once it reaches `max_ms`. Silence-only
/// audio between segments is never accumulated.
struct Segmenter {
    sample_rate: u32,
    samples: Vec<f32>,
    speech_detected: bool,
    trailing_silence_samples: usize,
    /// Pause length that finalizes a segment, or `None` to disable pause-based
    /// cutting (segments then end only at `max_ms`).
    pause_ms: Option<u64>,
    /// Hard cap on segment length (Whisper-safe; the caller clamps it).
    max_ms: u64,
}

impl Segmenter {
    fn new(sample_rate: u32, pause_ms: Option<u64>, max_ms: u64) -> Self {
        Self {
            sample_rate,
            samples: Vec::new(),
            speech_detected: false,
            trailing_silence_samples: 0,
            pause_ms,
            max_ms,
        }
    }

    /// Feeds one chunk of mono samples at the source rate. Returns the
    /// finalized segment's samples when this chunk completed one.
    fn push_chunk(&mut self, chunk: &[f32]) -> Option<Vec<f32>> {
        if chunk.is_empty() || self.sample_rate == 0 {
            return None;
        }

        let rms = audio::chunk_rms(chunk);
        // Silence between segments never starts a new segment.
        if self.samples.is_empty() && rms < SILENCE_RMS_THRESHOLD {
            return None;
        }

        self.samples.extend_from_slice(chunk);
        if rms >= AUTO_STOP_SPEECH_RMS {
            self.speech_detected = true;
            self.trailing_silence_samples = 0;
        } else if rms >= SILENCE_RMS_THRESHOLD {
            // Not speech, but not silent either: the silence run is broken.
            self.trailing_silence_samples = 0;
        } else {
            self.trailing_silence_samples += chunk.len();
        }

        if let Some(pause_ms) = self.pause_ms {
            if self.speech_detected
                && audio::duration_ms(self.trailing_silence_samples, self.sample_rate) >= pause_ms
            {
                return Some(self.take_segment());
            }
        }

        if audio::duration_ms(self.samples.len(), self.sample_rate) >= self.max_ms {
            if self.speech_detected {
                return Some(self.take_segment_at_quietest_point());
            }
            // Speech never showed up: keep only a short tail so the buffer
            // stays bounded. Everything dropped is below the speech
            // threshold; the full recording still captures it.
            let keep = ((self.sample_rate as u64 * SILENCE_KEEP_MS) / 1_000) as usize;
            let drop = self.samples.len().saturating_sub(keep);
            self.samples.drain(..drop);
            self.trailing_silence_samples = self.trailing_silence_samples.min(self.samples.len());
        }

        None
    }

    /// Final flush at stop: whatever is left, with no trailing-silence
    /// requirement — but only when it actually contains speech.
    fn take_tail(&mut self) -> Option<Vec<f32>> {
        if self.speech_detected {
            Some(self.take_segment())
        } else {
            self.samples.clear();
            self.trailing_silence_samples = 0;
            None
        }
    }

    fn take_segment(&mut self) -> Vec<f32> {
        self.speech_detected = false;
        self.trailing_silence_samples = 0;
        std::mem::take(&mut self.samples)
    }

    /// The length cap was reached in speech with no qualifying pause. Cutting
    /// exactly at the cap can land inside a word, and each side is then
    /// transcribed as half a word ("inqu" + "iring"). So the cut goes at the
    /// quietest point of the last [`CAP_CUT_SEARCH_MS`] (the gap between two
    /// words), and the audio after it stays as the start of the next segment.
    /// Audio with no quieter point (a constant tone) is cut at the cap, as
    /// before.
    fn take_segment_at_quietest_point(&mut self) -> Vec<f32> {
        let cut = quietest_cut(&self.samples, self.sample_rate);
        let rest = self.samples.split_off(cut);
        let segment = std::mem::replace(&mut self.samples, rest);
        let window = window_samples(self.sample_rate);
        self.speech_detected = self
            .samples
            .chunks(window)
            .any(|chunk| audio::chunk_rms(chunk) >= AUTO_STOP_SPEECH_RMS);
        self.trailing_silence_samples = self.trailing_silence_samples.min(self.samples.len());
        segment
    }
}

/// How far back from the length cap to look for a quiet point to cut at.
/// Gaps between words come every fraction of a second in speech, so 3 s
/// always holds several, and a segment stays at least 22 s at the 25 s cap.
const CAP_CUT_SEARCH_MS: u64 = 3_000;
/// The window whose loudness is measured at each candidate cut point.
const CUT_WINDOW_MS: u64 = 20;

fn window_samples(sample_rate: u32) -> usize {
    ((sample_rate as u64 * CUT_WINDOW_MS / 1_000) as usize).max(1)
}

/// The index to cut `samples` at: the centre of the quietest window in the
/// last [`CAP_CUT_SEARCH_MS`], tried every half window from the end back.
/// A tie keeps the latest point, so audio with nothing quieter is cut at
/// its end. Costs one pass over 3 s of samples per cap cut.
fn quietest_cut(samples: &[f32], sample_rate: u32) -> usize {
    let half = (window_samples(sample_rate) / 2).max(1);
    let search = (sample_rate as u64 * CAP_CUT_SEARCH_MS / 1_000) as usize;
    let earliest = samples.len().saturating_sub(search).max(1);
    let mut best = (f32::INFINITY, samples.len());
    let mut point = samples.len();
    while point >= earliest {
        let around = &samples[point.saturating_sub(half)..(point + half).min(samples.len())];
        let rms = audio::chunk_rms(around);
        if rms < best.0 {
            best = (rms, point);
        }
        match point.checked_sub(half) {
            Some(next) => point = next,
            None => break,
        }
    }
    best.1
}

/// Joins per-segment transcripts into one text. Each segment is transcribed
/// on its own, so its text can start with what only makes sense attached to
/// the one before; the join repairs that:
/// - punctuation a segment starts with (", J. Dyer.") is dropped, and a
///   segment of punctuation alone (".") adds nothing;
/// - a contraction a segment starts with ("'re", "n't") is attached to the
///   word before it with no space ("they're");
/// - a segment that only repeats the words the text already ends with is
///   dropped: Whisper given near-silence tends to echo its prompt, which is
///   the text so far. A phrase said twice in a row across a long pause is
///   kept only once, a rare cost against a visible repeated tail.
fn join_segments(texts: &[String]) -> String {
    let mut joined = String::new();
    for text in texts {
        append_segment(&mut joined, text);
    }
    joined
}

fn append_segment(joined: &mut String, text: &str) {
    let piece = text.trim().trim_start_matches(|c: char| {
        matches!(c, ',' | '.' | ';' | ':' | '!' | '?') || c.is_whitespace()
    });
    if piece.is_empty() {
        return;
    }
    let words = comparable_words(piece);
    if words.is_empty() {
        // Nothing but symbols: keep it as said ("-", "&"), it is not an echo.
    } else {
        let before = comparable_words(joined);
        if before.ends_with(&words) {
            return;
        }
    }
    if joined.is_empty() {
        joined.push_str(piece);
    } else if starts_with_contraction(piece) {
        joined.push_str(piece);
    } else {
        joined.push(' ');
        joined.push_str(piece);
    }
}

/// Lowercased words with punctuation removed, for comparing texts.
fn comparable_words(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|word| {
            word.chars()
                .filter(|c| c.is_alphanumeric())
                .flat_map(char::to_lowercase)
                .collect::<String>()
        })
        .filter(|word| !word.is_empty())
        .collect()
}

/// Whether `piece` starts with an English contraction ending ("'s", "'re",
/// "n't", "'ll", "'ve", "'d", "'m"), straight or curly apostrophe.
fn starts_with_contraction(piece: &str) -> bool {
    let lower = piece.to_lowercase().replace('\u{2019}', "'");
    ["'s", "'re", "'t", "'ll", "'ve", "'d", "'m", "n't"]
        .iter()
        .any(|ending| {
            lower
                .strip_prefix(ending)
                .is_some_and(|rest| rest.chars().next().is_none_or(|c| !c.is_alphanumeric()))
        })
}

/// A segment's WAV: held in memory (`wav`), or written to `path` when
/// [`SEGMENTS_IN_MEMORY`] were already held. The warm Whisper server is
/// sent bytes in memory as they are; a path that reads a file (the
/// whisper-cli fallback, Parakeet) gets them written to `path`. The file
/// is deleted once the segment is done.
#[derive(Debug)]
struct Segment {
    path: PathBuf,
    wav: Option<WavBytes>,
    /// For a segment written to its file by the spill thread: whether the
    /// file was written, once it is. Dropping it before then has the spill
    /// thread delete the file once written.
    written: Option<Receiver<bool>>,
}

/// Live segments held in memory at once, queued or being transcribed: 2,
/// about 1.6 MB at the 25 s segment cap (16 kHz, 16-bit). When speech
/// outruns transcription (a slow CPU), later segments go to files as
/// before, so memory stays flat however far transcription falls behind.
const SEGMENTS_IN_MEMORY: usize = 2;

/// Segments waiting for the spill thread to write them, past the one it is
/// writing: 2. The recording worker never writes a file itself, so a disk
/// that stops answering never holds it up (the level meter, the stop rules
/// and the ceiling run on it); when the disk falls this far behind as
/// well, the live transcript is given up and the whole recording is
/// transcribed from its WAV at the stop, as when a segment fails. So at
/// most 5 segments are in memory (about 4 MB at the cap) and none is lost.
const SPILL_QUEUE: usize = 2;

/// A segment for the spill thread to write.
struct SpillJob {
    path: PathBuf,
    wav: Vec<u8>,
    written: Sender<bool>,
}

/// Writes segments to their files, in order, off the recording worker.
/// A file whose segment was dropped meanwhile (the session ended, or the
/// coordinator is gone) is deleted once written, so none is left behind.
/// Ends when the session's link is dropped.
fn run_spill(jobs: Receiver<SpillJob>, #[cfg(test)] gate: Option<Arc<Mutex<()>>>) {
    for job in jobs {
        #[cfg(test)]
        let _held = gate.as_ref().map(|gate| gate.lock());
        let ok = fs::write(&job.path, &job.wav).is_ok();
        if !ok || job.written.send(ok).is_err() {
            let _ = fs::remove_file(&job.path);
        }
    }
}

#[derive(Debug)]
enum Msg {
    /// An ordered, finished segment WAV (16 kHz mono PCM16) to transcribe.
    Segment(Segment),
    /// The worker could not produce a segment; the session must fall back.
    Fail,
    /// End of stream: all segments (including the tail) have been sent.
    Finish,
    /// Discard all pending work and exit.
    Cancel,
}

/// The coordinator's assembled output for one session.
#[derive(Debug, Clone)]
pub struct AssembledTranscript {
    pub text: String,
    pub segments: u32,
}

/// Handle the dictation stop path uses to collect (or cancel) a session.
pub struct SessionHandle {
    msg_tx: Sender<Msg>,
    result_rx: Receiver<Result<AssembledTranscript, ()>>,
}

impl SessionHandle {
    /// Waits for the coordinator's assembled transcript. Errors describe why
    /// the caller should fall back to full-clip transcription.
    pub fn wait(&self, timeout: Duration) -> Result<AssembledTranscript, String> {
        match self.result_rx.recv_timeout(timeout) {
            Ok(Ok(assembled)) => Ok(assembled),
            Ok(Err(())) => Err("a segment transcription failed".to_string()),
            Err(RecvTimeoutError::Timeout) => {
                Err(format!("timed out after {} s", timeout.as_secs()))
            }
            Err(RecvTimeoutError::Disconnected) => {
                Err("the coordinator exited without a result".to_string())
            }
        }
    }

    /// Tells the coordinator to discard all pending work. Safe to call after
    /// the coordinator has already exited.
    pub fn cancel(&self) {
        let _ = self.msg_tx.send(Msg::Cancel);
    }
}

/// Maps active session ids to their coordinator handles so the dictation stop
/// path (which only sees a serialized `RecordingResult`) can find them.
#[derive(Default)]
pub struct Registry {
    sessions: Mutex<HashMap<String, SessionHandle>>,
}

impl Registry {
    fn register(&self, session_id: String, handle: SessionHandle) {
        self.lock().insert(session_id, handle);
    }

    /// Removes and returns the session's handle. Each session is consumed at
    /// most once.
    pub fn take(&self, session_id: &str) -> Option<SessionHandle> {
        self.lock().remove(session_id)
    }

    /// Removes the session and cancels any pending coordinator work. Used
    /// when a recording ends without transcription (cancelled / too short).
    pub fn discard(&self, session_id: &str) {
        if let Some(handle) = self.take(session_id) {
            handle.cancel();
        }
    }

    /// Tests: a session whose coordinator has already assembled `text`.
    #[cfg(test)]
    pub(crate) fn insert_finished(&self, session_id: &str, text: &str) {
        let (msg_tx, _) = unbounded();
        let (result_tx, result_rx) = bounded(1);
        let _ = result_tx.send(Ok(AssembledTranscript {
            text: text.to_string(),
            segments: 1,
        }));
        self.register(session_id.to_string(), SessionHandle { msg_tx, result_rx });
    }

    /// Tests: whether the session is still registered.
    #[cfg(test)]
    pub(crate) fn contains(&self, session_id: &str) -> bool {
        self.lock().contains_key(session_id)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, SessionHandle>> {
        self.sessions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// The recording worker's side of a session: segments the live audio and
/// hands finished segment WAVs to the coordinator.
pub struct WorkerLink {
    session_id: String,
    temp_dir: PathBuf,
    msg_tx: Sender<Msg>,
    segmenter: Segmenter,
    next_segment: u32,
    failed: bool,
    /// Segments in memory, not yet done by the coordinator.
    in_memory: Arc<AtomicUsize>,
    /// The spill thread's queue, started at the first segment past
    /// [`SEGMENTS_IN_MEMORY`].
    spill: Option<Sender<SpillJob>>,
    /// Holds the spill thread before each write while a test holds it.
    #[cfg(test)]
    spill_gate: Option<Arc<Mutex<()>>>,
}

impl WorkerLink {
    /// Feeds one chunk of mono samples at the source rate.
    pub fn push_chunk(&mut self, chunk: &[f32]) {
        if self.failed {
            return;
        }
        if let Some(segment) = self.segmenter.push_chunk(chunk) {
            self.send_segment(segment);
        }
    }

    /// Flushes the tail segment (if it contains speech) and signals
    /// end-of-stream so the coordinator assembles its result.
    pub fn finish(mut self) {
        if !self.failed {
            if let Some(tail) = self.segmenter.take_tail() {
                self.send_segment(tail);
            }
        }
        let _ = self.msg_tx.send(Msg::Finish);
    }

    /// Discards the session (recording cancelled or too short).
    pub fn cancel(self) {
        let _ = self.msg_tx.send(Msg::Cancel);
    }

    fn send_segment(&mut self, samples: Vec<f32>) {
        let mut normalized =
            audio::normalize_to_whisper_wav_samples(samples, self.segmenter.sample_rate);
        let pad_samples = (audio::TARGET_SAMPLE_RATE as u64 * SEGMENT_TAIL_PAD_MS / 1_000) as usize;
        normalized.extend(std::iter::repeat_n(0.0, pad_samples));
        let path = self.temp_dir.join(format!(
            "{}-segment-{}.wav",
            self.session_id, self.next_segment
        ));
        self.next_segment += 1;

        let segment = audio::wav_bytes(&normalized).and_then(|wav| {
            if self.in_memory.load(Ordering::SeqCst) < SEGMENTS_IN_MEMORY {
                self.in_memory.fetch_add(1, Ordering::SeqCst);
                return Ok(Segment {
                    path,
                    wav: Some(WavBytes(Arc::new(wav))),
                    written: None,
                });
            }
            self.spill(path, wav)
        });
        match segment {
            Ok(segment) => {
                let _ = self.msg_tx.send(Msg::Segment(segment));
            }
            Err(error) => {
                log::warn!(
                    "Could not make incremental segment WAV for session {}; falling back to full-clip transcription. {}",
                    self.session_id,
                    error.message
                );
                self.failed = true;
                let _ = self.msg_tx.send(Msg::Fail);
            }
        }
    }

    /// Hands a segment to the spill thread to be written to `path`, never
    /// waiting: an error when the thread can't start or is
    /// [`SPILL_QUEUE`] behind (the session then falls back).
    fn spill(&mut self, path: PathBuf, wav: Vec<u8>) -> Result<Segment, CommandError> {
        let behind = || {
            CommandError::new(
                "recording_failed",
                "The disk is too far behind to keep the live segments.",
            )
        };
        if self.spill.is_none() {
            let (jobs_tx, jobs_rx) = bounded(SPILL_QUEUE);
            #[cfg(test)]
            let gate = self.spill_gate.clone();
            std::thread::Builder::new()
                .name("incremental-spill".into())
                .spawn(move || {
                    run_spill(
                        jobs_rx,
                        #[cfg(test)]
                        gate,
                    )
                })
                .map_err(|error| {
                    CommandError::new(
                        "recording_failed",
                        format!("Could not start writing the live segments. {error}"),
                    )
                })?;
            self.spill = Some(jobs_tx);
        }
        let (written_tx, written_rx) = bounded(1);
        let job = SpillJob {
            path: path.clone(),
            wav,
            written: written_tx,
        };
        self.spill
            .as_ref()
            .ok_or_else(behind)?
            .try_send(job)
            .map_err(|_| behind())?;
        Ok(Segment {
            path,
            wav: None,
            written: Some(written_rx),
        })
    }
}

/// Starts the per-session coordinator thread and registers its handle.
/// Returns the worker's link, or None when the coordinator could not start
/// (the caller then behaves exactly as if incremental were disabled).
pub fn start_session(
    core: &Core,
    session_id: &str,
    temp_dir: PathBuf,
    source_sample_rate: u32,
    pause_ms: Option<u64>,
    max_ms: u64,
) -> Option<WorkerLink> {
    let (msg_tx, msg_rx) = unbounded::<Msg>();
    let (result_tx, result_rx) = bounded::<Result<AssembledTranscript, ()>>(1);

    let registry_state = core.backend();
    registry_state.incremental().register(
        session_id.to_string(),
        SessionHandle {
            msg_tx: msg_tx.clone(),
            result_rx,
        },
    );

    let coordinator_core = core.clone();
    let coordinator_session = session_id.to_string();
    let in_memory = Arc::new(AtomicUsize::new(0));
    let spawned = std::thread::Builder::new()
        .name("incremental-transcribe".to_string())
        .spawn({
            let in_memory = in_memory.clone();
            move || {
                run_coordinator(
                    coordinator_core,
                    coordinator_session,
                    msg_rx,
                    result_tx,
                    in_memory,
                )
            }
        });

    if let Err(error) = spawned {
        log::warn!(
            "Could not start incremental transcription coordinator for session {}; falling back to full-clip transcription. {}",
            session_id,
            error
        );
        registry_state.incremental().take(session_id);
        return None;
    }

    log::info!(
        "Incremental transcription active for session {} (segment pause {}, cap {} ms)",
        session_id,
        match pause_ms {
            Some(ms) => format!("{} ms", ms),
            None => "disabled".to_string(),
        },
        max_ms
    );
    Some(WorkerLink {
        session_id: session_id.to_string(),
        temp_dir,
        msg_tx,
        segmenter: Segmenter::new(source_sample_rate, pause_ms, max_ms),
        next_segment: 0,
        failed: false,
        in_memory,
        spill: None,
        #[cfg(test)]
        spill_gate: None,
    })
}

/// Settings and model resolved once per session, at the first segment.
struct SegmentContext {
    engine: crate::models::EngineKind,
    model_id: String,
    model_path: PathBuf,
    language: String,
    translate: bool,
    vocabulary_prompt: String,
    // FILLER: gate, captured once when the session starts.
    filler: Option<crate::filler::FillerConfig>,
    // GPU prefs, captured once so every segment in a session uses the same
    // backend (and so the warm server doesn't restart mid-session).
    gpu: crate::settings::GpuAcceleration,
    gpu_device_index: Option<u32>,
}

fn run_coordinator(
    core: Core,
    session_id: String,
    msg_rx: Receiver<Msg>,
    result_tx: Sender<Result<AssembledTranscript, ()>>,
    in_memory: Arc<AtomicUsize>,
) {
    // A segment is done: its file goes, and one held in memory makes room.
    let done = |segment: Segment| {
        let _ = fs::remove_file(&segment.path);
        if segment.wav.is_some() {
            in_memory.fetch_sub(1, Ordering::SeqCst);
        }
    };
    let mut texts: Vec<String> = Vec::new();
    let mut segments: u32 = 0;
    let mut failed = false;
    let mut context: Option<SegmentContext> = None;

    loop {
        match msg_rx.recv() {
            Ok(Msg::Segment(segment)) => {
                // A segment the spill thread writes: wait for its file (on
                // this thread, never the recording worker's).
                if !failed
                    && segment
                        .written
                        .as_ref()
                        .is_some_and(|written| written.recv() != Ok(true))
                {
                    log::warn!(
                        "Could not write an incremental segment for session {}; falling back to full-clip transcription.",
                        session_id
                    );
                    failed = true;
                }
                if !failed {
                    let accumulated = join_segments(&texts);
                    match transcribe_segment(
                        &core,
                        &session_id,
                        &mut context,
                        &segment,
                        &accumulated,
                    ) {
                        Ok(text) => {
                            segments += 1;
                            if !text.is_empty() {
                                texts.push(text);
                            }
                            emit_partial_transcript(
                                core.host().as_ref(),
                                &session_id,
                                &join_segments(&texts),
                                segments,
                                false,
                            );
                        }
                        Err(error) => {
                            log::warn!(
                                "Incremental segment transcription failed for session {}; falling back to full-clip transcription. {}",
                                session_id,
                                error
                            );
                            failed = true;
                        }
                    }
                }
                done(segment);
            }
            Ok(Msg::Fail) => failed = true,
            Ok(Msg::Finish) => {
                let result = if failed {
                    Err(())
                } else {
                    Ok(AssembledTranscript {
                        text: join_segments(&texts),
                        segments,
                    })
                };
                let _ = result_tx.send(result);
                break;
            }
            Ok(Msg::Cancel) | Err(_) => break,
        }
    }

    // Session over (finish, cancel, or all senders gone): delete any segment
    // files still queued so nothing is left behind in the temp dir.
    while let Ok(message) = msg_rx.try_recv() {
        if let Msg::Segment(segment) = message {
            done(segment);
        }
    }
}

fn transcribe_segment(
    core: &Core,
    session_id: &str,
    context: &mut Option<SegmentContext>,
    segment: &Segment,
    accumulated: &str,
) -> Result<String, String> {
    if context.is_none() {
        *context = Some(segment_context(
            core.host().as_ref(),
            core.backend(),
            session_id,
        )?);
    }
    let context = context.as_ref().expect("segment context resolved above");
    // Parakeet's sidecar reads a file; Whisper's warm server is sent the
    // bytes (and its whisper-cli fallback writes them out if it runs).
    let wav = match &segment.wav {
        Some(wav) if context.engine == crate::models::EngineKind::Parakeet => {
            fs::write(&segment.path, wav.0.as_slice())
                .map_err(|error| format!("Could not write the segment WAV. {error}"))?;
            None
        }
        // In memory, or already a file (`None`).
        wav => wav.clone(),
    };

    let transcription = core
        .warm_transcriber()
        .transcribe(WhisperRequest {
            engine: context.engine,
            model_id: context.model_id.clone(),
            model_path: context.model_path.clone(),
            wav_path: segment.path.clone(),
            wav,
            language: context.language.clone(),
            translate: context.translate,
            vocabulary_prompt: crate::prompt_budget::prompt_with_context(
                &context.vocabulary_prompt,
                accumulated,
            ),
            filler: context.filler.clone(), // FILLER
            gpu: context.gpu,
            gpu_device_index: context.gpu_device_index,
        })
        .map_err(|error| error.message)?;

    Ok(transcription.text)
}

fn segment_context(
    host: &dyn Host,
    state: &BackendState,
    session_id: &str,
) -> Result<SegmentContext, String> {
    let db = state.db().map_err(|error| error.message)?;
    let settings = db.get_settings().map_err(|error| error.message)?;
    let (model_id, model_path) =
        model_manager::session_model_path(host, &db, session_id).map_err(|error| error.message)?;

    Ok(SegmentContext {
        engine: crate::models::catalog_model(&model_id)
            .map(|model| model.engine)
            .unwrap_or(crate::models::EngineKind::Whisper),
        model_id,
        model_path,
        language: crate::dictation::whisper_language(&settings.language),
        translate: settings.translate_to_english,
        filler: crate::filler::FillerConfig::from_settings(&settings),
        vocabulary_prompt: settings.vocabulary_prompt,
        gpu: settings.gpu_acceleration,
        gpu_device_index: settings.gpu_device_index,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 16_000;
    /// 20 ms chunks at 16 kHz, matching the trim window granularity.
    const CHUNK: usize = 320;
    /// Pause/cap the tests construct segmenters with, independent of the
    /// shipped defaults so the assertions don't drift if those change.
    const TEST_PAUSE_MS: u64 = 1_000;
    const TEST_MAX_MS: u64 = 25_000;

    /// A segmenter with pause-based cutting on, at the test pause/cap.
    fn new_segmenter() -> Segmenter {
        Segmenter::new(RATE, Some(TEST_PAUSE_MS), TEST_MAX_MS)
    }

    fn speech(ms: usize) -> Vec<f32> {
        vec![0.5; RATE as usize * ms / 1_000]
    }

    fn silence(ms: usize) -> Vec<f32> {
        vec![0.0; RATE as usize * ms / 1_000]
    }

    /// Above the silence threshold but below the speech threshold.
    fn quiet(ms: usize) -> Vec<f32> {
        vec![0.02; RATE as usize * ms / 1_000]
    }

    /// Trailing silence included in a finalized segment: the pause threshold
    /// rounded up to the 20 ms chunk that crossed it.
    fn silence_marker_len() -> usize {
        ((RATE as u64 * TEST_PAUSE_MS / 1_000) as usize).div_ceil(CHUNK) * CHUNK
    }

    /// Feeds samples in 20 ms chunks and collects every finalized segment.
    fn feed(segmenter: &mut Segmenter, samples: &[f32]) -> Vec<Vec<f32>> {
        samples
            .chunks(CHUNK)
            .filter_map(|chunk| segmenter.push_chunk(chunk))
            .collect()
    }

    #[test]
    fn finalizes_on_silence_after_speech() {
        let mut segmenter = new_segmenter();
        let mut audio = speech(1_000);
        // A pause comfortably past the finalize threshold.
        audio.extend(silence(TEST_PAUSE_MS as usize + 400));

        let segments = feed(&mut segmenter, &audio);

        // 1 s of speech plus the trailing-silence marker, rounded up to the
        // chunk that crossed the threshold.
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].len(), 16_000 + silence_marker_len());
        assert!(segmenter.take_tail().is_none());
    }

    #[test]
    fn brief_pause_below_threshold_does_not_split_a_segment() {
        // The punctuation-on-pauses fix: a short hesitation (well under the
        // pause threshold) must NOT finalize a segment, so Whisper sees one
        // continuous phrase and does not punctuate the gap. With the old 350 ms
        // threshold this pause would have cut a segment and planted a sentence
        // break here.
        let mut segmenter = new_segmenter();
        let pause = silence(TEST_PAUSE_MS as usize / 2);
        let mut audio = speech(1_000);
        audio.extend_from_slice(&pause);
        audio.extend(speech(1_000));

        let segments = feed(&mut segmenter, &audio);

        assert!(
            segments.is_empty(),
            "a sub-threshold hesitation must not split the segment"
        );
        // It all flushes as one segment at stop: both speech runs plus the
        // hesitation between them, transcribed together.
        let tail = segmenter.take_tail().expect("tail contains speech");
        assert_eq!(tail.len(), RATE as usize * 2 + pause.len());
    }

    #[test]
    fn pause_disabled_never_cuts_on_silence() {
        // With pause-based cutting off (the user's "disable the pause" setting),
        // even a long silence must not finalize a segment — only the length cap
        // (large here) can.
        let mut segmenter = Segmenter::new(RATE, None, TEST_MAX_MS);
        let mut audio = speech(1_000);
        audio.extend(silence(3_000));

        let segments = feed(&mut segmenter, &audio);

        assert!(
            segments.is_empty(),
            "pause-disabled must not cut on silence"
        );
        let tail = segmenter.take_tail().expect("tail contains speech");
        // The whole thing — speech and the long pause — stays one segment.
        assert_eq!(tail.len(), RATE as usize * 4);
    }

    #[test]
    fn length_cap_still_bounds_segments_when_pause_disabled() {
        // The safety cap is independent of pause cutting: a 2 s cap finalizes a
        // 2 s segment out of 3 s of continuous speech.
        let mut segmenter = Segmenter::new(RATE, None, 2_000);

        let segments = feed(&mut segmenter, &speech(3_000));

        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].len(), RATE as usize * 2);
        let tail = segmenter.take_tail().expect("tail contains speech");
        assert_eq!(tail.len(), RATE as usize);
    }

    #[test]
    fn does_not_finalize_without_speech() {
        let mut segmenter = new_segmenter();
        let mut audio = quiet(2_000);
        audio.extend(silence(1_000));

        let segments = feed(&mut segmenter, &audio);

        assert!(segments.is_empty());
        assert!(segmenter.take_tail().is_none());
    }

    #[test]
    fn finalizes_at_hard_cap_during_continuous_speech() {
        let mut segmenter = new_segmenter();

        let segments = feed(&mut segmenter, &speech(27_000));

        assert_eq!(segments.len(), 1);
        // Finalized at the 25 s cap (the first chunk that crosses it).
        assert_eq!(segments[0].len(), RATE as usize * 25);
        // The rest stays buffered as the next segment's start.
        let tail = segmenter.take_tail().expect("tail contains speech");
        assert_eq!(tail.len(), RATE as usize * 2);
    }

    #[test]
    fn hard_cap_without_speech_keeps_buffer_bounded_and_discards() {
        let mut segmenter = new_segmenter();

        let segments = feed(&mut segmenter, &quiet(60_000));

        assert!(segments.is_empty());
        assert!(segmenter.samples.len() <= RATE as usize * 25 + CHUNK);
        assert!(segmenter.take_tail().is_none());
    }

    #[test]
    fn leading_silence_is_never_accumulated() {
        let mut segmenter = new_segmenter();
        let mut audio = silence(1_000);
        audio.extend(speech(1_000));
        audio.extend(silence(TEST_PAUSE_MS as usize + 400));

        let segments = feed(&mut segmenter, &audio);

        // The leading second of silence is skipped entirely: the segment is
        // just the speech plus the trailing-silence marker.
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].len(), 16_000 + silence_marker_len());
    }

    #[test]
    fn tail_flushes_speech_without_silence_requirement() {
        let mut segmenter = new_segmenter();

        let segments = feed(&mut segmenter, &speech(300));

        assert!(segments.is_empty());
        let tail = segmenter.take_tail().expect("tail contains speech");
        assert_eq!(tail.len(), 4_800);
        // The tail consumed the buffer; a second flush yields nothing.
        assert!(segmenter.take_tail().is_none());
    }

    #[test]
    fn joins_segments_with_single_spaces_dropping_empties() {
        let texts = vec![
            " Hello there. ".to_string(),
            String::new(),
            "   ".to_string(),
            "Second phrase.".to_string(),
        ];

        assert_eq!(join_segments(&texts), "Hello there. Second phrase.");
        assert_eq!(join_segments(&[]), "");
    }

    /// How segments were joined before: trimmed, with one space between.
    fn old_join(texts: &[&str]) -> String {
        texts
            .iter()
            .map(|text| text.trim())
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn join(texts: &[&str]) -> String {
        join_segments(
            &texts
                .iter()
                .map(|text| text.to_string())
                .collect::<Vec<_>>(),
        )
    }

    /// Each pattern a segment boundary produced, before and after, on the
    /// same segment texts.
    #[test]
    fn segment_joins_repair_what_a_cut_leaves() {
        let cases: [(&[&str], &str, &str); 6] = [
            // A segment starting with a contraction.
            (
                &["I think they", "'re right."],
                "I think they 're right.",
                "I think they're right.",
            ),
            (
                &["The best in America", "'s history."],
                "The best in America 's history.",
                "The best in America's history.",
            ),
            (
                &["It just doesn", "\u{2019}t work."],
                "It just doesn \u{2019}t work.",
                "It just doesn\u{2019}t work.",
            ),
            // Punctuation alone, or leading a segment.
            (
                &["That was the first part.", ".", "Then the second."],
                "That was the first part. . Then the second.",
                "That was the first part. Then the second.",
            ),
            (
                &["We met on Monday.", ", and then we left."],
                "We met on Monday. , and then we left.",
                "We met on Monday. and then we left.",
            ),
            // A near-silent tail echoing the text before it.
            (
                &["Best regards, J. Dyer.", ", J. Dyer.", "J. Dyer."],
                "Best regards, J. Dyer. , J. Dyer. J. Dyer.",
                "Best regards, J. Dyer.",
            ),
        ];
        for (texts, before, after) in cases {
            assert_eq!(old_join(texts), before);
            assert_eq!(join(texts), after, "{texts:?}");
        }
    }

    /// The join leaves ordinary segments alone: a repeated word that is not
    /// the whole segment, a segment that only starts like the text's end,
    /// and words that start with an apostrophe-like ending but are words.
    #[test]
    fn segment_joins_keep_ordinary_text() {
        assert_eq!(
            join(&["I said no.", "No, I really mean it."]),
            "I said no. No, I really mean it."
        );
        // The known cost: a segment that is only the text's last words
        // again is taken for an echo.
        assert_eq!(
            join(&["Go to the store.", "The store."]),
            "Go to the store."
        );
        assert_eq!(
            join(&["Go to the store.", "The store is closed today."]),
            "Go to the store. The store is closed today."
        );
        assert_eq!(join(&["Tom said", "'sup to me."]), "Tom said 'sup to me.");
        assert_eq!(join(&["We", "don't know."]), "We don't know.");
    }

    /// Speech that runs past the cap with a short gap between words just
    /// before it: the segment is cut in that gap, not at the cap in the
    /// middle of the next word, and the word goes whole to the next
    /// segment. Before, the cut was at exactly 25 s.
    #[test]
    fn the_cap_cuts_in_the_gap_between_words_not_inside_one() {
        let mut segmenter = new_segmenter();
        // 24.5 s of speech, a 60 ms gap between two words, then a word
        // running across the 25 s cap to 26 s.
        let mut audio = speech(24_500);
        audio.extend(silence(60));
        let word_starts = audio.len();
        audio.extend(speech(1_440));

        let segments = feed(&mut segmenter, &audio);

        assert_eq!(segments.len(), 1);
        let cut = segments[0].len();
        assert!(
            (RATE as usize * 24_500 / 1_000..=word_starts).contains(&cut),
            "cut at sample {cut}, not in the gap"
        );
        assert!(cut < RATE as usize * 25, "cut at the cap, inside the word");
        // The whole word is the next segment's start, which knows it
        // holds speech.
        let tail = segmenter.take_tail().expect("tail contains speech");
        assert_eq!(cut + tail.len(), audio.len());
        assert!(tail[word_starts - cut..].iter().all(|&s| s == 0.5));
    }

    /// The quiet point is searched for only in the last 3 s: a gap earlier
    /// than that is never chosen, so a segment stays near the cap.
    #[test]
    fn the_cap_cut_looks_back_only_three_seconds() {
        let mut segmenter = Segmenter::new(RATE, None, TEST_MAX_MS);
        let mut audio = speech(20_000);
        audio.extend(silence(100));
        audio.extend(speech(6_000));

        let segments = feed(&mut segmenter, &audio);

        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].len(), RATE as usize * 25);
    }

    #[test]
    fn quietest_cut_finds_the_gap_and_ties_keep_the_end() {
        let rate = 48_000;
        let mut samples = vec![0.4; rate as usize * 10];
        let gap = rate as usize * 9;
        samples[gap..gap + rate as usize / 20].fill(0.0);
        let cut = quietest_cut(&samples, rate);
        assert!((gap..gap + rate as usize / 20).contains(&cut), "{cut}");

        let flat = vec![0.4; rate as usize * 10];
        assert_eq!(quietest_cut(&flat, rate), flat.len());
    }

    #[test]
    fn partial_transcripts_go_to_the_host_with_todays_payload() {
        let fixture = crate::dictation_state::test_parts::Fixture::new();

        emit_partial_transcript(fixture.host.as_ref(), "session-1", "Hello", 1, false);
        emit_partial_transcript(fixture.host.as_ref(), "session-1", "Hello there", 2, true);

        assert_eq!(
            fixture.sent(),
            [
                (
                    PARTIAL_TRANSCRIPT_EVENT,
                    serde_json::json!({
                        "sessionId": "session-1",
                        "text": "Hello",
                        "segments": 1,
                        "finalized": false,
                    })
                ),
                (
                    PARTIAL_TRANSCRIPT_EVENT,
                    serde_json::json!({
                        "sessionId": "session-1",
                        "text": "Hello there",
                        "segments": 2,
                        "finalized": true,
                    })
                ),
            ]
        );
    }

    /// A live segment goes to the coordinator as WAV bytes, with no file in
    /// the temp folder, and the bytes are those the segment's file had: the
    /// same samples, resampled and padded as before, so Whisper hears the
    /// same audio.
    #[test]
    fn a_segment_is_sent_from_memory_with_the_file_s_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let rate = 48_000;
        let (msg_tx, msg_rx) = unbounded::<Msg>();
        let mut link = WorkerLink {
            session_id: "memory".into(),
            temp_dir: dir.path().to_path_buf(),
            msg_tx,
            segmenter: Segmenter::new(rate, Some(TEST_PAUSE_MS), TEST_MAX_MS),
            next_segment: 0,
            failed: false,
            in_memory: Arc::new(AtomicUsize::new(0)),
            spill: None,
            spill_gate: None,
        };
        let samples: Vec<f32> = (0..rate as usize * 2)
            .map(|index| 0.5 * (index as f32 * 0.05).sin())
            .collect();
        link.send_segment(samples.clone());
        let Ok(Msg::Segment(segment)) = msg_rx.try_recv() else {
            panic!("no segment sent");
        };
        assert_eq!(
            fs::read_dir(dir.path()).unwrap().count(),
            0,
            "a segment file was written"
        );
        let mut expected = audio::normalize_to_whisper_wav_samples(samples, rate);
        let pad = (audio::TARGET_SAMPLE_RATE as u64 * SEGMENT_TAIL_PAD_MS / 1_000) as usize;
        expected.extend(std::iter::repeat_n(0.0, pad));
        let file = dir.path().join("expected.wav");
        audio::write_wav(&file, &expected).unwrap();
        assert!(
            *segment.wav.unwrap().0 == fs::read(&file).unwrap(),
            "the segment's bytes differ from its file's"
        );
        assert_eq!(segment.path, dir.path().join("memory-segment-0.wav"));
    }

    /// A link for tests, its spill thread held at `gate` while it is held.
    fn test_link(
        dir: &std::path::Path,
        session: &str,
        rate: u32,
        in_memory: Arc<AtomicUsize>,
        gate: Option<Arc<Mutex<()>>>,
    ) -> (WorkerLink, Receiver<Msg>) {
        let (msg_tx, msg_rx) = unbounded::<Msg>();
        let link = WorkerLink {
            session_id: session.into(),
            temp_dir: dir.to_path_buf(),
            msg_tx,
            segmenter: Segmenter::new(rate, Some(TEST_PAUSE_MS), TEST_MAX_MS),
            next_segment: 0,
            failed: false,
            in_memory,
            spill: None,
            spill_gate: gate,
        };
        (link, msg_rx)
    }

    /// Sends a segment, then waits until the spill thread (if it has
    /// one queued) has taken it, so the queue's count is exact.
    fn send_and_hand_over(link: &mut WorkerLink, samples: &[f32]) {
        link.send_segment(samples.to_vec());
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while link.spill.as_ref().is_some_and(|jobs| !jobs.is_empty()) {
            assert!(
                std::time::Instant::now() < deadline,
                "the spill thread never took it"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn segments_sent(msg_rx: &Receiver<Msg>) -> Vec<Segment> {
        msg_rx
            .try_iter()
            .map(|message| match message {
                Msg::Segment(segment) => segment,
                other => panic!("{other:?}"),
            })
            .collect()
    }

    /// Transcription slower than speech: at most `SEGMENTS_IN_MEMORY`
    /// segments are held in memory at once; the next ones go to files with
    /// the same bytes, written by the spill thread, and a segment the
    /// coordinator is done with makes room in memory again. No segment is
    /// lost, and none is left on disk when the session ends with segments
    /// still queued.
    #[test]
    fn segments_past_the_memory_bound_go_to_files() {
        let dir = tempfile::tempdir().unwrap();
        let rate = 16_000;
        let in_memory = Arc::new(AtomicUsize::new(0));
        let (mut link, msg_rx) = test_link(dir.path(), "bound", rate, in_memory.clone(), None);
        let samples: Vec<f32> = (0..rate as usize)
            .map(|index| 0.5 * (index as f32 * 0.05).sin())
            .collect();
        // Five segments while none is transcribed.
        for _ in 0..5 {
            send_and_hand_over(&mut link, &samples);
        }
        let segments = segments_sent(&msg_rx);
        assert_eq!(segments.len(), 5);
        let held = segments.iter().filter(|s| s.wav.is_some()).count();
        assert_eq!(held, SEGMENTS_IN_MEMORY);
        assert_eq!(in_memory.load(Ordering::SeqCst), SEGMENTS_IN_MEMORY);
        let in_memory_bytes = segments[0].wav.clone().unwrap().0;
        for (index, segment) in segments.iter().enumerate() {
            match &segment.wav {
                Some(_) => assert!(index < SEGMENTS_IN_MEMORY, "segment {index}"),
                None => {
                    let written = segment.written.as_ref().unwrap().recv();
                    assert_eq!(written, Ok(true), "segment {index}");
                    assert_eq!(
                        fs::read(&segment.path).unwrap(),
                        *in_memory_bytes,
                        "segment {index}'s file"
                    );
                }
            }
        }

        // The session is cancelled with them all still queued: the
        // coordinator gives the count back and deletes every file.
        let (queue_tx, queue_rx) = unbounded::<Msg>();
        queue_tx.send(Msg::Cancel).unwrap();
        for segment in segments {
            queue_tx.send(Msg::Segment(segment)).unwrap();
        }
        let core = crate::core::test_core::TestCore::new();
        let (result_tx, _result_rx) = bounded(1);
        run_coordinator(
            core.core.clone(),
            "bound".into(),
            queue_rx,
            result_tx,
            in_memory.clone(),
        );
        assert_eq!(in_memory.load(Ordering::SeqCst), 0);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);

        // Room again: the next segment is held in memory.
        link.send_segment(samples);
        let Ok(Msg::Segment(segment)) = msg_rx.try_recv() else {
            panic!("no segment sent");
        };
        assert!(segment.wav.is_some());
    }

    /// A disk that stops answering while transcription is behind: the
    /// recording worker never waits for it. With 2 segments in memory, one
    /// held by the stuck spill thread and 2 queued for it, the next
    /// segment gives the live transcript up (`Fail`: the whole recording is
    /// transcribed from its WAV at the stop) instead of waiting or holding
    /// more. When the disk answers, the queued files are written, and one
    /// whose segment was dropped meanwhile (the coordinator gone) is
    /// deleted once written: nothing is left behind.
    #[test]
    fn a_frozen_disk_never_holds_the_recording_worker_up() {
        let dir = tempfile::tempdir().unwrap();
        let rate = 16_000;
        let gate = Arc::new(Mutex::new(()));
        let held = gate.lock().unwrap();
        let in_memory = Arc::new(AtomicUsize::new(0));
        let (mut link, msg_rx) = test_link(
            dir.path(),
            "frozen",
            rate,
            in_memory.clone(),
            Some(gate.clone()),
        );
        let samples: Vec<f32> = (0..rate as usize)
            .map(|index| 0.5 * (index as f32 * 0.05).sin())
            .collect();
        // 2 in memory, 1 taken by the spill thread (stuck at the gate),
        // 2 queued for it: all sent while the disk is frozen.
        for _ in 0..SEGMENTS_IN_MEMORY + 1 {
            send_and_hand_over(&mut link, &samples);
        }
        for _ in 0..SPILL_QUEUE {
            link.send_segment(samples.clone());
        }
        assert!(!link.failed);
        // One more: the worker does not wait, the live transcript is
        // given up.
        link.send_segment(samples.clone());
        assert!(link.failed);
        let messages: Vec<Msg> = msg_rx.try_iter().collect();
        assert!(matches!(messages.last(), Some(Msg::Fail)), "{messages:?}");
        let mut segments: Vec<Segment> = messages
            .into_iter()
            .filter_map(|message| match message {
                Msg::Segment(segment) => Some(segment),
                _ => None,
            })
            .collect();
        assert_eq!(segments.len(), SEGMENTS_IN_MEMORY + 1 + SPILL_QUEUE);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);

        // The first queued one is dropped before its file is written.
        let dropped = segments.remove(SEGMENTS_IN_MEMORY + 1);
        let dropped_path = dropped.path.clone();
        drop(dropped);
        drop(held);
        for segment in &segments[SEGMENTS_IN_MEMORY..] {
            assert_eq!(segment.written.as_ref().unwrap().recv(), Ok(true));
            assert!(segment.path.exists());
        }
        // Written in order: the dropped one was handled before the last.
        assert!(!dropped_path.exists(), "a dropped segment's file was left");
        assert_eq!(in_memory.load(Ordering::SeqCst), SEGMENTS_IN_MEMORY);
    }

    /// A request with the WAV in memory and no file: whisper-cli, which
    /// reads a file, gets the bytes written to the request's path first.
    #[test]
    fn the_whisper_cli_fallback_gets_the_segment_as_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("segment.wav");
        let model = dir.path().join("model.bin");
        fs::write(&model, b"not a model").unwrap();
        let bytes = audio::wav_bytes(&[0.1; 1_600]).unwrap();
        let request = WhisperRequest {
            engine: crate::models::EngineKind::Whisper,
            model_id: "tiny.en".into(),
            model_path: model,
            wav_path: wav.clone(),
            wav: Some(WavBytes(bytes.clone().into())),
            language: "en".into(),
            translate: false,
            vocabulary_prompt: String::new(),
            filler: None,
            gpu: crate::settings::GpuAcceleration::Off,
            gpu_device_index: None,
        };
        assert!(request.has_audio());
        let root = dir.path();
        let host = crate::host::RecordingHost::new(
            crate::paths::Paths::from_parts(
                root.join("data"),
                root.join("cache"),
                root.join("logs"),
                None,
                None,
            ),
            crate::host::Flavor::Stable,
        );
        // No whisper-cli in tests: it fails after the file is there.
        let _ = crate::whisper::transcribe(&host, request);
        assert_eq!(fs::read(&wav).unwrap(), bytes);
    }
}
