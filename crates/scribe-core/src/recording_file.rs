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
//! The saved WAV is the same, byte for byte, as the one the stop wrote from
//! memory (`tests::streamed_recording_matches_the_whole_buffer_*`):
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
//!   it. The newest [`HELD_IN_MEMORY_MS`] of it stay in memory, older parts
//!   go to `<session>.partial.spool` (raw samples at the microphone's rate,
//!   which the resampler needs unchanged) and are read back from there.
//!   However long the pause, all of it is held: nothing is ever cut from
//!   the middle of a recording (a quiet stretch can be soft speech). The
//!   one exception is a spool file that can't be written or read (a full
//!   disk): then that pause, and only that one, is left out, with a log
//!   line naming the session, and the speech around it is kept.
//! - The resampler is fed the same 4096-frame blocks from the same first
//!   sample as before, and finished the same way, so its output is
//!   unchanged.
//!
//! The worker never waits on the disk for long, and a disk that stops
//! answering for a while (an antivirus scan, a disk waking up) does not
//! fail the recording. The writer's queue holds [`WRITER_QUEUE`] buffers
//! (about 2.5 s of audio) in normal use. When it is full the worker waits
//! for room, but only while the writer keeps moving and for at most
//! [`QUEUE_WAIT`]; past that the buffer is queued anyway, held in memory
//! until the disk is back (the microphone's callback never waits: it only
//! queues buffers for the worker). The writer then works through what was
//! held, in order, so nothing is lost and the file is the same. The
//! recording fails, as a failed write does, only once more than
//! [`BACKLOG_LIMIT`] of audio waits for the disk; the writer still writes
//! all of it when the disk comes back, and keeps the file with the failed
//! recordings.
//! The stop starts a [`StopClock`] when it asks the recording to end; the
//! finish of the file has [`FINISH_LIMIT`] from then, longer while the
//! writer keeps moving (up to [`FINISH_CAP`]), less when it makes no
//! progress for [`DISK_STALL_LIMIT`] (each wait looks every 50 ms, so it may
//! run over by that much). When the stop gives up it fails with the
//! recording error, and the writer, when it gets there, writes what was
//! queued and keeps the file with the failed recordings: it is never lost,
//! and never reported saved.
//!
//! The writer keeps its files open for itself ([`open_owned`]), so no other
//! Scribe sharing the folder takes them while they are being written.
//! A crash or a kill leaves `<session>.partial.wav`, valid up to its last
//! header update (once a second of saved audio, and whenever a pause starts
//! being held back). The next start moves it into the failed recordings
//! folder like a recording whose transcription failed
//! ([`keep_interrupted_recordings`]). A clean exit discards a recording in
//! progress as a cancel does (`Core::shutdown`).

use std::{
    collections::VecDeque,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Condvar, Mutex, MutexGuard, OnceLock,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime},
};

use crossbeam_channel::{bounded, unbounded, Receiver, RecvTimeoutError, Sender, TryRecvError};
use rubato::{
    Resampler, SincFixedIn, SincInterpolationParameters, SincInterpolationType, WindowFunction,
};

use crate::{
    audio::{FaintSound, TARGET_BITS_PER_SAMPLE, TARGET_CHANNELS, TARGET_SAMPLE_RATE},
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
/// The newest held-back samples stay in memory; older ones go to the spool
/// file, however many: a pause is never shortened. The spool file holds
/// raw 32-bit samples at the microphone's rate (the resampler needs them
/// unchanged, and microphones deliver arbitrary floats, so no smaller form
/// is exact), at most the whole recording less these 5 s: at the longest
/// ceiling (60 minutes) 691 MB at 48 kHz, 1.4 GB at 96 kHz, 2.8 GB at
/// 192 kHz.
pub(crate) const HELD_IN_MEMORY_MS: u64 = 5_000;
/// Samples read back from the spool file at a time.
const SPOOL_READ_SAMPLES: usize = 65_536;
/// Held samples fed to the resampler between two buffers from the queue,
/// so a long pause that speech releases never holds the queue up.
const RELEASE_SLICE: usize = RESAMPLE_CHUNK_FRAMES * 4;
/// Buffers queued for the writer thread before the recording worker waits
/// for room: about 2.5 s of 10 ms buffers.
pub(crate) const WRITER_QUEUE: usize = 256;
/// The longest the recording worker waits for room in a full queue, and
/// only while the writer keeps moving: past it (a disk that stopped
/// answering, or one slower than the microphone) the buffer is queued
/// anyway and held in memory, so the worker (the level meter, the stop
/// rules, the mute watch) never runs more than this behind the microphone.
pub(crate) const QUEUE_WAIT: Duration = Duration::from_millis(250);
/// How much audio may wait in memory for the disk before the recording
/// fails: 2 minutes, 23 MB at 48 kHz (46 MB at 96 kHz, 92 MB at 192 kHz),
/// on top of the flat memory a recording uses when the disk keeps up. An
/// antivirus scan or a disk waking up stalls writes for seconds, rarely
/// half a minute; a disk still not answering after 2 minutes is not
/// coming back while the person talks. What waited is still written when
/// it does, into the failed recordings.
pub(crate) const BACKLOG_LIMIT: Duration = Duration::from_secs(120);
/// A disk that keeps moving but slower than the microphone is told from
/// one that stopped: the backlog that builds up while the writer makes
/// progress is counted, and once it is this much audio (15 MB at 192 kHz)
/// the recording fails at once, as falling behind the microphone, instead
/// of filling [`BACKLOG_LIMIT`] and then a long stop. Backlog built up
/// while the writer made no progress (a freeze) is not counted, and a
/// writer catching up after a freeze counts it back down. Everything
/// queued is still written into the failed recordings.
pub(crate) const LAG_LIMIT: Duration = Duration::from_secs(20);
/// How long the writer may make no progress at all, while the stop waits
/// for it, before the stop gives up.
pub(crate) const DISK_STALL_LIMIT: Duration = Duration::from_secs(5);
/// How long the stop waits, from the moment it asks the recording to end,
/// for the finish: the rest of the writer's queue, the held audio speech
/// released, the resampler's tail and the rename. Past it the stop keeps
/// waiting only while the writer keeps moving ([`FINISH_MOVING`]), up to
/// [`FINISH_CAP`].
pub(crate) const FINISH_LIMIT: Duration = Duration::from_secs(10);
/// The longest the stop waits for a writer that keeps moving. The longest
/// finish is a pause of nearly the whole recording that speech released
/// just before the stop: at the 60-minute ceiling and 192 kHz, 2.8 GB read
/// back from the spool file (about 28 s at 100 MB/s) and converted (about
/// 5 s), plus at most [`LAG_LIMIT`] of audio a slow disk left queued. Past
/// [`FINISH_LIMIT`] (and only then) the stop estimates what is left from
/// the writer's pace over the last [`FINISH_MOVING`], a sliding window, at
/// each look; when every estimate for a whole [`FINISH_MOVING`] says it
/// would not be done by the cap, the stop stops waiting then, not at the
/// cap. A slow first second
/// that the writer then makes up for is not held against it. The
/// recording is kept with the failed ones either way. The audio service is
/// not held during the wait (`audio::stop_audio` takes the session out
/// first).
pub(crate) const FINISH_CAP: Duration = Duration::from_secs(60);
/// Past [`FINISH_LIMIT`], the stop keeps waiting only while the writer made
/// progress within this long; a writer that stops moving fails the stop
/// then. Each step of the writer (a buffer, or a slice of released audio,
/// at most 256 KB read from the spool file) takes far less. It is also the
/// sliding window over which the writer's pace is measured to judge
/// whether the rest fits under [`FINISH_CAP`].
pub(crate) const FINISH_MOVING: Duration = Duration::from_secs(1);
/// How often a wait on the writer looks at its progress.
const POLL: Duration = Duration::from_millis(50);
/// How long a discard waits for the writer to stop, after deleting the
/// files. A writer still busy then deletes them itself when it stops.
const DISCARD_WAIT: Duration = Duration::from_secs(1);
/// The waits before each try at the rename at the stop: another program
/// (a virus scanner, a backup tool) may have the file open for a moment.
const RENAME_BACKOFF_MS: [u64; 4] = [0, 25, 75, 200];
/// The header is brought up to date after this many saved samples (one
/// second), so a file left by a crash is a valid WAV of nearly all of it.
const CHECKPOINT_SAMPLES: usize = TARGET_SAMPLE_RATE as usize;
/// Saved samples are written out in pieces of about this size.
const OUTPUT_BUFFER_BYTES: usize = 64 * 1024;
/// The size of the WAV header for 16-bit mono PCM.
const WAV_HEADER_BYTES: u64 = 44;

/// The suffix of a recording's file while it is being made.
pub(crate) const PARTIAL_SUFFIX: &str = ".partial.wav";
/// The suffix of the file a long pause is held in.
pub(crate) const SPOOL_SUFFIX: &str = ".partial.spool";

/// The suffix of the marker of a dictation's finished recording whose
/// result has not reached the person yet ([`pending_marker`]).
pub(crate) const PENDING_SUFFIX: &str = ".pending";

/// Where a session's files are.
#[derive(Debug, Clone)]
pub(crate) struct RecordingPaths {
    pub(crate) session_id: String,
    pub(crate) partial: PathBuf,
    pub(crate) spool: PathBuf,
    pub(crate) saved: PathBuf,
    pub(crate) pending: PathBuf,
}

impl RecordingPaths {
    pub(crate) fn new(temp_dir: &Path, session_id: &str) -> Self {
        Self {
            session_id: session_id.to_string(),
            partial: temp_dir.join(format!("{session_id}{PARTIAL_SUFFIX}")),
            spool: temp_dir.join(format!("{session_id}{SPOOL_SUFFIX}")),
            saved: temp_dir.join(format!("{session_id}.wav")),
            pending: pending_marker(temp_dir, session_id),
        }
    }
}

/// `<session>.pending` in `dir`: written beside a dictation's recording
/// before it gets its final name `<session>.wav`, and removed once the
/// dictation's result has reached the person (or the recording went to the
/// failed recordings, or was deleted). A `<session>.wav` with its marker
/// at a later start is an orphan ([`keep_interrupted_recordings`]); a WAV
/// without one is left to the sweep of old temp files.
pub(crate) fn pending_marker(dir: &Path, session_id: &str) -> PathBuf {
    dir.join(format!("{session_id}{PENDING_SUFFIX}"))
}

/// Whether `path` is a finished recording still marked as waiting for its
/// result, or the marker of one: the only copy of what was said.
pub(crate) fn is_waiting(path: &Path) -> bool {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str())) else {
        return false;
    };
    if let Some(session) = name.strip_suffix(PENDING_SUFFIX) {
        return dir.join(format!("{session}.wav")).exists();
    }
    name.strip_suffix(".wav")
        .is_some_and(|session| pending_marker(dir, session).exists())
}

