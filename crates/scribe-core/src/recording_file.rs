//! A recording goes to its WAV file while it is being made, so memory stays
//! flat however long the person talks (before, the whole recording was kept
//! at the microphone's rate until the stop: about 11 MB a minute at 48 kHz).
//!
//! The recording worker (`audio::recording_worker`) hands each buffer of
//! mono samples at the microphone's rate to a [`RecordingWriter`], whose
//! thread does what the stop used to do over the whole recording, as the
//! audio arrives: it finds the silence to trim, converts the rest to
//! 16 kHz and appends it to `<session>.partial.wav` in the temp recordings
//! folder. The stop renames the finished file to `<session>.wav`.
//!
//! The saved WAV is the same, sample for sample, as the one the stop wrote
//! from memory (`audio::tests::streamed_recording_matches_the_whole_buffer`):
//!
//! - Leading silence: until the first loud 20 ms window, the file holds the
//!   whole recording from its first sample (all of it is kept when no
//!   window is ever loud), and the last [`TRIM_PADDING_MS`] plus one window
//!   are kept in memory. At the first loud window the file starts over from
//!   the padding before it, with a fresh resampler, exactly where the
//!   trimmed recording began.
//! - Trailing silence: audio more than [`TRIM_PADDING_MS`] past the last
//!   loud window is held back from the resampler, because the stop would
//!   cut it and the resampler's last samples depend on where the recording
//!   ends. Speech that follows releases it into the file; the stop drops
//!   it. Up to [`HELD_IN_MEMORY_MS`] of it stays in memory; a longer pause
//!   goes to `<session>.partial.spool` and is read back from there.
//! - The resampler is fed the same 4096-frame blocks from the same first
//!   sample as before, and finished the same way, so its output is
//!   unchanged.
//!
//! The worker never waits on the disk for long: the writer's queue holds
//! [`WRITER_QUEUE`] buffers (about 2.5 s of audio). When it is full the
//! worker waits for room for up to [`DISK_STALL_LIMIT`] (the microphone's
//! callback never waits: it only queues buffers for the worker), and then
//! the recording fails as a failed write does: the error is reported at the
//! stop, which the worker asks for at once.
//!
//! A crash or a kill leaves `<session>.partial.wav`, valid up to its last
//! header update (once a second of saved audio). The next start moves it
//! into the failed recordings folder like a recording whose transcription
//! failed ([`keep_interrupted_recordings`]).