/// Removes the marker of the recording at `recording` (in the same
/// folder), if any.
pub(crate) fn clear_pending(recording: &Path, session_id: &str) {
    let marker = recording.with_file_name(format!("{session_id}{PENDING_SUFFIX}"));
    match fs::remove_file(&marker) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => {
            log::warn!("Session {session_id}: could not remove the recording's marker: {error}")
        }
    }
}

/// Writes `pending` and makes it durable before the recording it marks
/// gets its final name, so no finished recording exists without it.
fn mark_pending(pending: &Path) -> io::Result<()> {
    File::create(pending)?.sync_all()
}

/// Writes the marker with `write` ([`mark_pending`]), trying once more when
/// the first try fails (a file held for a moment by an antivirus scan). A
/// marker that still cannot be written is logged as an error naming the
/// session, never a failed recording. Returns whether it was written.
fn mark_pending_or_log(
    pending: &Path,
    session_id: &str,
    mut write: impl FnMut(&Path) -> io::Result<()>,
) -> bool {
    let Err(first) = write(pending) else {
        return true;
    };
    match write(pending) {
        Ok(()) => {
            log::warn!(
                "Session {session_id}: marking the finished recording as waiting for its transcript failed once ({first}); the second try worked"
            );
            true
        }
        Err(cause) => {
            log::error!(
                "Session {session_id}: could not mark the finished recording as waiting for its transcript ({first}; again: {cause}); if Scribe stops before its result, the recording is not kept at the next start"
            );
            false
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

fn writer_stopped() -> CommandError {
    failed_write("The writer thread stopped.")
}

/// Opens one of a recording's own files so that, while it is open, no other
/// Scribe (the installed native app and the Tauri app can share the temp
/// folder) can take it: on Windows no one else may open it to write (it can
/// still be read, renamed and deleted), elsewhere an exclusive lock is held
/// on it. The startup rule opens files the same way and skips any it can't
/// ([`keep_interrupted_recordings`]). `create` starts a new, empty file.
fn open_owned(path: &Path, create: bool) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true);
    if create {
        options.create(true).truncate(true);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 0x1;
        const FILE_SHARE_DELETE: u32 = 0x4;
        options.share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE);
    }
    let file = options.open(path)?;
    #[cfg(not(windows))]
    match file.try_lock() {
        Ok(()) => {}
        Err(fs::TryLockError::WouldBlock) => {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "another Scribe has this recording open",
            ))
        }
        // A file system without locks: used unlocked, as before.
        Err(fs::TryLockError::Error(_)) => {}
    }
    Ok(file)
}

/// The 44-byte header of a 16 kHz 16-bit mono PCM WAV with `data` bytes of
/// samples, as hound writes it (`audio::write_wav`).
fn wav_header(data: u32) -> [u8; WAV_HEADER_BYTES as usize] {
    let block_align = TARGET_CHANNELS * TARGET_BITS_PER_SAMPLE / 8;
    let byte_rate = TARGET_SAMPLE_RATE * u32::from(block_align);
    let mut header = [0u8; WAV_HEADER_BYTES as usize];
    header[0..4].copy_from_slice(b"RIFF");
    header[4..8].copy_from_slice(&(data + 36).to_le_bytes());
    header[8..12].copy_from_slice(b"WAVE");
    header[12..16].copy_from_slice(b"fmt ");
    header[16..20].copy_from_slice(&16u32.to_le_bytes());
    header[20..22].copy_from_slice(&1u16.to_le_bytes());
    header[22..24].copy_from_slice(&TARGET_CHANNELS.to_le_bytes());
    header[24..28].copy_from_slice(&TARGET_SAMPLE_RATE.to_le_bytes());
    header[28..32].copy_from_slice(&byte_rate.to_le_bytes());
    header[32..34].copy_from_slice(&block_align.to_le_bytes());
    header[34..36].copy_from_slice(&TARGET_BITS_PER_SAMPLE.to_le_bytes());
    header[36..40].copy_from_slice(b"data");
    header[40..44].copy_from_slice(&data.to_le_bytes());
    header
}

fn data_bytes(samples: usize) -> io::Result<u32> {
    samples
        .checked_mul(2)
        .and_then(|bytes| u32::try_from(bytes).ok())
        .filter(|bytes| *bytes <= u32::MAX - 36)
        .ok_or_else(|| io::Error::other("the recording is too long for a WAV file"))
}

/// The 16 kHz WAV being written.
struct Output {
    /// Tests: where the simulated failures look.
    #[cfg(test)]
    path: PathBuf,
    file: File,
    /// Samples converted and not yet written out.
    buffer: Vec<u8>,
    /// Samples in the file (written or buffered) since it (re)started.
    written: usize,
    since_checkpoint: usize,
}

impl Output {
    fn create(path: PathBuf) -> io::Result<Self> {
        let file = open_owned(&path, true)?;
        let mut output = Self {
            #[cfg(test)]
            path,
            file,
            buffer: Vec::with_capacity(OUTPUT_BUFFER_BYTES),
            written: 0,
            since_checkpoint: 0,
        };
        output.restart()?;
        Ok(output)
    }

    /// Empties the file and starts it again (keeping it open, and owned).
    fn restart(&mut self) -> io::Result<()> {
        self.buffer.clear();
        self.file.set_len(0)?;
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(&wav_header(0))?;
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
        self.buffer.reserve(samples.len() * 2);
        for sample in samples {
            // As `audio::write_wav` does.
            let sample = (sample.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16;
            self.buffer.extend_from_slice(&sample.to_le_bytes());
        }
        self.written += samples.len();
        self.since_checkpoint += samples.len();
        if self.since_checkpoint >= CHECKPOINT_SAMPLES {
            self.checkpoint()
        } else if self.buffer.len() >= OUTPUT_BUFFER_BYTES {
            self.write_out()
        } else {
            Ok(())
        }
    }

    fn write_out(&mut self) -> io::Result<()> {
        if !self.buffer.is_empty() {
            self.file.write_all(&self.buffer)?;
            self.buffer.clear();
        }
        Ok(())
    }

    /// Writes out what is buffered and brings the header up to date: the
    /// file is then a valid WAV of everything saved.
    fn checkpoint(&mut self) -> io::Result<()> {
        self.write_out()?;
        let header = wav_header(data_bytes(self.written)?);
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(&header)?;
        self.file.seek(SeekFrom::End(0))?;
        self.since_checkpoint = 0;
        Ok(())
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

/// How much held-back audio stays in memory, in samples at the
/// microphone's rate.
#[derive(Debug, Clone, Copy)]
pub(crate) struct HeldLimits {
    /// Kept in memory; older samples go to the spool file.
    memory: usize,
}

impl HeldLimits {
    pub(crate) fn for_rate(source_rate: u32) -> Self {
        Self {
            memory: (source_rate as u64 * HELD_IN_MEMORY_MS / 1_000) as usize,
        }
    }
}

/// Samples waiting for the trim to decide whether they are kept, oldest
/// first: those read back from the spool file, the rest of the spool file,
/// then the newest, in memory. Nothing is ever dropped from the middle of
/// a recording, except a pause the spool file failed to hold.
struct Held {
    limits: HeldLimits,
    /// For the log line when the spool file fails.
    session_id: String,
    read: VecDeque<f32>,
    spool_path: PathBuf,
    spool: Option<File>,
    /// The held samples in the spool file are `spool_start..spool_end`
    /// (offsets in samples).
    spool_start: usize,
    spool_end: usize,
    /// The spool file failed during the pause being held: the rest of
    /// that pause is kept in memory only, and the next pause tries the
    /// spool file again.
    spool_failed: bool,
    tail: VecDeque<f32>,
    /// Samples dropped from the front: only ever a pause the spool file
    /// could not hold.
    dropped: usize,
    bytes: Vec<u8>,
    spill: Vec<f32>,
}

impl Held {
    fn new(limits: HeldLimits, session_id: &str, spool_path: PathBuf) -> Self {
        Self {
            limits,
            session_id: session_id.to_string(),
            read: VecDeque::new(),
            spool_path,
            spool: None,
            spool_start: 0,
            spool_end: 0,
            spool_failed: false,
            tail: VecDeque::new(),
            dropped: 0,
            bytes: Vec::new(),
            spill: Vec::new(),
        }
    }

    fn spooled(&self) -> usize {
        self.spool_end - self.spool_start
    }

    fn len(&self) -> usize {
        self.read.len() + self.spooled() + self.tail.len()
    }

    /// Adds samples at the back. The spool file failing never fails the
    /// recording: what it held is dropped, as a pause (`spool_broke`).
    fn push(&mut self, samples: &[f32]) {
        self.tail.extend(samples.iter().copied());
        let over = self.tail.len().saturating_sub(self.limits.memory);
        if over == 0 {
            return;
        }
        if self.spool_failed {
            self.drop_front(over);
            return;
        }
        let mut spill = std::mem::take(&mut self.spill);
        spill.clear();
        spill.extend(self.tail.drain(..over));
        if let Err(error) = self.append_to_spool(&spill) {
            self.spool_broke(&error, spill.len());
        }
        self.spill = spill;
    }

    fn append_to_spool(&mut self, samples: &[f32]) -> io::Result<()> {
        // Tests: a spool file that can't be written.
        #[cfg(test)]
        if self
            .spool_path
            .to_string_lossy()
            .contains(tests::SIMULATE_SPOOL_FAILS)
        {
            return Err(io::Error::other("No space left on device (simulated)"));
        }
        // Tests: a spool file whose first write fails.
        #[cfg(test)]
        if self
            .spool_path
            .to_string_lossy()
            .contains(tests::SIMULATE_SPOOL_BREAKS_ONCE)
            && self.spool.is_none()
            && !self.spool_path.with_extension("broke").exists()
        {
            fs::write(self.spool_path.with_extension("broke"), b"")?;
            return Err(io::Error::other("No space left on device (simulated)"));
        }
        if self.spool.is_none() {
            self.spool = Some(open_owned(&self.spool_path, true)?);
            self.spool_start = 0;
            self.spool_end = 0;
        }
        let Some(spool) = self.spool.as_mut() else {
            return Ok(());
        };
        self.bytes.clear();
        for sample in samples {
            self.bytes.extend_from_slice(&sample.to_le_bytes());
        }
        spool.seek(SeekFrom::Start(self.spool_end as u64 * 4))?;
        spool.write_all(&self.bytes)?;
        self.spool_end += samples.len();
        Ok(())
    }

    /// The spool file could not be written or read: the part of the pause
    /// older than the samples in memory is dropped (with `lost`, samples
    /// that were on their way to it), and the rest of this pause is held
    /// in memory only.
    fn spool_broke(&mut self, error: &io::Error, lost: usize) {
        log::warn!(
            "Session {}: a pause in the recording could not be held on disk ({}); it is left out, and the speech around it is kept",
            self.session_id,
            error.kind()
        );
        self.dropped += self.read.len() + self.spooled() + lost;
        self.read = VecDeque::new();
        self.close_spool();
        self.spool_failed = true;
    }

    fn close_spool(&mut self) {
        if self.spool.take().is_some() {
            let _ = fs::remove_file(&self.spool_path);
        }
        self.spool_start = 0;
        self.spool_end = 0;
    }

    /// Moves up to `count` of the oldest samples into `into`.
    fn take(&mut self, count: usize, into: &mut Vec<f32>) {
        into.clear();
        while into.len() < count {
            if self.read.is_empty() && self.spooled() > 0 {
                self.refill();
            }
            let source = if self.read.is_empty() {
                &mut self.tail
            } else {
                &mut self.read
            };
            if source.is_empty() {
                break;
            }
            let take = (count - into.len()).min(source.len());
            into.extend(source.drain(..take));
        }
    }

    /// Reads the next part of the spool back into memory.
    fn refill(&mut self) {
        let count = self.spooled().min(SPOOL_READ_SAMPLES);
        let Some(spool) = self.spool.as_mut() else {
            return;
        };
        self.bytes.resize(count * 4, 0);
        let read = spool
            .seek(SeekFrom::Start(self.spool_start as u64 * 4))
            .and_then(|_| spool.read_exact(&mut self.bytes));
        if let Err(error) = read {
            self.spool_broke(&error, 0);
            return;
        }
        let (samples, _) = self.bytes.as_chunks::<4>();
        self.read
            .extend(samples.iter().map(|bytes| f32::from_le_bytes(*bytes)));
        self.spool_start += count;
        self.after_spool_shrank();
    }

    /// Drops the `count` oldest samples.
    fn drop_front(&mut self, count: usize) {
        let from_read = count.min(self.read.len());
        self.read.drain(..from_read);
        let from_spool = (count - from_read).min(self.spooled());
        self.spool_start += from_spool;
        let from_tail = (count - from_read - from_spool).min(self.tail.len());
        self.tail.drain(..from_tail);
        self.dropped += from_read + from_spool + from_tail;
        if from_spool > 0 {
            self.after_spool_shrank();
        }
    }

    /// An empty spool file is emptied on disk too; one whose read part is
    /// as large as what it still holds has that moved to its start, so the
    /// file never holds more than twice what is held.
    fn after_spool_shrank(&mut self) {
        let live = self.spooled();
        let result = if live == 0 {
            self.spool_start = 0;
            self.spool_end = 0;
            self.spool.as_mut().map_or(Ok(()), |spool| spool.set_len(0))
        } else if self.spool_start >= SPOOL_READ_SAMPLES && self.spool_start >= live {
            self.compact(live)
        } else {
            Ok(())
        };
        if let Err(error) = result {
            self.spool_broke(&error, 0);
        }
    }

    fn compact(&mut self, live: usize) -> io::Result<()> {
        let Some(spool) = self.spool.as_mut() else {
            return Ok(());
        };
        let mut moved = 0;
        while moved < live {
            let count = (live - moved).min(SPOOL_READ_SAMPLES);
            self.bytes.resize(count * 4, 0);
            spool.seek(SeekFrom::Start((self.spool_start + moved) as u64 * 4))?;
            spool.read_exact(&mut self.bytes)?;
            spool.seek(SeekFrom::Start(moved as u64 * 4))?;
            spool.write_all(&self.bytes)?;
            moved += count;
        }
        spool.set_len(live as u64 * 4)?;
        self.spool_start = 0;
        self.spool_end = live;
        Ok(())
    }

    /// Drops everything held, and the spool file.
    fn clear(&mut self) {
        self.read = VecDeque::new();
        self.tail = VecDeque::new();
        self.close_spool();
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
    /// A pause is being held back (and the header was brought up to date
    /// when it started).
    holding: bool,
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
            holding: false,
        }
    }

    /// Held samples now known to be kept.
    fn due(&self, received: usize) -> usize {
        let kept = self.keep_until.unwrap_or(usize::MAX).min(received);
        kept.saturating_sub(self.start)
            .saturating_sub(self.fed + self.held.dropped)
            .min(self.held.len())
    }

    fn push(&mut self, samples: &[f32], output: &mut Output) -> io::Result<()> {
        if self.keep_until.is_none() && self.held.len() == 0 {
            // Nothing to wait for: straight through.
            self.fed += samples.len();
            return self.converter.push(samples, output);
        }
        self.held.push(samples);
        Ok(())
    }

    /// Feeds the converter up to `budget` of the held samples now known to
    /// be kept. Once none are left, the header is brought up to date when a
    /// pause starts being held, so a crash in it keeps the phrase before.
    fn release(&mut self, received: usize, budget: usize, output: &mut Output) -> io::Result<()> {
        let mut left = budget;
        loop {
            let due = self.due(received).min(left);
            if due == 0 {
                break;
            }
            let mut scratch = std::mem::take(&mut self.scratch);
            self.held.take(due.min(RELEASE_SLICE), &mut scratch);
            if scratch.is_empty() {
                self.scratch = scratch;
                break;
            }
            left -= scratch.len();
            self.fed += scratch.len();
            let pushed = self.converter.push(&scratch, output);
            self.scratch = scratch;
            pushed?;
        }
        if self.due(received) == 0 {
            if self.held.len() == 0 {
                self.holding = false;
                // The pause is over: the next one tries the spool again.
                self.held.spool_failed = false;
            } else if !self.holding {
                self.holding = true;
                output.checkpoint()?;
            }
        }
        Ok(())
    }

    /// Releases all that is kept, drops the rest and finishes the
    /// converter.
    fn finish(&mut self, received: usize, output: &mut Output) -> io::Result<()> {
        self.release(received, usize::MAX, output)?;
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
    /// Which windows are loud: sound, down to very quiet speech, but not
    /// the room's own noise.
    sound: FaintSound,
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
            sound: FaintSound::new(source_rate),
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
    limits: HeldLimits,
    trim: Option<Trim>,
    received: usize,
    stream: Stream,
    output: Output,
}

/// A recording with everything written and its header final, still open
/// (and owned) under its partial name.
pub(crate) struct Completed {
    paths: RecordingPaths,
    output: Output,
}

impl RecordingFile {
    #[cfg(test)]
    pub(crate) fn create(
        paths: RecordingPaths,
        source_rate: u32,
        trim_silence: bool,
    ) -> io::Result<Self> {
        Self::create_with(
            paths,
            source_rate,
            trim_silence,
            HeldLimits::for_rate(source_rate),
        )
    }

    fn create_with(
        paths: RecordingPaths,
        source_rate: u32,
        trim_silence: bool,
        limits: HeldLimits,
    ) -> io::Result<Self> {
        let output = Output::create(paths.partial.clone())?;
        let held = Held::new(limits, &paths.session_id, paths.spool.clone());
        Ok(Self {
            source_rate,
            limits,
            trim: (trim_silence && source_rate > 0).then(|| Trim::new(source_rate)),
            received: 0,
            stream: Stream::new(0, None, source_rate, held),
            output,
            paths,
        })
    }

    /// Adds a buffer, then feeds the converter one slice of what speech
    /// released ([`RELEASE_SLICE`]); [`Self::release_slice`] feeds more.
    pub(crate) fn push(&mut self, samples: &[f32]) -> io::Result<()> {
        if samples.is_empty() {
            return Ok(());
        }
        // Tests: a writer thread that panics after a second.
        #[cfg(test)]
        if self
            .paths
            .partial
            .to_string_lossy()
            .contains(tests::SIMULATE_WRITER_PANIC)
            && self.received > self.source_rate as usize
        {
            panic!("simulated panic in the recording writer");
        }
        self.received += samples.len();
        if let Some(trim) = self.trim.as_mut().filter(|trim| !trim.heard) {
            trim.recent.extend(samples.iter().copied());
        }
        self.stream.push(samples, &mut self.output)?;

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
        self.release_slice()
    }

    /// Feeds the converter one more slice of the held audio speech
    /// released.
    pub(crate) fn release_slice(&mut self) -> io::Result<()> {
        self.stream
            .release(self.received, RELEASE_SLICE, &mut self.output)
    }

    /// Whether held audio that speech released is still waiting.
    pub(crate) fn has_backlog(&self) -> bool {
        self.due() > 0
    }

    /// Held audio that speech released and is still waiting (samples).
    fn due(&self) -> usize {
        self.stream.due(self.received)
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
        } else if trim.sound.hears(&trim.window) {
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
                self.stream.keep_until = Some(keep_until);
                Ok(())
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
        let held = Held::new(
            self.limits,
            &self.paths.session_id,
            self.paths.spool.clone(),
        );
        self.stream = Stream::new(start, Some(keep_until), self.source_rate, held);
        let mut skip = start.saturating_sub(recent_start);
        let (front, back) = recent.as_slices();
        for part in [front, back] {
            let skipped = skip.min(part.len());
            skip -= skipped;
            let part = &part[skipped..];
            if !part.is_empty() {
                self.stream.held.push(part);
            }
        }
        Ok(())
    }

    /// Ends the recording: the last partial window, the held audio that is
    /// kept, the converter's tail and the header. On an error the file is
    /// given back (closed as [`Self::close`] does), to be kept as far as it
    /// got.
    pub(crate) fn complete(mut self) -> Result<Completed, (io::Error, File)> {
        match self.write_the_rest() {
            Ok(()) => Ok(Completed {
                paths: self.paths,
                output: self.output,
            }),
            Err(error) => Err((error, self.close())),
        }
    }

    fn write_the_rest(&mut self) -> io::Result<()> {
        if self
            .trim
            .as_ref()
            .is_some_and(|trim| !trim.window.is_empty())
        {
            self.close_window()?;
        }
        self.stream.finish(self.received, &mut self.output)?;
        self.output.checkpoint()
    }

    /// Finishes the file and renames it to `<session>.wav`.
    #[cfg(test)]
    pub(crate) fn finish(self) -> io::Result<SavedRecording> {
        let completed = self.complete().map_err(|(error, _)| error)?;
        rename_with_retries(&completed.paths.partial, &completed.paths.saved)?;
        Ok(completed.saved())
    }

    /// Deletes the recording.
    pub(crate) fn discard(mut self) {
        self.stream.held.clear();
        let paths = self.paths.clone();
        drop(self);
        for path in [&paths.partial, &paths.spool] {
            let _ = fs::remove_file(path);
        }
    }

    /// Stops writing, keeping what was saved (the header brought up to
    /// date): the open file, still owned, for the caller to keep.
    fn close(mut self) -> File {
        self.stream.held.clear();
        let _ = self.output.checkpoint();
        self.output.file
    }

    /// Tests: what a kill leaves, without a last write or header update.
    #[cfg(test)]
    pub(crate) fn kill(mut self) {
        self.output.buffer.clear();
    }
}

impl Completed {
    /// After the rename: closes the file and says where it is.
    fn saved(self) -> SavedRecording {
        let path = self.paths.saved;
        drop(self.output);
        let bytes = fs::metadata(&path).ok().map(|metadata| metadata.len());
        SavedRecording { path, bytes }
    }
}

/// Renames the finished file, trying again for a moment if another program
/// has it open.
fn rename_with_retries(from: &Path, to: &Path) -> io::Result<()> {
    let mut last = io::Error::other("not renamed");
    for (attempt, wait) in RENAME_BACKOFF_MS.iter().enumerate() {
        if *wait > 0 {
            thread::sleep(Duration::from_millis(*wait));
        }
        match rename_once(from, to, attempt) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Err(error),
            Err(error) => last = error,
        }
    }
    Err(last)
}

#[cfg_attr(not(test), allow(unused_variables))]
fn rename_once(from: &Path, to: &Path, attempt: usize) -> io::Result<()> {
    // Tests: another program holding the file, for a moment or for good.
    #[cfg(test)]
    {
        let name = from.to_string_lossy();
        if name.contains(tests::SIMULATE_RENAME_FAILS)
            || (name.contains(tests::SIMULATE_RENAME_BUSY) && attempt < 2)
        {
            return Err(io::Error::other(
                "The process cannot access the file because it is being used by another process (simulated)",
            ));
        }
    }
    fs::rename(from, to)
}

fn remove_recording_files(paths: &RecordingPaths, session_id: &str) {
    for path in [&paths.partial, &paths.spool, &paths.pending] {
        match fs::remove_file(path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                log::warn!("Session {session_id}: could not delete a recording file: {error}")
            }
        }
    }
}

/// Moves a recording that could not be finished into the failed
/// recordings folder (`dictation::move_to_failed_recordings`), its header
/// set to cover everything in it, and deletes its spool file. `file` is the
/// recording, still open; without it the file is opened here, and left
/// alone if another Scribe has it. A file with no audio is deleted.
/// True when it was kept.
fn keep_recording(
    path: &Path,
    spool: &Path,
    file: Option<File>,
    data_dir: &Path,
    session_id: &str,
    why: &str,
) -> bool {
    let _ = fs::remove_file(spool);
    let Some(mut file) = file.or_else(|| open_owned(path, false).ok()) else {
        return false;
    };
    let audio_bytes = file
        .metadata()
        .map(|metadata| metadata.len().saturating_sub(WAV_HEADER_BYTES))
        .unwrap_or(0);
    if audio_bytes < 2 {
        drop(file);
        if fs::remove_file(path).is_ok() {
            clear_pending(path, session_id);
        }
        return false;
    }
    if let Err(error) = repair_header(&mut file) {
        log::warn!("Session {session_id}: could not repair the recording's header: {error}");
    }
    match crate::dictation::move_to_failed_recordings(data_dir, path, session_id) {
        Ok(_) => {
            log::warn!(
                "Session {session_id}: {why}; what was saved is kept with the failed recordings"
            );
            true
        }
        Err(error) => {
            log::warn!(
                "Session {session_id}: {why}; it could not be kept with the failed recordings ({error}), the next start tries again"
            );
            false
        }
    }
}

/// What becomes of the recording once its writer stops, decided under the
/// lock by whichever side gets there first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fate {
    Open,
    /// The stop gave up waiting, or the recording was dropped without a
    /// stop: what was saved goes to the failed recordings.
    Abandoned,
    /// Cancelled: every file is deleted.
    Discarded,
    /// Finished and handed to the stop.
    Saved,
}