use std::{
    collections::VecDeque,
    fs::{self, File, OpenOptions},
    io::{self, BufWriter, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::Duration,
};

use crossbeam_channel::{bounded, Receiver, RecvTimeoutError, SendTimeoutError, Sender};
use rubato::{
    Resampler, SincFixedIn, SincInterpolationParameters, SincInterpolationType, WindowFunction,
};

use crate::{
    audio::{
        chunk_rms, SILENCE_RMS_THRESHOLD, TARGET_BITS_PER_SAMPLE, TARGET_CHANNELS,
        TARGET_SAMPLE_RATE,
    },
    error::CommandError,
};

/// Audio kept on each side of detected speech when trimming silence, so word
/// onsets and tails are not clipped.
pub(crate) const TRIM_PADDING_MS: u32 = 300;
/// RMS analysis window for silence trimming.
pub(crate) const TRIM_WINDOW_MS: u32 = 20;
/// Input frames the sinc resampler takes per call. Streaming the recording
/// through in fixed blocks keeps the resampler's own buffers small.
pub(crate) const RESAMPLE_CHUNK_FRAMES: usize = 4_096;
/// Trailing silence held back from the resampler in memory before it goes
/// to the spool file.
pub(crate) const HELD_IN_MEMORY_MS: u64 = 5_000;
/// Samples read back from the spool file at a time.
const SPOOL_READ_SAMPLES: usize = 65_536;
/// Buffers queued for the writer thread: about 2.5 s of 10 ms buffers.
pub(crate) const WRITER_QUEUE: usize = 256;
/// How long the recording worker waits for room in a full writer queue
/// before the recording fails.
pub(crate) const DISK_STALL_LIMIT: Duration = Duration::from_secs(5);
/// How long the stop waits for the writer to finish the file.
const FINISH_LIMIT: Duration = Duration::from_secs(15);
/// The header is brought up to date after this many saved samples (one
/// second), so a file left by a crash is a valid WAV of nearly all of it.
const CHECKPOINT_SAMPLES: usize = TARGET_SAMPLE_RATE as usize;
/// The size of the WAV header hound writes for 16-bit mono PCM.
const WAV_HEADER_BYTES: u64 = 44;

/// The suffix of a recording's file while it is being made.
pub(crate) const PARTIAL_SUFFIX: &str = ".partial.wav";
/// The suffix of the file a long pause is held in.
pub(crate) const SPOOL_SUFFIX: &str = ".partial.spool";

/// Where a session's files are.
#[derive(Debug, Clone)]
pub(crate) struct RecordingPaths {
    pub(crate) partial: PathBuf,
    pub(crate) spool: PathBuf,
    pub(crate) saved: PathBuf,
}

impl RecordingPaths {
    pub(crate) fn new(temp_dir: &Path, session_id: &str) -> Self {
        Self {
            partial: temp_dir.join(format!("{session_id}{PARTIAL_SUFFIX}")),
            spool: temp_dir.join(format!("{session_id}{SPOOL_SUFFIX}")),
            saved: temp_dir.join(format!("{session_id}.wav")),
        }
    }
}

/// The finished recording.
#[derive(Debug, Clone)]
pub(crate) struct SavedRecording {
    pub(crate) path: PathBuf,
    pub(crate) bytes: Option<u64>,
}

fn failed_write(error: impl std::fmt::Display) -> CommandError {
    CommandError::new(
        "recording_failed",
        format!("Could not write the recording to disk. {error}"),
    )
}

fn wav_error(error: hound::Error) -> io::Error {
    match error {
        hound::Error::IoError(error) => error,
        other => io::Error::other(other.to_string()),
    }
}

/// The 16 kHz WAV being written.
struct Output {
    path: PathBuf,
    writer: Option<hound::WavWriter<BufWriter<File>>>,
    /// Samples written since the file (re)started.
    written: usize,
    since_checkpoint: usize,
}

impl Output {
    fn create(path: PathBuf) -> io::Result<Self> {
        let mut output = Self {
            path,
            writer: None,
            written: 0,
            since_checkpoint: 0,
        };
        output.restart()?;
        Ok(output)
    }

    /// Empties the file and starts it again.
    fn restart(&mut self) -> io::Result<()> {
        // Closed before it is opened again.
        self.writer = None;
        let spec = hound::WavSpec {
            channels: TARGET_CHANNELS,
            sample_rate: TARGET_SAMPLE_RATE,
            bits_per_sample: TARGET_BITS_PER_SAMPLE,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(&self.path, spec).map_err(wav_error)?;
        writer.flush().map_err(wav_error)?;
        self.writer = Some(writer);
        self.written = 0;
        self.since_checkpoint = 0;
        Ok(())
    }

    fn write(&mut self, samples: &[f32]) -> io::Result<()> {
        // Tests: a disk that fills up after the first second.
        #[cfg(test)]
        if self
            .path
            .to_string_lossy()
            .contains(tests::SIMULATE_DISK_FULL)
            && self.written + samples.len() > CHECKPOINT_SAMPLES
        {
            return Err(io::Error::other("No space left on device (simulated)"));
        }
        let Some(writer) = self.writer.as_mut() else {
            return Err(io::Error::other("the recording file is closed"));
        };
        for sample in samples {
            // As `audio::write_wav` does.
            let sample = (sample.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16;
            writer.write_sample(sample).map_err(wav_error)?;
        }
        self.written += samples.len();
        self.since_checkpoint += samples.len();
        if self.since_checkpoint >= CHECKPOINT_SAMPLES {
            self.since_checkpoint = 0;
            writer.flush().map_err(wav_error)?;
        }
        Ok(())
    }

    fn finalize(mut self) -> io::Result<()> {
        match self.writer.take() {
            Some(writer) => writer.finalize().map_err(wav_error),
            None => Ok(()),
        }
    }

    /// Brings the header up to date and closes the file, keeping it.
    fn close(mut self) {
        if let Some(mut writer) = self.writer.take() {
            let _ = writer.flush();
        }
    }
}

/// The sinc resampler to 16 kHz, with the parameters Scribe always used
/// (also for incremental segments, `audio::resample_with_rubato`).
pub(crate) fn sinc_resampler(source_rate: u32) -> Option<SincFixedIn<f32>> {
    let params = SincInterpolationParameters {
        sinc_len: 128,
        f_cutoff: 0.95,
        interpolation: SincInterpolationType::Linear,
        oversampling_factor: 128,
        window: WindowFunction::BlackmanHarris2,
    };
    SincFixedIn::<f32>::new(
        TARGET_SAMPLE_RATE as f64 / source_rate as f64,
        1.0,
        params,
        RESAMPLE_CHUNK_FRAMES,
        1,
    )
    .ok()
}

/// The 16 kHz length of `len` samples at `source_rate`, as the whole-buffer
/// resamplers computed it.
fn converted_len(len: usize, source_rate: u32) -> usize {
    ((len as f64) * (TARGET_SAMPLE_RATE as f64) / (source_rate as f64))
        .round()
        .max(1.0) as usize
}

/// Converts the kept samples to 16 kHz as they come, exactly as
/// `audio::normalize_to_whisper_wav_samples` did over the whole trimmed
/// recording at the stop.
enum Converter {
    /// The microphone already records at 16 kHz.
    Copy,
    /// No rate: nothing is written, as before.
    Nothing,
    Sinc(Box<SincStream>),
    /// The sinc resampler could not be built: the linear fallback.
    Linear(LinearStream),
}

struct SincStream {
    resampler: SincFixedIn<f32>,
    source_rate: u32,
    block: Vec<f32>,
    buffer: Vec<Vec<f32>>,
    /// Samples fed in.
    fed: usize,
    /// Samples the resampler gave out (written, or in `held`).
    produced: usize,
    /// Output not written yet because the recording could still end short
    /// of it. Empty in practice: the resampler's output trails its input.
    held: Vec<f32>,
}

impl SincStream {
    fn new(resampler: SincFixedIn<f32>, source_rate: u32) -> Self {
        let buffer = resampler.output_buffer_allocate(true);
        Self {
            resampler,
            source_rate,
            block: Vec::with_capacity(RESAMPLE_CHUNK_FRAMES),
            buffer,
            fed: 0,
            produced: 0,
            held: Vec::new(),
        }
    }

    fn push(&mut self, mut samples: &[f32], output: &mut Output) -> io::Result<()> {
        while !samples.is_empty() {
            let take = (RESAMPLE_CHUNK_FRAMES - self.block.len()).min(samples.len());
            self.block.extend_from_slice(&samples[..take]);
            self.fed += take;
            samples = &samples[take..];
            if self.block.len() == RESAMPLE_CHUNK_FRAMES {
                let (_, written) = self
                    .resampler
                    .process_into_buffer(&[&self.block[..]], &mut self.buffer, None)
                    .map_err(io::Error::other)?;
                self.block.clear();
                self.produced += written;
                self.held.extend_from_slice(&self.buffer[0][..written]);
                // However the recording ends, it is at least this long.
                let at_least = converted_len(self.fed, self.source_rate);
                let ready = at_least.saturating_sub(output.written).min(self.held.len());
                output.write(&self.held[..ready])?;
                self.held.drain(..ready);
            }
        }
        Ok(())
    }

    /// Ends the stream the way the whole-buffer resampler did: the last
    /// partial block, then silence through the filter until the length is
    /// out, cut or padded to it.
    fn finish(&mut self, output: &mut Output) -> io::Result<()> {
        if self.fed == 0 {
            return Ok(());
        }
        let expected = converted_len(self.fed, self.source_rate);
        if !self.block.is_empty() {
            let (_, written) = self
                .resampler
                .process_partial_into_buffer(Some(&[&self.block[..]]), &mut self.buffer, None)
                .map_err(io::Error::other)?;
            self.block.clear();
            self.produced += written;
            self.held.extend_from_slice(&self.buffer[0][..written]);
        }
        while self.produced < expected {
            let (_, written) = self
                .resampler
                .process_partial_into_buffer(None::<&[&[f32]]>, &mut self.buffer, None)
                .map_err(io::Error::other)?;
            if written == 0 {
                break;
            }
            self.produced += written;
            self.held.extend_from_slice(&self.buffer[0][..written]);
        }
        let room = expected.saturating_sub(output.written);
        self.held.truncate(room);
        self.held.resize(room, 0.0);
        output.write(&self.held)?;
        self.held.clear();
        Ok(())
    }
}

/// `audio::resample_linear`, as the samples come.
struct LinearStream {
    source_rate: u32,
    step: f64,
    /// The samples from `base` on that later output still needs.
    window: VecDeque<f32>,
    base: usize,
    fed: usize,
    /// The next output sample's index.
    next: usize,
}

impl LinearStream {
    fn new(source_rate: u32) -> Self {
        Self {
            source_rate,
            step: source_rate as f64 / TARGET_SAMPLE_RATE as f64,
            window: VecDeque::new(),
            base: 0,
            fed: 0,
            next: 0,
        }
    }

    fn at(&self, index: usize) -> f32 {
        self.window[index - self.base]
    }

    fn sample(&self, index: usize, len: usize) -> f32 {
        let source_position = index as f64 * self.step;
        let left = source_position.floor() as usize;
        let right = (left + 1).min(len - 1);
        let fraction = (source_position - left as f64) as f32;
        let (left_sample, right_sample) = (self.at(left), self.at(right));
        left_sample + (right_sample - left_sample) * fraction
    }

    fn push(&mut self, samples: &[f32], output: &mut Output) -> io::Result<()> {
        self.window.extend(samples.iter().copied());
        self.fed += samples.len();
        let at_least = converted_len(self.fed, self.source_rate);
        let mut out = Vec::new();
        while self.next < at_least {
            let left = (self.next as f64 * self.step).floor() as usize;
            if left + 1 >= self.fed {
                break;
            }
            // Both neighbours are in: no end clamp can apply.
            out.push(self.sample(self.next, usize::MAX));
            self.next += 1;
        }
        self.forget_before_next();
        output.write(&out)
    }

    fn forget_before_next(&mut self) {
        let keep_from = ((self.next as f64 * self.step).floor() as usize).min(self.fed);
        while self.base < keep_from && !self.window.is_empty() {
            self.window.pop_front();
            self.base += 1;
        }
    }

    fn finish(&mut self, output: &mut Output) -> io::Result<()> {
        if self.fed == 0 {
            return Ok(());
        }
        let expected = converted_len(self.fed, self.source_rate);
        let mut out = Vec::with_capacity(expected.saturating_sub(self.next));
        while self.next < expected {
            out.push(self.sample(self.next, self.fed));
            self.next += 1;
        }
        output.write(&out)
    }
}

impl Converter {
    fn new(source_rate: u32) -> Self {
        if source_rate == 0 {
            Converter::Nothing
        } else if source_rate == TARGET_SAMPLE_RATE {
            Converter::Copy
        } else {
            match sinc_resampler(source_rate) {
                Some(resampler) => {
                    Converter::Sinc(Box::new(SincStream::new(resampler, source_rate)))
                }
                None => Converter::Linear(LinearStream::new(source_rate)),
            }
        }
    }

    fn push(&mut self, samples: &[f32], output: &mut Output) -> io::Result<()> {
        match self {
            Converter::Copy => output.write(samples),
            Converter::Nothing => Ok(()),
            Converter::Sinc(stream) => stream.push(samples, output),
            Converter::Linear(stream) => stream.push(samples, output),
        }
    }

    fn finish(&mut self, output: &mut Output) -> io::Result<()> {
        match self {
            Converter::Copy | Converter::Nothing => Ok(()),
            Converter::Sinc(stream) => stream.finish(output),
            Converter::Linear(stream) => stream.finish(output),
        }
    }
}

/// Samples waiting for the trim to decide whether they are kept: in memory
/// up to a limit, then in the spool file, oldest first.
struct Held {
    memory: VecDeque<f32>,
    memory_limit: usize,
    spool_path: PathBuf,
    spool: Option<File>,
    /// Samples in the spool file, and how many were read back.
    spooled: usize,
    read_back: usize,
    bytes: Vec<u8>,
}

impl Held {
    fn new(memory_limit: usize, spool_path: PathBuf) -> Self {
        Self {
            memory: VecDeque::new(),
            memory_limit,
            spool_path,
            spool: None,
            spooled: 0,
            read_back: 0,
            bytes: Vec::new(),
        }
    }

    fn len(&self) -> usize {
        self.memory.len() + self.spooled - self.read_back
    }

    fn push(&mut self, samples: &[f32]) -> io::Result<()> {
        if self.spooled == self.read_back && self.memory.len() + samples.len() <= self.memory_limit
        {
            self.memory.extend(samples.iter().copied());
            return Ok(());
        }
        if self.spool.is_none() {
            self.spool = Some(
                OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .truncate(true)
                    .open(&self.spool_path)?,
            );
        }
        let Some(spool) = self.spool.as_mut() else {
            return Ok(());
        };
        self.bytes.clear();
        for sample in samples {
            self.bytes.extend_from_slice(&sample.to_le_bytes());
        }
        spool.seek(SeekFrom::Start(self.spooled as u64 * 4))?;
        spool.write_all(&self.bytes)?;
        self.spooled += samples.len();
        Ok(())
    }

    /// Moves up to `count` of the oldest samples into `into`.
    fn take(&mut self, count: usize, into: &mut Vec<f32>) -> io::Result<()> {
        into.clear();
        while into.len() < count {
            if self.memory.is_empty() {
                self.refill()?;
                if self.memory.is_empty() {
                    break;
                }
            }
            let take = (count - into.len()).min(self.memory.len());
            into.extend(self.memory.drain(..take));
        }
        Ok(())
    }

    /// Reads the next part of the spool back into memory.
    fn refill(&mut self) -> io::Result<()> {
        let waiting = self.spooled - self.read_back;
        let Some(spool) = self.spool.as_mut() else {
            return Ok(());
        };
        if waiting == 0 {
            return Ok(());
        }
        let count = waiting.min(SPOOL_READ_SAMPLES);
        self.bytes.resize(count * 4, 0);
        spool.seek(SeekFrom::Start(self.read_back as u64 * 4))?;
        spool.read_exact(&mut self.bytes)?;
        self.memory.extend(
            self.bytes
                .chunks_exact(4)
                .map(|bytes| f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])),
        );
        self.read_back += count;
        if self.read_back == self.spooled {
            spool.set_len(0)?;
            self.spooled = 0;
            self.read_back = 0;
        }
        Ok(())
    }

    /// Drops everything held, and the spool file.
    fn clear(&mut self) {
        self.memory = VecDeque::new();
        if self.spool.take().is_some() || self.spooled > 0 {
            let _ = fs::remove_file(&self.spool_path);
        }
        self.spooled = 0;
        self.read_back = 0;
    }
}

/// The kept part of the recording, from its first kept sample on, going
/// into the converter as the trim lets it.
struct Stream {
    /// The first kept sample's index in the recording.
    start: usize,
    /// Kept up to here (an index in the recording); `None` keeps all.
    keep_until: Option<usize>,
    held: Held,
    /// Samples given to the converter.
    fed: usize,
    converter: Converter,
    scratch: Vec<f32>,
}

impl Stream {
    fn new(start: usize, keep_until: Option<usize>, source_rate: u32, held: Held) -> Self {
        Self {
            start,
            keep_until,
            held,
            fed: 0,
            converter: Converter::new(source_rate),
            scratch: Vec::new(),
        }
    }

    fn push(&mut self, samples: &[f32], received: usize, output: &mut Output) -> io::Result<()> {
        if self.keep_until.is_none() && self.held.len() == 0 {
            // Nothing to wait for: straight through.
            self.fed += samples.len();
            return self.converter.push(samples, output);
        }
        self.held.push(samples)?;
        self.release(received, output)
    }

    /// Feeds the converter everything now known to be kept.
    fn release(&mut self, received: usize, output: &mut Output) -> io::Result<()> {
        let kept = self.keep_until.unwrap_or(usize::MAX).min(received);
        let mut due = kept.saturating_sub(self.start).saturating_sub(self.fed);
        while due > 0 && self.held.len() > 0 {
            let mut scratch = std::mem::take(&mut self.scratch);
            self.held
                .take(due.min(RESAMPLE_CHUNK_FRAMES * 4), &mut scratch)?;
            if scratch.is_empty() {
                self.scratch = scratch;
                break;
            }
            due -= scratch.len();
            self.fed += scratch.len();
            let pushed = self.converter.push(&scratch, output);
            self.scratch = scratch;
            pushed?;
        }
        Ok(())
    }

    fn keep_until(&mut self, index: usize, received: usize, output: &mut Output) -> io::Result<()> {
        self.keep_until = Some(index);
        self.release(received, output)
    }

    fn finish(&mut self, output: &mut Output) -> io::Result<()> {
        self.held.clear();
        self.converter.finish(output)
    }
}

/// Finds the silence to trim as the windows come, exactly as
/// `audio::trim_silence` did over the whole recording.
struct Trim {
    window_len: usize,
    padding: usize,
    /// The window being filled, and where it starts in the recording.
    window: Vec<f32>,
    window_start: usize,
    /// Whether a window was loud yet.
    heard: bool,
    /// Until then: the samples a first loud window would keep before it,
    /// from `recent_start` on.
    recent: VecDeque<f32>,
    recent_start: usize,
}

impl Trim {
    fn new(source_rate: u32) -> Self {
        let window_len = ((source_rate as usize * TRIM_WINDOW_MS as usize) / 1_000).max(1);
        Self {
            window_len,
            padding: (source_rate as usize * TRIM_PADDING_MS as usize) / 1_000,
            window: Vec::with_capacity(window_len),
            window_start: 0,
            heard: false,
            recent: VecDeque::new(),
            recent_start: 0,
        }
    }
}

/// What a window decided.
enum Loud {
    /// The first loud window: the kept recording starts at `start`.
    First {
        start: usize,
        keep_until: usize,
    },
    Again {
        keep_until: usize,
    },
}

/// A recording's file while it is being made; driven by the writer thread
/// ([`RecordingWriter`]), and directly by tests.
pub(crate) struct RecordingFile {
    paths: RecordingPaths,
    source_rate: u32,
    trim: Option<Trim>,
    received: usize,
    stream: Stream,
    output: Output,
}

impl RecordingFile {
    pub(crate) fn create(
        paths: RecordingPaths,
        source_rate: u32,
        trim_silence: bool,
    ) -> io::Result<Self> {
        let output = Output::create(paths.partial.clone())?;
        let held = Held::new(held_limit(source_rate), paths.spool.clone());
        Ok(Self {
            source_rate,
            trim: (trim_silence && source_rate > 0).then(|| Trim::new(source_rate)),
            received: 0,
            stream: Stream::new(0, None, source_rate, held),
            output,
            paths,
        })
    }

    pub(crate) fn push(&mut self, samples: &[f32]) -> io::Result<()> {
        if samples.is_empty() {
            return Ok(());
        }
        self.received += samples.len();
        if let Some(trim) = self.trim.as_mut().filter(|trim| !trim.heard) {
            trim.recent.extend(samples.iter().copied());
        }
        self.stream.push(samples, self.received, &mut self.output)?;

        let mut rest = samples;
        while !rest.is_empty() {
            let Some(trim) = self.trim.as_mut() else {
                break;
            };
            let take = (trim.window_len - trim.window.len()).min(rest.len());
            trim.window.extend_from_slice(&rest[..take]);
            rest = &rest[take..];
            if trim.window.len() == trim.window_len {
                self.close_window()?;
            }
        }
        Ok(())
    }

    /// Judges the window being filled (full, or the last partial one at the
    /// stop) and starts the next.
    fn close_window(&mut self) -> io::Result<()> {
        let Some(trim) = self.trim.as_mut() else {
            return Ok(());
        };
        let start = trim.window_start;
        let end = start + trim.window.len();
        let loud = if trim.window.is_empty() {
            None
        } else if chunk_rms(&trim.window) >= SILENCE_RMS_THRESHOLD {
            let keep_until = end + trim.padding;
            Some(if trim.heard {
                Loud::Again { keep_until }
            } else {
                trim.heard = true;
                Loud::First {
                    start: start.saturating_sub(trim.padding),
                    keep_until,
                }
            })
        } else {
            if !trim.heard {
                // A later first loud window keeps at most the padding
                // before it.
                let keep_from = end.saturating_sub(trim.padding);
                while trim.recent_start < keep_from && !trim.recent.is_empty() {
                    trim.recent.pop_front();
                    trim.recent_start += 1;
                }
            }
            None
        };
        trim.window.clear();
        trim.window_start = end;

        match loud {
            None => Ok(()),
            Some(Loud::Again { keep_until }) => {
                self.stream
                    .keep_until(keep_until, self.received, &mut self.output)
            }
            Some(Loud::First { start, keep_until }) => self.start_at(start, keep_until),
        }
    }

    /// The first loud window: the file starts over at the trimmed start.
    fn start_at(&mut self, start: usize, keep_until: usize) -> io::Result<()> {
        let Some(trim) = self.trim.as_mut() else {
            return Ok(());
        };
        let recent = std::mem::take(&mut trim.recent);
        let recent_start = trim.recent_start;
        self.stream.held.clear();
        self.output.restart()?;
        let held = Held::new(held_limit(self.source_rate), self.paths.spool.clone());
        self.stream = Stream::new(start, Some(keep_until), self.source_rate, held);
        let mut skip = start.saturating_sub(recent_start);
        let (front, back) = recent.as_slices();
        for part in [front, back] {
            let skipped = skip.min(part.len());
            skip -= skipped;
            let part = &part[skipped..];
            if !part.is_empty() {
                self.stream.held.push(part)?;
            }
        }
        self.stream.release(self.received, &mut self.output)
    }

    /// Ends the recording: the last partial window, the converter's tail,
    /// the header, and the file renamed to `<session>.wav`.
    pub(crate) fn finish(mut self) -> io::Result<SavedRecording> {
        if self
            .trim
            .as_ref()
            .is_some_and(|trim| !trim.window.is_empty())
        {
            self.close_window()?;
        }
        self.stream.finish(&mut self.output)?;
        self.output.finalize()?;
        fs::rename(&self.paths.partial, &self.paths.saved)?;
        let bytes = fs::metadata(&self.paths.saved)
            .ok()
            .map(|metadata| metadata.len());
        Ok(SavedRecording {
            path: self.paths.saved,
            bytes,
        })
    }

    /// Deletes the recording.
    pub(crate) fn discard(mut self) {
        self.stream.held.clear();
        drop(self.output);
        remove_recording_files(&self.paths);
    }

    /// Keeps what was written (the header brought up to date) for the next
    /// start to move into the failed recordings; drops the rest.
    fn abandon(mut self) {
        self.stream.held.clear();
        self.output.close();
    }
}

fn held_limit(source_rate: u32) -> usize {
    (source_rate as u64 * HELD_IN_MEMORY_MS / 1_000) as usize
}

fn remove_recording_files(paths: &RecordingPaths) {
    for path in [&paths.partial, &paths.spool] {
        match fs::remove_file(path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => log::warn!("Could not delete {}: {error}", path.display()),
        }
    }
}

enum WriterMessage {
    Samples(Vec<f32>),
    Finish,
    Discard,
}

/// The recording worker's handle on the writer thread.
pub(crate) struct RecordingWriter {
    paths: RecordingPaths,
    queue: Option<Sender<WriterMessage>>,
    replies: Receiver<Result<Option<SavedRecording>, CommandError>>,
    /// Set by the writer when a write failed, and here when the queue
    /// stayed full.
    failed: Arc<AtomicBool>,
    /// Why, when this side saw it.
    error: Option<CommandError>,
}

impl RecordingWriter {
    /// Starts the writer thread for a session. The file is created on that
    /// thread; a failure there fails the recording like any write.
    pub(crate) fn start(
        temp_dir: &Path,
        session_id: &str,
        source_rate: u32,
        trim_silence: bool,
    ) -> Self {
        let paths = RecordingPaths::new(temp_dir, session_id);
        let (queue, messages) = bounded::<WriterMessage>(WRITER_QUEUE);
        let (reply, replies) = bounded(1);
        let failed = Arc::new(AtomicBool::new(false));
        let mut writer = Self {
            paths: paths.clone(),
            queue: Some(queue),
            replies,
            failed: failed.clone(),
            error: None,
        };
        let session = session_id.to_string();
        let spawned = thread::Builder::new()
            .name("scribe-recording-writer".to_string())
            .spawn(move || {
                run_writer(
                    paths,
                    source_rate,
                    trim_silence,
                    session,
                    messages,
                    reply,
                    failed,
                )
            });
        if let Err(error) = spawned {
            writer.fail(failed_write(format!(
                "The writer thread did not start. {error}"
            )));
        }
        writer
    }

    /// Whether the recording can no longer be saved.
    pub(crate) fn failed(&self) -> bool {
        self.failed.load(Ordering::SeqCst)
    }

    fn fail(&mut self, error: CommandError) {
        self.failed.store(true, Ordering::SeqCst);
        if self.error.is_none() {
            self.error = Some(error);
        }
        // The writer thread is gone or stuck: nothing more goes to it.
        self.queue = None;
    }

    /// Queues one buffer. Waits only while the queue is full, at most
    /// [`DISK_STALL_LIMIT`].
    pub(crate) fn push(&mut self, samples: Vec<f32>) {
        if samples.is_empty() || self.failed() {
            return;
        }
        let Some(queue) = self.queue.as_ref() else {
            return;
        };
        match queue.send_timeout(WriterMessage::Samples(samples), DISK_STALL_LIMIT) {
            Ok(()) => {}
            Err(SendTimeoutError::Timeout(_)) => self.fail(failed_write(format!(
                "The disk did not keep up for {} s.",
                DISK_STALL_LIMIT.as_secs()
            ))),
            Err(SendTimeoutError::Disconnected(_)) => {
                self.fail(failed_write("The writer thread stopped."))
            }
        }
    }

    fn request(&mut self, message: WriterMessage) -> Result<Option<SavedRecording>, CommandError> {
        if let Some(error) = self.error.clone() {
            return Err(error);
        }
        let Some(queue) = self.queue.take() else {
            return Err(failed_write("The writer thread stopped."));
        };
        if queue.send_timeout(message, FINISH_LIMIT).is_err() {
            return Err(failed_write("The writer thread stopped."));
        }
        match self.replies.recv_timeout(FINISH_LIMIT) {
            Ok(result) => result,
            Err(RecvTimeoutError::Timeout) => Err(failed_write(format!(
                "Saving it took longer than {} s.",
                FINISH_LIMIT.as_secs()
            ))),
            Err(RecvTimeoutError::Disconnected) => Err(failed_write("The writer thread stopped.")),
        }
    }

    /// Finishes the file: `<session>.wav`, or the error that stopped it.
    pub(crate) fn finish(mut self) -> Result<SavedRecording, CommandError> {
        self.request(WriterMessage::Finish)?
            .ok_or_else(|| failed_write("The writer thread stopped."))
    }

    /// Deletes the recording's files before returning, whatever happened
    /// to the writer.
    pub(crate) fn discard(mut self) {
        let paths = self.paths.clone();
        if self.error.is_none() && self.request(WriterMessage::Discard).is_ok() {
            return;
        }
        // The writer failed or did not answer: deleted from here (a writer
        // that failed has closed its file).
        drop(self.queue.take());
        remove_recording_files(&paths);
    }
}

fn run_writer(
    paths: RecordingPaths,
    source_rate: u32,
    trim_silence: bool,
    session_id: String,
    messages: Receiver<WriterMessage>,
    reply: Sender<Result<Option<SavedRecording>, CommandError>>,
    failed: Arc<AtomicBool>,
) {
    let mut error: Option<CommandError> = None;
    let mut file = match RecordingFile::create(paths.clone(), source_rate, trim_silence) {
        Ok(file) => Some(file),
        Err(cause) => {
            log::error!("Session {session_id}: could not create the recording file: {cause}");
            error = Some(failed_write(cause));
            failed.store(true, Ordering::SeqCst);
            None
        }
    };
    loop {
        let Ok(message) = messages.recv() else {
            // The worker went away without a stop: keep what was written.
            if let Some(file) = file.take() {
                file.abandon();
            }
            return;
        };
        match message {
            WriterMessage::Samples(samples) => {
                let Some(current) = file.as_mut() else {
                    continue;
                };
                if let Err(cause) = current.push(&samples) {
                    log::error!("Session {session_id}: writing the recording failed: {cause}");
                    error = Some(failed_write(cause));
                    failed.store(true, Ordering::SeqCst);
                    if let Some(file) = file.take() {
                        file.abandon();
                    }
                }
            }
            WriterMessage::Finish => {
                let result = match (file.take(), error.take()) {
                    (_, Some(error)) => Err(error),
                    (Some(file), None) => file.finish().map(Some).map_err(|cause| {
                        log::error!(
                            "Session {session_id}: finishing the recording file failed: {cause}"
                        );
                        failed_write(cause)
                    }),
                    (None, None) => Err(failed_write("The recording file is gone.")),
                };
                let _ = reply.send(result);
                return;
            }
            WriterMessage::Discard => {
                match file.take() {
                    Some(file) => file.discard(),
                    None => remove_recording_files(&paths),
                }
                let _ = reply.send(Ok(None));
                return;
            }
        }
    }
}

/// At startup: a recording Scribe was making when it crashed or was killed
/// is moved into the failed recordings folder (`DataDirs::failed_recordings`,
/// kept and pruned as a recording whose transcription failed), with its
/// header repaired to cover everything written. A file with no audio in it
/// and spool files are deleted. `active` is a recording this run is making
/// now, which is left alone.
pub(crate) fn keep_interrupted_recordings(
    temp_dir: &Path,
    data_dir: &Path,
    active: Option<&str>,
) -> usize {
    let Ok(entries) = fs::read_dir(temp_dir) else {
        return 0;
    };
    let mut kept = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let (session, is_spool) = if let Some(session) = name.strip_suffix(PARTIAL_SUFFIX) {
            (session, false)
        } else if let Some(session) = name.strip_suffix(SPOOL_SUFFIX) {
            (session, true)
        } else {
            continue;
        };
        if active == Some(session) {
            continue;
        }
        let audio_bytes = fs::metadata(&path)
            .map(|metadata| metadata.len().saturating_sub(WAV_HEADER_BYTES))
            .unwrap_or(0);
        if is_spool || audio_bytes < 2 {
            let _ = fs::remove_file(&path);
            continue;
        }
        if let Err(error) = repair_header(&path) {
            log::warn!("Could not repair the header of {}: {error}", path.display());
        }
        if crate::dictation::quarantine_failed_recording(
            data_dir,
            &path,
            session,
            "Scribe stopped while recording",
        ) {
            kept += 1;
        }
    }
    kept
}