/// The buffers queued for the writer and not yet written: at most
/// [`WRITER_QUEUE`] while the disk keeps up, up to [`BACKLOG_LIMIT`] of
/// audio while it does not.
#[derive(Debug, Default)]
struct Backlog {
    buffers: usize,
    samples: usize,
}

struct Shared {
    failed: AtomicBool,
    /// Bumped by the writer for each buffer and slice it gets through.
    progress: AtomicU64,
    fate: Mutex<Fate>,
    backlog: Mutex<Backlog>,
    /// Signalled when the writer takes a buffer off the queue.
    room: Condvar,
    /// Samples (at the microphone's rate) the writer got through: buffers
    /// taken, and held audio converted. The stop measures its pace by it.
    done: AtomicU64,
    /// Held audio speech released, not yet converted (samples).
    due: AtomicU64,
}

impl Shared {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            done: AtomicU64::new(0),
            due: AtomicU64::new(0),
            failed: AtomicBool::new(false),
            progress: AtomicU64::new(0),
            fate: Mutex::new(Fate::Open),
            backlog: Mutex::new(Backlog::default()),
            room: Condvar::new(),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Fate> {
        self.fate
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn fate(&self) -> Fate {
        *self.lock()
    }

    fn bump(&self) {
        self.progress.fetch_add(1, Ordering::SeqCst);
    }

    /// After a step of the writer: the held audio still due, and the
    /// converted part of what was due before.
    fn worked(&self, file: Option<&RecordingFile>, due_before: u64) {
        let due = file.map_or(0, |file| file.due() as u64);
        self.done
            .fetch_add(due_before.saturating_sub(due), Ordering::SeqCst);
        self.due.store(due, Ordering::SeqCst);
    }

    fn backlog(&self) -> MutexGuard<'_, Backlog> {
        self.backlog
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The writer took a buffer of `samples` off the queue.
    fn took(&self, samples: usize) {
        self.done.fetch_add(samples as u64, Ordering::SeqCst);
        let mut backlog = self.backlog();
        backlog.buffers = backlog.buffers.saturating_sub(1);
        backlog.samples = backlog.samples.saturating_sub(samples);
        drop(backlog);
        self.room.notify_all();
    }
}

/// Watches the writer's progress during a wait.
struct Progress<'a> {
    shared: &'a Shared,
    limit: Duration,
    seen: u64,
    since: Instant,
}

impl<'a> Progress<'a> {
    fn new(shared: &'a Shared, limit: Duration) -> Self {
        Self {
            shared,
            limit,
            seen: shared.progress.load(Ordering::SeqCst),
            since: Instant::now(),
        }
    }

    /// True once the writer made no progress for the limit.
    fn stalled(&mut self) -> bool {
        let now = self.shared.progress.load(Ordering::SeqCst);
        if now != self.seen {
            self.seen = now;
            self.since = Instant::now();
            return false;
        }
        self.since.elapsed() >= self.limit
    }
}

/// The limits of a writer's waits; shorter in tests.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Timing {
    stall: Duration,
    finish: Duration,
    finish_cap: Duration,
    moving: Duration,
    /// How long the writer's pace is measured before the stop judges
    /// whether the rest fits under the cap.
    pace_window: Duration,
    queue_wait: Duration,
    backlog: Duration,
    lag: Duration,
    discard_wait: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            stall: DISK_STALL_LIMIT,
            finish: FINISH_LIMIT,
            finish_cap: FINISH_CAP,
            moving: FINISH_MOVING,
            pace_window: FINISH_MOVING,
            queue_wait: QUEUE_WAIT,
            backlog: BACKLOG_LIMIT,
            lag: LAG_LIMIT,
            discard_wait: DISCARD_WAIT,
        }
    }
}

/// When the stop asked the recording to end. Shared by the stop and the
/// recording worker's writer, so one [`FINISH_LIMIT`] counts from the
/// moment the stop asked, including the buffers the worker still queued.
#[derive(Debug, Clone, Default)]
pub(crate) struct StopClock(Arc<OnceLock<Instant>>);

impl StopClock {
    /// Starts the clock; later calls keep the first time.
    pub(crate) fn start(&self) {
        let _ = self.0.set(Instant::now());
    }

    fn started(&self) -> Option<Instant> {
        self.0.get().copied()
    }
}

enum WriterMessage {
    Samples(Vec<f32>),
    Finish,
}

type Reply = Result<SavedRecording, CommandError>;

/// What the writer thread works on.
struct WriterJob {
    paths: RecordingPaths,
    data_dir: PathBuf,
    session_id: String,
    source_rate: u32,
    trim_silence: bool,
    /// A dictation's recording: marked [`pending_marker`] when finished.
    /// Not a test clip, which has no result to wait for.
    mark_pending: bool,
    limits: HeldLimits,
    shared: Arc<Shared>,
    #[cfg(test)]
    hooks: tests::Hooks,
}

/// The recording worker's handle on the writer thread.
pub(crate) struct RecordingWriter {
    paths: RecordingPaths,
    data_dir: PathBuf,
    session_id: String,
    queue: Option<Sender<WriterMessage>>,
    replies: Receiver<Reply>,
    shared: Arc<Shared>,
    /// Why the recording can't be saved, when this side saw it.
    error: Option<CommandError>,
    thread: Option<JoinHandle<()>>,
    /// Disconnected once the writer thread has ended, however it ended.
    ended: Receiver<()>,
    timing: Timing,
    stop_clock: StopClock,
    /// The most samples that may wait for the disk past a full queue
    /// ([`BACKLOG_LIMIT`] at the microphone's rate).
    backlog_limit: usize,
    /// The most backlog that may build up while the writer moves
    /// ([`LAG_LIMIT`] at the microphone's rate).
    lag_limit: usize,
    /// The backlog built up while the writer moved (samples).
    lag: usize,
    /// The backlog after the last buffer was queued (samples).
    last_backlog: usize,
    /// The writer's progress count when it last moved, and when this side
    /// saw it move.
    moved: (u64, Instant),
}

impl RecordingWriter {
    /// Starts the writer thread for a session. The file is created on that
    /// thread; a failure there fails the recording like any write.
    /// `data_dir` holds the failed recordings folder; the stop starts
    /// `stop_clock`. A `dictation`'s finished recording is marked
    /// [`pending_marker`] until its result reaches the person; a test
    /// clip's is not.
    pub(crate) fn start(
        temp_dir: &Path,
        data_dir: &Path,
        session_id: &str,
        source_rate: u32,
        trim_silence: bool,
        dictation: bool,
        stop_clock: StopClock,
    ) -> Self {
        #[allow(unused_mut)]
        let mut timing = Timing::default();
        // Tests: a disk that keeps moving, but slower than the microphone,
        // under a short stop limit.
        #[cfg(test)]
        let slow = temp_dir
            .to_string_lossy()
            .contains(tests::SIMULATE_SLOW_DISK);
        #[cfg(test)]
        if slow {
            timing.finish = tests::SLOW_DISK_FINISH_LIMIT;
            timing.finish_cap = tests::SLOW_DISK_FINISH_CAP;
        }
        // Tests: a disk that stops answering while a file named
        // `tests::FREEZE_SWITCH` is in the folder.
        #[cfg(test)]
        let freeze = temp_dir
            .to_string_lossy()
            .contains(tests::SIMULATE_FROZEN_DISK)
            .then(|| temp_dir.join(tests::FREEZE_SWITCH));
        let mut writer = Self::spawn(
            WriterJob {
                paths: RecordingPaths::new(temp_dir, session_id),
                data_dir: data_dir.to_path_buf(),
                session_id: session_id.to_string(),
                source_rate,
                trim_silence,
                mark_pending: dictation,
                limits: HeldLimits::for_rate(source_rate),
                shared: Shared::new(),
                #[cfg(test)]
                hooks: tests::Hooks {
                    pace: if slow {
                        tests::SLOW_DISK_PACE
                    } else {
                        Duration::ZERO
                    },
                    freeze,
                    ..tests::Hooks::default()
                },
            },
            timing,
        );
        writer.stop_clock = stop_clock;
        writer
    }