/// Sets the sizes in a partial file's header to what the file holds: the
/// audio written after its last header update is kept too.
fn repair_header(path: &Path) -> io::Result<()> {
    let mut file = OpenOptions::new().read(true).write(true).open(path)?;
    let mut header = [0u8; WAV_HEADER_BYTES as usize];
    file.read_exact(&mut header)?;
    if &header[0..4] != b"RIFF" || &header[8..12] != b"WAVE" || &header[36..40] != b"data" {
        return Err(io::Error::other("not a recording Scribe wrote"));
    }
    let length = file.metadata()?.len();
    // Whole 16-bit samples only.
    let data = (length - WAV_HEADER_BYTES) & !1;
    file.set_len(WAV_HEADER_BYTES + data)?;
    let data = u32::try_from(data).map_err(io::Error::other)?;
    file.seek(SeekFrom::Start(4))?;
    file.write_all(&(data + 36).to_le_bytes())?;
    file.seek(SeekFrom::Start(40))?;
    file.write_all(&data.to_le_bytes())?;
    file.flush()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::audio::{
        normalize_to_whisper_wav_samples, resample_linear, trim_silence, write_wav,
    };

    /// A session id with this in its folder fails its writes after a second.
    pub(crate) const SIMULATE_DISK_FULL: &str = "simulate-disk-full";

    /// A small deterministic generator: buffer sizes and room noise.
    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            self.0 >> 33
        }

        fn below(&mut self, limit: usize) -> usize {
            (self.next() % limit as u64) as usize
        }
    }

    fn room(rate: u32, ms: usize, seed: u64) -> Vec<f32> {
        let mut lcg = Lcg(seed);
        (0..rate as usize * ms / 1_000)
            .map(|_| (lcg.below(2_001) as f32 / 1_000.0 - 1.0) * 1e-3)
            .collect()
    }

    fn tone(rate: u32, ms: usize, amplitude: f32) -> Vec<f32> {
        (0..rate as usize * ms / 1_000)
            .map(|index| {
                let t = index as f32 / rate as f32;
                amplitude * (2.0 * std::f32::consts::PI * 210.0 * t).sin()
                    + 0.1 * amplitude * (2.0 * std::f32::consts::PI * 1_330.0 * t).sin()
            })
            .collect()
    }

    fn joined(parts: Vec<Vec<f32>>) -> Vec<f32> {
        parts.into_iter().flatten().collect()
    }

    /// Recordings that reach every case of the trim: speech in the middle
    /// with a pause longer than [`HELD_IN_MEMORY_MS`] (spooled), speech
    /// from the first sample, speech up to the last (partial) window, no
    /// speech at all, exact zeros, one click, clipping, and less than one
    /// window.
    fn fixtures(rate: u32) -> Vec<(&'static str, Vec<f32>)> {
        vec![
            (
                "speech with pauses",
                joined(vec![
                    room(rate, 1_200, 1),
                    tone(rate, 2_000, 0.3),
                    room(rate, 700, 2),
                    tone(rate, 1_500, 0.2),
                    room(rate, 6_500, 3),
                    tone(rate, 1_000, 0.4),
                    room(rate, 2_000, 4),
                ]),
            ),
            (
                "loud from the start",
                joined(vec![tone(rate, 1_000, 0.5), room(rate, 1_000, 5)]),
            ),
            (
                "loud to the end",
                joined(vec![
                    room(rate, 500, 6),
                    tone(rate, 1_000, 0.5),
                    tone(rate, 3, 0.5),
                ]),
            ),
            ("all quiet", room(rate, 2_000, 7)),
            ("zeros", vec![0.0; rate as usize]),
            (
                "one click",
                joined(vec![
                    room(rate, 1_000, 8),
                    tone(rate, 10, 0.9),
                    room(rate, 1_000, 9),
                ]),
            ),
            (
                "clipping",
                joined(vec![room(rate, 400, 10), tone(rate, 800, 1.6)]),
            ),
            ("shorter than a window", tone(rate, 2, 0.5)),
        ]
    }

    /// The WAV the stop wrote from the whole recording in memory.
    fn whole_buffer(dir: &Path, samples: &[f32], rate: u32, trim: bool) -> Vec<u8> {
        let path = dir.join("whole.wav");
        let trimmed = trim_silence(samples.to_vec(), rate, trim);
        let normalized = normalize_to_whisper_wav_samples(trimmed, rate);
        write_wav(&path, &normalized).unwrap();
        fs::read(path).unwrap()
    }

    /// The WAV written as the samples come, in buffers of `sizes`.
    fn streamed(
        dir: &Path,
        samples: &[f32],
        rate: u32,
        trim: bool,
        mut size: impl FnMut() -> usize,
    ) -> Vec<u8> {
        let paths = RecordingPaths::new(dir, "streamed");
        let mut file = RecordingFile::create(paths, rate, trim).unwrap();
        let mut rest = samples;
        while !rest.is_empty() {
            let take = size().clamp(1, rest.len());
            file.push(&rest[..take]).unwrap();
            rest = &rest[take..];
        }
        let saved = file.finish().unwrap();
        assert!(!dir.join("streamed.partial.wav").exists());
        assert!(!dir.join("streamed.partial.spool").exists());
        let bytes = fs::read(&saved.path).unwrap();
        assert_eq!(saved.bytes, Some(bytes.len() as u64));
        fs::remove_file(saved.path).unwrap();
        bytes
    }

    /// The streamed WAV is byte for byte the one the stop wrote from memory,
    /// for every fixture, with the trim on and off, however the audio is cut
    /// into buffers (where the buffers join is where a resampler or trim
    /// that kept state wrongly would show).
    fn assert_streamed_matches(rate: u32) {
        let dir = tempfile::tempdir().unwrap();
        let mut lcg = Lcg(u64::from(rate));
        for (name, samples) in fixtures(rate) {
            for trim in [true, false] {
                let expected = whole_buffer(dir.path(), &samples, rate, trim);
                let random = streamed(dir.path(), &samples, rate, trim, || 1 + lcg.below(3_000));
                assert!(
                    random == expected,
                    "{rate} Hz, {name}, trim {trim}: random buffers differ ({} vs {} bytes)",
                    random.len(),
                    expected.len()
                );
                if rate == 48_000 {
                    for size in [480, 4_096, usize::MAX] {
                        let fixed = streamed(dir.path(), &samples, rate, trim, || size);
                        assert!(
                            fixed == expected,
                            "{rate} Hz, {name}, trim {trim}: {size}-sample buffers differ"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn streamed_recording_matches_the_whole_buffer_at_48_khz() {
        assert_streamed_matches(48_000);
    }

    #[test]
    fn streamed_recording_matches_the_whole_buffer_at_44_1_khz() {
        assert_streamed_matches(44_100);
    }

    #[test]
    fn streamed_recording_matches_the_whole_buffer_at_16_khz() {
        assert_streamed_matches(16_000);
    }

    #[test]
    fn streamed_recording_matches_the_whole_buffer_when_upsampling() {
        assert_streamed_matches(8_000);
        assert_streamed_matches(22_050);
    }

    /// The linear fallback (used when the sinc resampler can't be built),
    /// as the samples come, against `audio::resample_linear` over the
    /// whole buffer.
    #[test]
    fn the_linear_fallback_streams_to_the_same_samples() {
        let dir = tempfile::tempdir().unwrap();
        let mut lcg = Lcg(7);
        for rate in [48_000, 44_100, 22_050, 11_025, 8_000] {
            for (name, samples) in fixtures(rate) {
                let path = dir.path().join("whole.wav");
                write_wav(&path, &resample_linear(&samples, rate, TARGET_SAMPLE_RATE)).unwrap();
                let expected = fs::read(&path).unwrap();

                let streamed_path = dir.path().join("linear.wav");
                let mut output = Output::create(streamed_path.clone()).unwrap();
                let mut linear = LinearStream::new(rate);
                let mut rest = &samples[..];
                while !rest.is_empty() {
                    let take = (1 + lcg.below(2_000)).min(rest.len());
                    linear.push(&rest[..take], &mut output).unwrap();
                    rest = &rest[take..];
                }
                linear.finish(&mut output).unwrap();
                output.finalize().unwrap();
                assert!(
                    fs::read(&streamed_path).unwrap() == expected,
                    "{rate} Hz, {name}"
                );
            }
        }
    }

    /// The same through the writer thread, the way a recording uses it.
    #[test]
    fn the_writer_thread_saves_the_same_wav() {
        let dir = tempfile::tempdir().unwrap();
        let (_, samples) = fixtures(48_000).remove(0);
        let expected = whole_buffer(dir.path(), &samples, 48_000, true);
        let mut writer = RecordingWriter::start(dir.path(), "threaded", 48_000, true);
        for part in samples.chunks(441) {
            writer.push(part.to_vec());
        }
        let saved = writer.finish().unwrap();
        assert_eq!(saved.path, dir.path().join("threaded.wav"));
        assert!(fs::read(&saved.path).unwrap() == expected);
        assert_eq!(files_in(dir.path()), ["threaded.wav", "whole.wav"]);
    }

    fn files_in(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .map(|entries| {
                entries
                    .flatten()
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    /// A pause longer than [`HELD_IN_MEMORY_MS`] after speech goes to the
    /// spool file, not memory, and comes back when speech follows.
    #[test]
    fn a_long_pause_is_held_on_disk_not_in_memory() {
        let rate = 48_000;
        let dir = tempfile::tempdir().unwrap();
        let paths = RecordingPaths::new(dir.path(), "pause");
        let mut file = RecordingFile::create(paths.clone(), rate, true).unwrap();
        file.push(&tone(rate, 1_000, 0.3)).unwrap();
        for part in room(rate, 30_000, 11).chunks(480) {
            file.push(part).unwrap();
        }
        assert!(file.stream.held.memory.len() <= held_limit(rate));
        assert!(paths.spool.exists(), "the pause is spooled");
        assert!(
            file.stream.held.len() > 29 * rate as usize,
            "held back: {}",
            file.stream.held.len()
        );
        file.push(&tone(rate, 500, 0.3)).unwrap();
        assert_eq!(file.stream.held.len(), 0, "speech released the pause");
        let saved = file.finish().unwrap();
        assert!(!paths.spool.exists());
        let length = hound::WavReader::open(&saved.path).unwrap().duration();
        // 1 s, the 30 s pause and 0.5 s: speech to the last sample.
        assert_eq!(length, 16_000 * 31_500 / 1_000);
    }

    /// While a recording runs its file is a WAV of what was saved so far (up
    /// to the last second), so a crash leaves something readable.
    #[test]
    fn the_file_is_readable_while_recording() {
        let dir = tempfile::tempdir().unwrap();
        let paths = RecordingPaths::new(dir.path(), "live");
        let mut file = RecordingFile::create(paths.clone(), 16_000, false).unwrap();
        file.push(&tone(16_000, 2_500, 0.3)).unwrap();
        let reader = hound::WavReader::open(&paths.partial).unwrap();
        assert!(reader.duration() >= 32_000, "{}", reader.duration());
        file.discard();
    }

    #[test]
    fn discarding_deletes_the_files_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let mut writer = RecordingWriter::start(dir.path(), "gone", 48_000, true);
        writer.push(tone(48_000, 1_000, 0.3));
        // A pause long enough to be spooled.
        for part in room(48_000, 8_000, 12).chunks(4_800) {
            writer.push(part.to_vec());
        }
        writer.discard();
        assert!(
            files_in(dir.path()).is_empty(),
            "{:?}",
            files_in(dir.path())
        );
    }

    /// A disk that fills up mid-recording: the writer says so, the stop
    /// gets the usual recording error (no panic, no wait), and a discard
    /// still deletes everything.
    #[test]
    fn a_failed_write_fails_the_recording() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join(SIMULATE_DISK_FULL);
        fs::create_dir_all(&dir).unwrap();
        let mut writer = RecordingWriter::start(&dir, "full", 16_000, false);
        for part in tone(16_000, 3_000, 0.3).chunks(160) {
            writer.push(part.to_vec());
        }
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !writer.failed() {
            assert!(
                std::time::Instant::now() < deadline,
                "the failure was never seen"
            );
            thread::yield_now();
        }
        let error = writer.finish().unwrap_err();
        assert_eq!(error.code, "recording_failed");
        assert!(error.message.contains("No space left"), "{}", error.message);
        // What was written stays for the next start to keep.
        assert_eq!(files_in(&dir), ["full.partial.wav"]);

        let mut writer = RecordingWriter::start(&dir, "full-then-cancelled", 16_000, false);
        for part in tone(16_000, 3_000, 0.3).chunks(160) {
            writer.push(part.to_vec());
        }
        writer.discard();
        assert_eq!(files_in(&dir), ["full.partial.wav"]);
    }

    #[test]
    fn a_folder_that_cannot_be_written_fails_the_recording() {
        let root = tempfile::tempdir().unwrap();
        let missing = root.path().join("no-such-folder");
        let mut writer = RecordingWriter::start(&missing, "nowhere", 48_000, true);
        writer.push(tone(48_000, 100, 0.3));
        let error = writer.finish().unwrap_err();
        assert_eq!(error.code, "recording_failed");
        let writer = RecordingWriter::start(&missing, "nowhere", 48_000, true);
        writer.discard();
    }

    /// A kill mid-recording: the next start keeps the file with the failed
    /// recordings, everything that reached the disk in it; leaves a
    /// recording that is running now alone; drops spool files and files
    /// with no audio.
    #[test]
    fn a_recording_left_by_a_kill_is_kept_at_the_next_start() {
        let root = tempfile::tempdir().unwrap();
        let temp = root.path().join("recordings");
        let data = root.path().join("data");
        fs::create_dir_all(&temp).unwrap();

        let mut file =
            RecordingFile::create(RecordingPaths::new(&temp, "killed"), 16_000, false).unwrap();
        file.push(&tone(16_000, 2_300, 0.3)).unwrap();
        // Killed: no finish, no drop.
        std::mem::forget(file);
        let mut running =
            RecordingFile::create(RecordingPaths::new(&temp, "running"), 16_000, false).unwrap();
        running.push(&tone(16_000, 200, 0.3)).unwrap();
        // Killed before any audio: a header alone.
        drop(RecordingFile::create(RecordingPaths::new(&temp, "empty"), 16_000, false).unwrap());
        fs::write(temp.join("old.partial.spool"), b"held").unwrap();

        let kept = keep_interrupted_recordings(&temp, &data, Some("running"));

        assert_eq!(kept, 1);
        let reader = hound::WavReader::open(data.join("failed").join("killed.wav")).unwrap();
        // Everything past the last header update that left the 8 KB write
        // buffer is kept too.
        assert!(reader.duration() >= 32_000, "{}", reader.duration());
        assert_eq!(
            files_in(&temp),
            ["running.partial.wav"],
            "only the running recording stays"
        );
        running.discard();
    }
}