    fn spawn(job: WriterJob, timing: Timing) -> Self {
        // Unbounded: the backlog is bounded by [`Self::push`], in audio, so
        // what waits for a stalled disk is the writer's to write when it
        // comes back, even after the stop gave up.
        let (queue, messages) = unbounded::<WriterMessage>();
        let (reply, replies) = bounded(1);
        let (alive, ended) = bounded::<()>(0);
        let samples_in = |span: Duration| {
            (u64::from(job.source_rate) * span.as_millis() as u64 / 1_000) as usize
        };
        let backlog_limit = samples_in(timing.backlog);
        let lag_limit = samples_in(timing.lag);
        let mut writer = Self {
            paths: job.paths.clone(),
            data_dir: job.data_dir.clone(),
            session_id: job.session_id.clone(),
            queue: Some(queue),
            replies,
            shared: job.shared.clone(),
            error: None,
            thread: None,
            ended,
            timing,
            stop_clock: StopClock::default(),
            backlog_limit,
            lag_limit,
            lag: 0,
            last_backlog: 0,
            moved: (0, Instant::now()),
        };
        #[cfg(test)]
        tests::watch_writer(&writer.shared);
        let spawned = thread::Builder::new()
            .name("scribe-recording-writer".to_string())
            .spawn(move || {
                let _alive = alive;
                run_writer(job, messages, reply);
            });
        match spawned {
            Ok(handle) => writer.thread = Some(handle),
            Err(error) => writer.fail(failed_write(format!(
                "The writer thread did not start. {error}"
            ))),
        }
        writer
    }

    /// Whether the recording can no longer be saved.
    pub(crate) fn failed(&self) -> bool {
        self.shared.failed.load(Ordering::SeqCst)
    }

    fn fail(&mut self, error: CommandError) {
        self.shared.failed.store(true, Ordering::SeqCst);
        if self.error.is_none() {
            self.error = Some(error);
        }
    }

    /// Queues one buffer, captured at `captured`. While the queue is full
    /// it waits for room, but only while the writer keeps moving and until
    /// the buffer is [`QUEUE_WAIT`] old; then it queues the buffer anyway,
    /// held in memory until the disk takes it. Fails the recording once
    /// more than [`BACKLOG_LIMIT`] of audio would wait past a full queue,
    /// or once the backlog built up while the writer kept moving passes
    /// [`LAG_LIMIT`] (a disk slower than the microphone).
    pub(crate) fn push(&mut self, samples: Vec<f32>, captured: Instant) {
        if samples.is_empty() || self.failed() {
            return;
        }
        let len = samples.len();
        let shared = self.shared.clone();
        let mut backlog = shared.backlog();
        while backlog.buffers >= WRITER_QUEUE && self.writer_moving() {
            let left =
                (captured + self.timing.queue_wait).saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            backlog = shared
                .room
                .wait_timeout(backlog, left.min(POLL))
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
        // What the backlog does with this buffer, since the last one: grows
        // when the writer took less than a buffer meanwhile, shrinks as it
        // catches up. Only while the writer moves does it count: a freeze
        // is not slowness.
        let change = (backlog.samples + len) as i64 - self.last_backlog as i64;
        if self.writer_moving() {
            self.lag = (self.lag as i64 + change).max(0) as usize;
        }
        if self.lag > self.lag_limit {
            drop(backlog);
            let error = self.behind_the_microphone();
            self.fail(error);
            return;
        }
        if backlog.buffers >= WRITER_QUEUE && backlog.samples + len > self.backlog_limit {
            drop(backlog);
            let error = self.waited_too_long();
            self.fail(error);
            return;
        }
        backlog.buffers += 1;
        backlog.samples += len;
        self.last_backlog = backlog.samples;
        drop(backlog);
        let sent = self
            .queue
            .as_ref()
            .is_some_and(|queue| queue.send(WriterMessage::Samples(samples)).is_ok());
        if !sent {
            self.fail(writer_stopped());
        }
    }

    /// Whether the writer made progress within [`QUEUE_WAIT`].
    fn writer_moving(&mut self) -> bool {
        let progress = self.shared.progress.load(Ordering::SeqCst);
        if progress != self.moved.0 {
            self.moved = (progress, Instant::now());
        }
        self.moved.1.elapsed() < self.timing.queue_wait
    }

    fn waited_too_long(&self) -> CommandError {
        failed_write(format!(
            "More than {} s of it waited for the disk.",
            self.timing.backlog.as_secs_f32()
        ))
    }

    fn behind_the_microphone(&self) -> CommandError {
        failed_write(format!(
            "The disk fell {} s behind the microphone.",
            self.timing.lag.as_secs_f32()
        ))
    }

    fn stalled(&self) -> CommandError {
        failed_write(format!(
            "The disk did not keep up for {} s.",
            self.timing.stall.as_secs_f32()
        ))
    }

    /// How long the writer needs for what is left (the queued buffers and
    /// the held audio still due) at the pace it kept over the last
    /// [`FINISH_MOVING`]: `pace` is the writer's work at each look, oldest
    /// first, and this adds `(now, done)` and drops what fell out of the
    /// window. `None` until a whole window was seen, or when it made no
    /// progress in it (the moving and stall rules judge that).
    fn time_left(
        &self,
        pace: &mut VecDeque<(Instant, u64)>,
        now: Instant,
        done: u64,
    ) -> Option<Duration> {
        pace.push_back((now, done));
        let window = self.timing.pace_window;
        // Keep one look at or before the window's start, the newest such.
        while pace
            .get(1)
            .is_some_and(|&(at, _)| now.saturating_duration_since(at) >= window)
        {
            pace.pop_front();
        }
        let &(from, done_then) = pace.front()?;
        let spent = now.saturating_duration_since(from);
        if spent < window || done <= done_then {
            return None;
        }
        let left = self.shared.backlog().samples as u64 + self.shared.due.load(Ordering::SeqCst);
        Some(spent.mul_f64(left as f64 / (done - done_then) as f64))
    }

    fn would_take(&self, needed: Duration) -> CommandError {
        failed_write(format!(
            "Saving the rest would take about {:.0} s more, past the {} s limit.",
            needed.as_secs_f32(),
            self.timing.finish_cap.as_secs_f32()
        ))
    }

    fn too_slow(&self, limit: Duration) -> CommandError {
        failed_write(format!(
            "Saving it took longer than {} s.",
            limit.as_secs_f32()
        ))
    }

    /// Finishes the file: `<session>.wav`, or the error that stopped it.
    /// Waits until [`FINISH_LIMIT`] after the stop started, and past it
    /// while the writer keeps moving ([`FINISH_MOVING`]) up to
    /// [`FINISH_CAP`]; less when the writer makes no progress for
    /// [`DISK_STALL_LIMIT`]. Then the writer keeps the file with the failed
    /// recordings when it gets there.
    pub(crate) fn finish(mut self) -> Reply {
        self.stop_clock.start();
        if let Some(error) = self.error.clone() {
            self.abandon();
            return Err(error);
        }
        let started = self.stop_clock.started().unwrap_or_else(Instant::now);
        let deadline = started + self.timing.finish;
        let sent = self
            .queue
            .as_ref()
            .is_some_and(|queue| queue.send(WriterMessage::Finish).is_ok());
        if !sent {
            return self.give_up(writer_stopped());
        }
        let cap = started + self.timing.finish_cap;
        let mut progress = Progress::new(&self.shared, self.timing.stall);
        // The writer's work at each look over the last pace window, and
        // since when every estimate has said the rest would not make the cap.
        let mut pace = VecDeque::new();
        let mut over_cap_since: Option<Instant> = None;
        loop {
            match self.replies.recv_timeout(POLL) {
                Ok(reply) => return reply,
                Err(RecvTimeoutError::Disconnected) => {
                    self.abandon();
                    return Err(writer_stopped());
                }
                Err(RecvTimeoutError::Timeout) => {
                    if progress.stalled() {
                        let error = self.stalled();
                        return self.give_up(error);
                    }
                    let now = Instant::now();
                    if now >= cap {
                        let error = self.too_slow(self.timing.finish_cap);
                        return self.give_up(error);
                    }
                    let done = self.shared.done.load(Ordering::SeqCst);
                    let needed = self.time_left(&mut pace, now, done);
                    // Past the limit, what is left would not be done by the
                    // cap at the pace of the last window, at every look for
                    // a whole window: no point in holding the stop up for
                    // it. Before the limit nothing is judged, so a slow
                    // start (a scan of the spool file as it opens, a disk
                    // waking) is not held against a writer that then
                    // speeds up.
                    match needed {
                        Some(needed) if now >= deadline && now + needed > cap => {
                            let since = *over_cap_since.get_or_insert(now);
                            if now.saturating_duration_since(since) >= self.timing.pace_window {
                                let error = self.would_take(needed);
                                return self.give_up(error);
                            }
                        }
                        _ => over_cap_since = None,
                    }
                    // Past the limit, only a writer that keeps moving (one
                    // releasing a long pause from a slow disk) is waited for.
                    if now >= deadline && progress.since.elapsed() >= self.timing.moving {
                        let error = self.too_slow(self.timing.finish);
                        return self.give_up(error);
                    }
                }
            }
        }
    }

    /// Stops waiting: the writer's answer if it came just now, else `error`.
    fn give_up(&mut self, error: CommandError) -> Reply {
        {
            let mut fate = self.shared.lock();
            if let Ok(reply) = self.replies.try_recv() {
                return reply;
            }
            if *fate == Fate::Open {
                *fate = Fate::Abandoned;
            }
        }
        self.abandon();
        Err(error)
    }

    /// No stop will be waited for: what was saved goes to the failed
    /// recordings, kept by the writer, or from here if it has ended.
    fn abandon(&mut self) {
        {
            let mut fate = self.shared.lock();
            if *fate == Fate::Open {
                *fate = Fate::Abandoned;
            }
        }
        self.queue = None;
        // A writer that is ending (it panicked) is given a moment to be
        // gone; one that is stuck keeps the file itself when it gets there.
        if let Err(RecvTimeoutError::Disconnected) = self.ended.recv_timeout(POLL) {
            if let Some(thread) = self.thread.take() {
                if thread.join().is_err() {
                    log::error!("Session {}: the recording writer panicked", self.session_id);
                }
            }
            keep_recording(
                &self.paths.partial,
                &self.paths.spool,
                None,
                &self.data_dir,
                &self.session_id,
                "the recording's writer stopped",
            );
        }
    }

    /// Deletes the recording's files before returning, whatever happened
    /// to the writer; a writer still busy deletes anything it still writes
    /// when it stops.
    pub(crate) fn discard(mut self) {
        *self.shared.lock() = Fate::Discarded;
        self.queue = None;
        remove_recording_files(&self.paths, &self.session_id);
        match self.ended.recv_timeout(self.timing.discard_wait) {
            Err(RecvTimeoutError::Disconnected) => {
                if let Some(thread) = self.thread.take() {
                    let _ = thread.join();
                }
                remove_recording_files(&self.paths, &self.session_id);
            }
            _ => log::warn!(
                "Session {}: the recording's writer is still busy; it deletes the recording when it stops",
                self.session_id
            ),
        }
    }
}

impl Drop for RecordingWriter {
    /// Dropped without a stop (the recording worker panicked): the writer
    /// keeps what was saved with the failed recordings.
    fn drop(&mut self) {
        let mut fate = self.shared.lock();
        if *fate == Fate::Open {
            *fate = Fate::Abandoned;
        }
    }
}

fn run_writer(job: WriterJob, messages: Receiver<WriterMessage>, reply: Sender<Reply>) {
    let shared = job.shared.clone();
    let mut error: Option<CommandError> = None;
    let mut file = match RecordingFile::create_with(
        job.paths.clone(),
        job.source_rate,
        job.trim_silence,
        job.limits,
    ) {
        Ok(file) => Some(file),
        Err(cause) => {
            log::error!(
                "Session {}: could not create the recording file: {cause}",
                job.session_id
            );
            error = Some(failed_write(cause));
            shared.failed.store(true, Ordering::SeqCst);
            None
        }
    };
    loop {
        let backlog = error.is_none() && file.as_ref().is_some_and(RecordingFile::has_backlog);
        let message = if backlog {
            match messages.try_recv() {
                Ok(message) => Some(message),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => break,
            }
        } else {
            match messages.recv() {
                Ok(message) => Some(message),
                Err(_) => break,
            }
        };
        #[cfg(test)]
        job.hooks.before_message(backlog);
        match shared.fate() {
            Fate::Open => {}
            Fate::Abandoned => return keep_the_rest(&job, file, error, message, &messages),
            fate => return settle(&job, file, fate),
        }
        let due_before = file.as_ref().map_or(0, |file| file.due() as u64);
        match message {
            Some(WriterMessage::Finish) => return finish_file(&job, file, error, &reply),
            Some(WriterMessage::Samples(samples)) => {
                write_samples(&job, &mut file, &mut error, &samples);
            }
            None => {
                if let Some(current) = file.as_mut() {
                    if let Err(cause) = current.release_slice() {
                        error = Some(write_failed(&job, cause));
                    }
                }
            }
        }
        shared.worked(file.as_ref(), due_before);
        shared.bump();
    }
    // Every handle on the queue is gone: the fate was set before.
    match shared.fate() {
        Fate::Open | Fate::Abandoned => keep_the_rest(&job, file, error, None, &messages),
        fate => settle(&job, file, fate),
    }
}

/// Writes one buffer from the queue, unless the file already failed.
fn write_samples(
    job: &WriterJob,
    file: &mut Option<RecordingFile>,
    error: &mut Option<CommandError>,
    samples: &[f32],
) {
    if error.is_none() {
        if let Some(current) = file.as_mut() {
            if let Err(cause) = current.push(samples) {
                *error = Some(write_failed(job, cause));
            }
        }
    }
    job.shared.took(samples.len());
}

fn write_failed(job: &WriterJob, cause: io::Error) -> CommandError {
    log::error!(
        "Session {}: writing the recording failed: {cause}",
        job.session_id
    );
    job.shared.failed.store(true, Ordering::SeqCst);
    failed_write(cause)
}

/// No stop will collect the recording (the stop gave up waiting, or the
/// recording worker went away): every buffer still queued is written, the
/// file is finished and kept with the failed recordings, so nothing that
/// reached the writer is lost. `next` is a message already taken off the
/// queue. A cancel that comes meanwhile still deletes everything.
fn keep_the_rest(
    job: &WriterJob,
    mut file: Option<RecordingFile>,
    mut error: Option<CommandError>,
    mut next: Option<WriterMessage>,
    messages: &Receiver<WriterMessage>,
) {
    loop {
        match next.take() {
            Some(WriterMessage::Samples(samples)) => {
                write_samples(job, &mut file, &mut error, &samples);
                job.shared.bump();
            }
            Some(WriterMessage::Finish) => break,
            None => {}
        }
        // The stop side has let go of the queue, or is about to.
        let Ok(message) = messages.recv() else {
            break;
        };
        #[cfg(test)]
        job.hooks.before_message(false);
        if job.shared.fate() == Fate::Discarded {
            return settle(job, file, Fate::Discarded);
        }
        next = Some(message);
    }
    let kept = match (file, error) {
        (Some(file), None) => match file.complete() {
            Ok(completed) => Some(completed.output.file),
            Err((cause, file)) => {
                log::error!(
                    "Session {}: finishing the recording file failed: {cause}",
                    job.session_id
                );
                Some(file)
            }
        },
        (file, _) => file.map(RecordingFile::close),
    };
    keep_recording(
        &job.paths.partial,
        &job.paths.spool,
        kept,
        &job.data_dir,
        &job.session_id,
        "the recording was not finished",
    );
}

/// Carries out a fate the stop side decided ([`keep_the_rest`] carries out
/// [`Fate::Abandoned`]).
fn settle(job: &WriterJob, file: Option<RecordingFile>, fate: Fate) {
    if fate == Fate::Discarded {
        if let Some(file) = file {
            file.discard();
        }
        remove_recording_files(&job.paths, &job.session_id);
    }
}

/// The stop: the file finished and renamed to `<session>.wav`, unless the
/// stop stopped waiting first; on an error, what was saved is kept with the
/// failed recordings.
fn finish_file(
    job: &WriterJob,
    file: Option<RecordingFile>,
    error: Option<CommandError>,
    reply: &Sender<Reply>,
) {
    let keep = |file: Option<File>, why: &str| {
        keep_recording(
            &job.paths.partial,
            &job.paths.spool,
            file,
            &job.data_dir,
            &job.session_id,
            why,
        )
    };
    let mut file = match (file, error) {
        (Some(file), None) => file,
        (file, error) => {
            keep(
                file.map(RecordingFile::close),
                "writing the recording failed",
            );
            let _ = reply.send(Err(error.unwrap_or_else(writer_stopped)));
            return;
        }
    };
    // What speech released, a slice at a time, so the stop sees progress.
    while file.has_backlog() {
        #[cfg(test)]
        job.hooks.before_slice();
        let due_before = file.due() as u64;
        if let Err(cause) = file.release_slice() {
            let error = write_failed(job, cause);
            keep(Some(file.close()), "writing the recording failed");
            let _ = reply.send(Err(error));
            return;
        }
        job.shared.worked(Some(&file), due_before);
        job.shared.bump();
    }
    let completed = match file.complete() {
        Ok(completed) => completed,
        Err((cause, file)) => {
            log::error!(
                "Session {}: finishing the recording file failed: {cause}",
                job.session_id
            );
            keep(Some(file), "finishing the recording failed");
            let _ = reply.send(Err(failed_write(cause)));
            return;
        }
    };
    #[cfg(test)]
    thread::sleep(job.hooks.before_rename);
    if job.shared.fate() != Fate::Open {
        keep(
            Some(completed.output.file),
            "the stop stopped waiting for the recording",
        );
        return;
    }
    // The marker first, made durable, then the final name: whatever stops
    // Scribe in between, a finished `<session>.wav` of a dictation always
    // has its marker (a marker beside a `.partial.wav` goes with it when
    // that is kept at the next start). Failing to write it does not fail
    // a recording that is saved: tried once more, then logged, and the
    // WAV, unmarked, is left to the sweep if Scribe also stops before its
    // result.
    if job.mark_pending {
        mark_pending_or_log(&completed.paths.pending, &job.session_id, mark_pending);
    }
    if let Err(cause) = rename_with_retries(&completed.paths.partial, &completed.paths.saved) {
        log::error!(
            "Session {}: the finished recording could not be renamed: {cause}",
            job.session_id
        );
        let kept = keep(
            Some(completed.output.file),
            "the finished recording could not be renamed",
        );
        let kept = if kept {
            " What was saved is kept with the failed recordings."
        } else {
            ""
        };
        let _ = reply.send(Err(failed_write(format!(
            "It could not be renamed ({cause}).{kept}"
        ))));
        return;
    }
    let saved = completed.saved();
    let mut fate = job.shared.lock();
    if *fate == Fate::Open {
        *fate = Fate::Saved;
        let _ = reply.send(Ok(saved));
    } else {
        drop(fate);
        keep_recording(
            &saved.path,
            &job.paths.spool,
            None,
            &job.data_dir,
            &job.session_id,
            "the stop stopped waiting for the recording",
        );
    }
}

/// At startup: a recording Scribe was making when it crashed or was killed
/// is moved into the failed recordings folder (`DataDirs::failed_recordings`,
/// kept and pruned as a recording whose transcription failed), with its
/// header repaired to cover everything written. A file with no audio in it
/// and spool files are deleted. A file another Scribe has open (a recording
/// it is making now, [`open_owned`]) and `active`, a recording this run is
/// making, are left alone.
///
/// A finished recording (`<session>.wav`) of a dictation whose result
/// never reached the person is an orphan: Scribe quit or crashed between
/// the stop and the result. It is moved into the failed recordings (never
/// overwriting one there, never deleted), so the sweep of old temp files
/// never deletes it. Only when both hold:
///
/// - its `<session>.pending` marker ([`pending_marker`]) is there: written
///   before the recording got its final name, removed once the result
///   reached the person. Every other WAV (a test clip, a "Transcribe
///   anyway" copy, a leftover the dictation could not remove, any file an
///   older Scribe left, which marks nothing) stays for the sweep exactly as
///   before;
/// - it was created and last modified more than [`ORPHAN_MARGIN`] before
///   `started` (this run's start): never a file of this run, whatever its
///   modified time, nor one another Scribe sharing the folder is still
///   transcribing.
///
/// A younger orphan is left for a later start; it can't be swept first,
/// since the sweep only takes files a day old and runs after this, in the
/// same pass. A marker whose recording is gone is left to that sweep.
/// Returns how many were kept.
pub(crate) fn keep_interrupted_recordings(
    temp_dir: &Path,
    data_dir: &Path,
    active: Option<&str>,
    started: SystemTime,
) -> usize {
    let finished_before = started
        .checked_sub(ORPHAN_MARGIN)
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let Ok(entries) = fs::read_dir(temp_dir) else {
        return 0;
    };
    let mut kept = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let (session, kind) = if let Some(session) = name.strip_suffix(PARTIAL_SUFFIX) {
            (session, Left::Partial)
        } else if let Some(session) = name.strip_suffix(SPOOL_SUFFIX) {
            (session, Left::Spool)
        } else if let Some(session) = name.strip_suffix(".wav") {
            (session, Left::Finished)
        } else {
            continue;
        };
        if active == Some(session) {
            continue;
        }
        if kind == Left::Finished {
            if is_orphan(temp_dir, &path, session, finished_before)
                && keep_orphan(&path, data_dir, session)
            {
                kept += 1;
            }
            continue;
        }
        // Being written: by this Scribe or another one sharing the folder.
        let Ok(file) = open_owned(&path, false) else {
            continue;
        };
        if kind == Left::Spool {
            let _ = fs::remove_file(&path);
            continue;
        }
        let spool = path.with_file_name(format!("{session}{SPOOL_SUFFIX}"));
        if keep_recording(
            &path,
            &spool,
            Some(file),
            data_dir,
            session,
            "Scribe stopped while recording",
        ) {
            kept += 1;
        }
    }
    kept
}

/// Whether the finished `<session>.wav` at `path` is an orphan (see
/// [`keep_interrupted_recordings`]).
fn is_orphan(temp_dir: &Path, path: &Path, session: &str, finished_before: SystemTime) -> bool {
    if !pending_marker(temp_dir, session).exists() {
        return false;
    }
    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    let old = |time: io::Result<SystemTime>| time.is_ok_and(|time| time < finished_before);
    // A file system that keeps no creation time has only the modified one.
    let created_old = match metadata.created() {
        Err(error) if error.kind() == io::ErrorKind::Unsupported => true,
        created => old(created),
    };
    created_old && old(metadata.modified())
}

/// Moves an orphan into the failed recordings as it is: no header repair
/// (it was finished), and never deleted, even when empty. Left alone when
/// another Scribe has it open.
fn keep_orphan(path: &Path, data_dir: &Path, session: &str) -> bool {
    let Ok(file) = open_owned(path, false) else {
        return false;
    };
    drop(file);
    match crate::dictation::move_to_failed_recordings(data_dir, path, session) {
        Ok(_) => {
            log::warn!(
                "Session {session}: Scribe stopped before the recording was transcribed; it is kept with the failed recordings"
            );
            true
        }
        Err(error) => {
            log::warn!(
                "Session {session}: a recording never transcribed could not be kept with the failed recordings ({error}); the next start tries again"
            );
            false
        }
    }
}

/// How long before this run's start a finished recording must have been
/// created and last written to be taken for an orphan: 30 minutes. Longer
/// than any transcription and its retry by another Scribe sharing the
/// folder (the longest, a 60-minute recording on a slow CPU, takes minutes;
/// a download of the model first is not part of it), and far shorter than
/// the day after which the sweep deletes temp files.
pub(crate) const ORPHAN_MARGIN: Duration = Duration::from_secs(30 * 60);

/// Session ids of "Transcribe anyway" copies start with this, so they are
/// told apart from recordings in the temp folder. A copy is never marked
/// [`pending_marker`] (the original is kept elsewhere).
pub(crate) const COPY_PREFIX: &str = "copy-";

/// What [`keep_interrupted_recordings`] found in the temp folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Left {
    /// A recording being written when Scribe stopped.
    Partial,
    /// A spool file of held-back audio.
    Spool,
    /// A finished recording never transcribed.
    Finished,
}

/// Session ids of test clips start with this, so their WAVs, which only
/// the Settings page plays back, are never taken for recordings.
pub(crate) const TEST_CLIP_PREFIX: &str = "test-clip-";

/// Sets the sizes in a partial file's header to what the file holds: the
/// audio written after its last header update is kept too.
fn repair_header(file: &mut File) -> io::Result<()> {
    let mut header = [0u8; WAV_HEADER_BYTES as usize];
    file.seek(SeekFrom::Start(0))?;
    file.read_exact(&mut header)?;
    if &header[0..4] != b"RIFF" || &header[8..12] != b"WAVE" || &header[36..40] != b"data" {
        return Err(io::Error::other("not a recording Scribe wrote"));
    }
    let length = file.metadata()?.len();
    // Whole 16-bit samples only.
    let data = (length - WAV_HEADER_BYTES) & !1;
    file.set_len(WAV_HEADER_BYTES + data)?;
    let data = u32::try_from(data)
        .ok()
        .filter(|data| *data <= u32::MAX - 36)
        .ok_or_else(|| io::Error::other("too long for a WAV file"))?;
    file.seek(SeekFrom::Start(0))?;
    file.write_all(&wav_header(data))?;
    file.flush()
}

#[cfg(test)]
pub(crate) mod tests;
