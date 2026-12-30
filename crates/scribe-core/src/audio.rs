use std::{fs, path::PathBuf, thread, time::Duration};

use chrono::{DateTime, Local, Utc};
use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    Device, SampleFormat, Stream, StreamConfig,
};
use crossbeam_channel::{bounded, unbounded, Receiver, Sender};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, PoisonError,
    },
    time::Instant,
};

use crate::{
    app_state::{AppEvent, AppStatus},
    backend::BackendState,
    core::Core,
    dictation_state::Parts,
    dictation_worker::{DictationCommand, DictationWorker},
    error::CommandError,
    events::CoreEvent,
    host::Host,
    mic_check::{self, CaptureEndpoint, MicOff},
    next_dictation::NextDictation,
    output::StopTarget,
    recording_file::{RecordingWriter, StopClock},
    settings::AppSettings,
    transcript::RecordingTimes,
};

pub(crate) const TARGET_SAMPLE_RATE: u32 = 16_000;
pub(crate) const TARGET_CHANNELS: u16 = 1;
pub(crate) const TARGET_BITS_PER_SAMPLE: u16 = 16;
const LEVEL_EVENT_INTERVAL: Duration = Duration::from_millis(40);
const DEFAULT_TEST_CLIP_MS: u64 = 3_000;
/// Per-chunk RMS at or above this counts as speech. Silence auto-stop and the
/// incremental segmenter only arm after at least one speech chunk, so a
/// recording that never picks up any voice is not cut short or segmented.
pub(crate) const AUTO_STOP_SPEECH_RMS: f32 = 0.03;
/// RMS below this counts as silence, for the auto-stop countdown and the
/// incremental segmenter. Sits below typical speech levels but above quiet
/// room noise. Very quiet speech can stay under it, so the saved
/// recording's trim listens closer ([`FaintSound`]).
pub(crate) const SILENCE_RMS_THRESHOLD: f32 = 0.015;
/// The quietest sound [`FaintSound`] hears, however still the room.
const FAINT_SOUND_RMS: f32 = 0.003;

/// Tells sound from the room's own noise, also below
/// [`SILENCE_RMS_THRESHOLD`]: a window is sound when it is twice as loud as
/// the quietest one of the last 5 to 10 s (speech has gaps in it all the
/// time, so that is the room), but always from [`SILENCE_RMS_THRESHOLD`]
/// up and never below [`FAINT_SOUND_RMS`].
pub(crate) struct FaintSound {
    /// The quietest window of the 5 s before `newest`, and of `newest`.
    older: f32,
    newest: f32,
    /// Samples in `newest`, and how many make 5 s.
    counted: usize,
    half: usize,
}

impl FaintSound {
    pub(crate) fn new(sample_rate: u32) -> Self {
        Self {
            older: f32::INFINITY,
            newest: f32::INFINITY,
            counted: 0,
            half: sample_rate as usize * 5,
        }
    }

    /// Whether the next window is sound.
    pub(crate) fn hears(&mut self, window: &[f32]) -> bool {
        if self.counted >= self.half {
            self.older = std::mem::replace(&mut self.newest, f32::INFINITY);
            self.counted = 0;
        }
        let rms = chunk_rms(window);
        self.counted += window.len();
        self.newest = self.newest.min(rms);
        let room = self.older.min(self.newest);
        rms >= (2.0 * room).clamp(FAINT_SOUND_RMS, SILENCE_RMS_THRESHOLD)
    }
}

/// How much of what is said after a user-initiated stop is still recorded.
/// People press stop while the last word is still leaving their mouth (and in
/// WASAPI buffers); cutting the stream at the keypress clips it. Counted in
/// what the microphone heard, not in what arrived
/// (`next_dictation::LATE_AUDIO`).
pub(crate) const STOP_GRACE: Duration = Duration::from_millis(400);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MicrophoneInfo {
    pub id: String,
    pub name: String,
    pub endpoint_id: Option<String>,
    pub is_default: bool,
    pub is_selected: bool,
    pub is_available: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartRecordingRequest {
    pub microphone_id: Option<String>,
    pub max_duration_ms: Option<u64>,
    /// Note-taking dictation (tilde+Q): saved to history flagged as a note,
    /// never auto-pasted; the pill renders blue while it records.
    #[serde(default)]
    pub is_note: bool,
    /// Selected-text transform: this recording captures a spoken *instruction*.
    /// Its transcribed text is routed to the transform engine (rewrite the
    /// previously-captured selection) instead of being saved/pasted as
    /// dictation. Set only by the Transform Selection hotkey path.
    #[serde(default)]
    pub is_transform: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingSessionInfo {
    pub session_id: String,
    pub microphone_id: String,
    pub microphone_name: String,
    pub sample_rate: u32,
    pub channels: u16,
    pub started_at: DateTime<Utc>,
    /// Hard stop for this recording: the safety ceiling, or a test clip's
    /// length.
    pub max_duration_ms: u64,
    pub is_test_clip: bool,
    pub is_note: bool,
    pub is_transform: bool,
    /// True when the microphone chosen in Settings isn't connected and this
    /// recording fell back to the system default, so the UI can say so.
    pub microphone_fallback: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordingResultStatus {
    Completed,
    TooShort,
    Cancelled,
    TimedOut,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingResult {
    pub session_id: String,
    pub status: RecordingResultStatus,
    pub wav_path: Option<String>,
    pub duration_ms: u64,
    pub sample_rate: u32,
    pub channels: u16,
    pub bits_per_sample: u16,
    pub bytes_written: Option<u64>,
    pub reason: Option<String>,
    pub started_at: DateTime<Utc>,
    pub stopped_at: DateTime<Utc>,
    /// The same, for the entry its text becomes. None when they can't be
    /// known: the PC's clock was set meanwhile, or the recording was kept by
    /// an older Scribe. Engine-side only.
    #[serde(skip)]
    pub times: Option<RecordingTimes>,
    #[serde(default)]
    pub is_note: bool,
    #[serde(default)]
    pub is_transform: bool,
    /// True when the recording ended because the mic was disconnected
    /// mid-capture. The salvaged audio is transcribed and saved to History so
    /// nothing is lost, but it is NOT auto-pasted — a mic dying on dead air
    /// otherwise pastes Whisper's silence hallucinations into the focused app.
    #[serde(default)]
    pub disconnected: bool,
    /// Every captured sample was digital silence (see
    /// [`mic_check::is_digital_silence`]): the microphone is switched off
    /// somewhere Windows can't see. Not transcribed; the user is told to check
    /// the mute switch. Engine-side only, not sent to the windows.
    #[serde(skip)]
    pub digital_silence: bool,
    /// "Transcribe anyway" of a kept "Nothing heard" recording: no speech
    /// check, and the text is saved, not pasted. Engine-side only.
    #[serde(skip)]
    pub forced: bool,
    /// Whether this recording's start cue played. For a watched microphone
    /// it waits for the first sound; a recording stopped before that gets no
    /// stop cue either, so the cues always come in pairs. Engine-side only.
    #[serde(skip, default = "start_cue_played_by_default")]
    pub start_cue_played: bool,
}

fn start_cue_played_by_default() -> bool {
    true
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioLevelEvent {
    pub session_id: String,
    pub level: f32,
    pub peak: f32,
    pub rms: f32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingErrorEvent {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StopReason {
    Completed,
    Cancelled,
    Timeout,
    /// The capture stream errored mid-recording (e.g. the mic was unplugged or
    /// disabled). Finalized like a normal completion — whatever was captured
    /// before the drop is still transcribed — but with no stop-grace sleep
    /// (the device is gone) so it tears down immediately.
    Disconnected,
}

#[derive(Debug)]
struct AudioChunk {
    samples: Vec<f32>,
    /// When the buffer left the microphone (how long the worker may wait
    /// for room in the writer's queue, `recording_file::QUEUE_WAIT`).
    captured: Instant,
    /// When its last sample was heard, which is before the buffer arrives:
    /// where one recording ends and the next begins is decided by this
    /// ([`Heard`]).
    reaches: Instant,
}

impl AudioChunk {
    /// A buffer whose device does not say when it was heard: just now.
    #[cfg(any(test, feature = "e2e-audio"))]
    fn new(samples: Vec<f32>) -> Self {
        Self::heard(samples, Instant::now())
    }

    fn heard(samples: Vec<f32>, reaches: Instant) -> Self {
        Self {
            samples,
            captured: Instant::now(),
            reaches,
        }
    }

    /// When its first sample was heard.
    fn begins(&self, sample_rate: u32) -> Instant {
        let length = Duration::from_millis(duration_ms(self.samples.len(), sample_rate));
        self.reaches.checked_sub(length).unwrap_or(self.reaches)
    }
}

/// What a recording has heard so far, by when it was heard. Its worker
/// writes it, a stop's grace reads it (`next_dictation`).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct HeardSoFar {
    /// Its first sample.
    pub(crate) begins: Option<Instant>,
    /// Its first buffer that is not all zeros.
    pub(crate) sound: Option<Instant>,
    /// The end of its last buffer.
    pub(crate) until: Option<Instant>,
    /// Its last buffer was all zeros.
    pub(crate) silent: bool,
    /// Nothing more comes: the stream failed, or it was closed.
    pub(crate) over: bool,
    /// The stream failed.
    failed: bool,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Heard(Arc<Mutex<HeardSoFar>>);

impl Heard {
    pub(crate) fn get(&self) -> HeardSoFar {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn add(&self, chunk: &AudioChunk, sample_rate: u32) {
        let begins = chunk.begins(sample_rate);
        let silent = mic_check::is_digital_silence(&chunk.samples);
        let mut heard = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        heard.begins.get_or_insert(begins);
        if !silent {
            heard.sound.get_or_insert(begins);
        }
        heard.until = Some(chunk.reaches);
        heard.silent = silent;
    }

    /// Whether both are of the same recording.
    pub(crate) fn is(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub(crate) fn end(&self) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).over = true;
    }

    fn fail(&self) {
        let mut heard = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        heard.over = true;
        heard.failed = true;
    }
}

#[derive(Debug)]
enum WorkerControl {
    Stop(StopReason),
}

pub struct AudioService {
    temp_dir: PathBuf,
    active: Option<RecordingSession>,
    last_test_clip: Option<PathBuf>,
    /// The saved microphone whose absence was last logged, so a stale
    /// choice is logged once, not on every dictation.
    fallback_logged: Option<String>,
    /// Tests: record from this clip in place of a microphone.
    #[cfg(test)]
    pub(crate) test_clip: Option<PathBuf>,
    /// Tests: record in this room in place of a microphone.
    #[cfg(test)]
    test_room: Option<Arc<crate::test_room::Room>>,
    /// Tests: shorter no-audio limits than the shipped ones.
    #[cfg(test)]
    no_audio: mic_check::NoAudioLimits,
}

/// How the recording worker watches and learns about the microphone
/// (`mic_check::LiveWatch`, `mic_check::MicMemory`).
struct LiveSetup {
    /// The device answers at once: the start cue waits for its first sound,
    /// and nothing but zeros until then ends the recording.
    watched: bool,
    /// Where to record what this recording showed about the device; `None`
    /// for an input that is not a microphone (the end-to-end test audio
    /// without a device name).
    memory: Option<Arc<mic_check::MicMemory>>,
    device_id: String,
    /// Shared with the session: set when the held start cue plays.
    start_cue_played: Arc<AtomicBool>,
    /// When the recording was asked for (the key press), to log how long the
    /// first sound took to arrive.
    requested: Option<Instant>,
    /// When the recording began.
    began: Moment,
    /// How long the stream may deliver nothing.
    no_audio: mic_check::NoAudioLimits,
    /// Shared with the session: what the recording has heard.
    heard: Heard,
}

/// Logged when the start cue waits for the microphone's first sound. The
/// Windows end-to-end job looks for it.
pub const START_CUE_HELD_LOG: &str = "Start cue held until the microphone sends sound";

struct RecordingSession {
    info: RecordingSessionInfo,
    /// `None` once the capture ended before the stop's job
    /// ([`end_next_capture`]).
    stream: Option<CaptureStream>,
    control_tx: Sender<WorkerControl>,
    worker: thread::JoinHandle<Result<RecordingResult, CommandError>>,
    /// Set once the start cue has played (at once, or at a watched
    /// microphone's first sound).
    start_cue_played: Arc<AtomicBool>,
    heard: Heard,
    /// Started by the stop: the recording's writer has
    /// `recording_file::FINISH_LIMIT` from then, in all.
    stop_clock: StopClock,
    /// Set when it was stopped while the dictation before it was still being
    /// finished (`next_dictation`).
    stopped_early: Option<StoppedEarly>,
}

/// A stop that came before the dictation worker could act on it.
#[derive(Debug, Clone, Copy)]
struct StoppedEarly {
    at: Instant,
    /// The app in front then: where the text goes.
    target: StopTarget,
}

/// How a recording starts.
#[derive(Debug, Clone, Default)]
struct Start {
    /// When it was asked for.
    requested: Option<Instant>,
    /// It records beside the job that finishes the dictation before it: the
    /// windows hear about it when it is taken over
    /// ([`announce_next_recording`]).
    next: bool,
    /// Where the recording says what it has heard.
    heard: Heard,
}

#[derive(Debug)]
struct StartOutcome {
    info: RecordingSessionInfo,
    started: bool,
}

struct DeviceCandidate {
    info: MicrophoneInfo,
    device: Device,
    /// Windows lists more than one capture endpoint under this device's
    /// name, so its endpoint id is matched by position, a guess.
    shares_its_name: bool,
}

impl AudioService {
    pub fn new(temp_dir: PathBuf) -> Self {
        Self {
            temp_dir,
            active: None,
            last_test_clip: None,
            fallback_logged: None,
            #[cfg(test)]
            test_clip: None,
            #[cfg(test)]
            test_room: None,
            #[cfg(test)]
            no_audio: mic_check::NoAudioLimits::default(),
        }
    }

    /// Logs once per saved choice that it isn't connected. The dashboard
    /// says so once too (`microphoneFallback` on the start event). The choice
    /// is kept, not replaced by the stand-in: a headset that is only
    /// unplugged for now is used again as soon as it is back. Neither
    /// microphone is named: people's names are in them, and saved ids can
    /// hold the name.
    fn note_fallback(&mut self, selected_mic_id: Option<&str>) {
        let selected = format!("{selected_mic_id:?}");
        if self.fallback_logged.as_deref() == Some(selected.as_str()) {
            log::debug!("The selected microphone is still not connected; using another");
            return;
        }
        self.fallback_logged = Some(selected);
        log::warn!(
            "The selected microphone is not connected; recording with another instead (logged once until it is back)"
        );
    }

    /// Tests: the thread that records dies, as in a bug or on a broken disk.
    #[cfg(test)]
    pub(crate) fn kill_worker(&mut self) {
        let session = self.active.as_mut().expect("a recording");
        session.worker = thread::spawn(|| panic!("the recording worker died (test)"));
    }

    fn set_last_test_clip(&mut self, path: PathBuf) {
        self.last_test_clip = Some(path);
    }

    fn last_test_clip_path(&self) -> Option<PathBuf> {
        self.last_test_clip.clone()
    }

    fn list_microphones(
        &self,
        selected_mic_id: Option<&str>,
    ) -> Result<Vec<MicrophoneInfo>, CommandError> {
        Ok(device_candidates(selected_mic_id)?
            .into_iter()
            .map(|candidate| candidate.info)
            .collect())
    }

    fn start(
        &mut self,
        core: &Core,
        settings: &AppSettings,
        request: StartRecordingRequest,
        is_test_clip: bool,
        allow_auto_stop: bool,
        how: Start,
    ) -> Result<StartOutcome, CommandError> {
        if let Some(active) = &self.active {
            return Ok(StartOutcome {
                info: active.info.clone(),
                started: false,
            });
        }

        fs::create_dir_all(&self.temp_dir).map_err(|error| {
            CommandError::new(
                "recording_failed",
                format!("Could not create audio temp directory. {}", error),
            )
        })?;

        let selected_mic_id = request
            .microphone_id
            .as_deref()
            .or(settings.selected_mic_id.as_deref());
        #[cfg(test)]
        let input = match (&self.test_room, &self.test_clip) {
            (Some(room), _) => OpenedInput::in_room(room.clone()),
            (None, Some(path)) => OpenedInput::from_clip(crate::test_audio::Clip::load(path)?)?,
            (None, None) => open_input(selected_mic_id)?,
        };
        #[cfg(not(test))]
        let input = open_input(selected_mic_id)?;
        // Before anything starts (no capture, no start cue): a microphone
        // Windows mutes or blocks would only record silence.
        if let Some(off) = input.mic_off() {
            return Err(off.error());
        }
        let microphone_fallback = input.fallback;
        if microphone_fallback {
            self.note_fallback(selected_mic_id);
        } else {
            self.fallback_logged = None;
        }
        // A microphone known to answer at once is watched from its first
        // moments: the start cue waits for its first sound, and nothing but
        // zeros until then ends the recording (`mic_check::LiveWatch`).
        let mic_memory = core.backend().mic_memory().clone();
        let watched = input.live_check && mic_memory.watches(&input.info.id);
        let start_cue_played = Arc::new(AtomicBool::new(!watched));
        let began = Moment::now();
        let live = LiveSetup {
            watched,
            memory: input.live_check.then_some(mic_memory),
            device_id: input.info.id.clone(),
            start_cue_played: start_cue_played.clone(),
            requested: how.requested,
            began,
            #[cfg(test)]
            no_audio: self.no_audio,
            #[cfg(not(test))]
            no_audio: mic_check::NoAudioLimits::default(),
            heard: how.heard.clone(),
        };
        let source_sample_rate = input.sample_rate;
        let source_channels = input.channels;
        // A test clip's WAV is never taken for an untranscribed recording
        // (`recording_file::keep_interrupted_recordings`).
        let session_id = if is_test_clip {
            format!(
                "{}{}",
                crate::recording_file::TEST_CLIP_PREFIX,
                Uuid::new_v4()
            )
        } else {
            Uuid::new_v4().to_string()
        };
        let started_at = began.clock;
        let limits = StopLimits::for_recording(
            settings,
            request.max_duration_ms,
            is_test_clip,
            allow_auto_stop,
        );
        let max_duration_ms = limits.ceiling_ms;
        let info = RecordingSessionInfo {
            session_id: session_id.clone(),
            microphone_id: input.info.id.clone(),
            microphone_name: input.info.name.clone(),
            sample_rate: source_sample_rate,
            channels: source_channels,
            started_at,
            max_duration_ms,
            is_test_clip,
            is_note: request.is_note && !is_test_clip,
            is_transform: request.is_transform && !is_test_clip,
            microphone_fallback,
        };
        let (chunk_tx, chunk_rx) = unbounded::<AudioChunk>();
        let (control_tx, control_rx) = unbounded::<WorkerControl>();
        let core_for_worker = core.clone();
        let temp_dir = self.temp_dir.clone();
        let min_recording_ms = settings.min_recording_ms as u64;
        let silence_trim_enabled = settings.silence_trim_enabled;
        // Incremental transcription applies to dictation recordings only —
        // never test clips — and only when the setting is enabled. When the
        // coordinator cannot start this is None and behavior is unchanged.
        let incremental = if !is_test_clip && settings.incremental_transcription_enabled {
            // Pause-based cutting can be turned off (then segments end only at
            // the length cap); the cap is clamped to a Whisper-safe range by
            // settings validation.
            let segment_pause_ms = settings
                .segment_pause_enabled
                .then_some(settings.segment_pause_ms as u64);
            let segment_max_ms = settings.segment_max_ms as u64;
            crate::incremental::start_session(
                core,
                &session_id,
                self.temp_dir.clone(),
                source_sample_rate,
                segment_pause_ms,
                segment_max_ms,
            )
        } else {
            None
        };
        let worker_info = info.clone();
        let stop_clock = StopClock::default();
        let worker_stop_clock = stop_clock.clone();
        let worker = thread::spawn(move || {
            recording_worker(
                core_for_worker,
                worker_info,
                chunk_rx,
                control_rx,
                temp_dir,
                source_sample_rate,
                min_recording_ms,
                silence_trim_enabled,
                limits,
                incremental,
                live,
                worker_stop_clock,
            )
        });

        let stream = CaptureStream::start(
            input.source,
            chunk_tx,
            StreamEnd {
                heard: how.heard.clone(),
                worker: core.dictation_worker().clone(),
                session_id: session_id.clone(),
            },
        )?;

        let session = RecordingSession {
            info: info.clone(),
            stream: Some(stream),
            control_tx,
            worker,
            start_cue_played,
            heard: how.heard,
            stop_clock,
            stopped_early: None,
        };
        self.active = Some(session);
        if !is_test_clip {
            core.backend()
                .reports()
                .began(&info.session_id, info.started_at);
        }

        log::info!(
            "Recording started: session {} ({} Hz, test clip: {}, watched for a mute switch: {}, limits: {:?})",
            info.session_id,
            info.sample_rate,
            is_test_clip,
            watched,
            limits
        );
        if watched {
            log::info!("{START_CUE_HELD_LOG} for session {}", info.session_id);
        }
        if how.next {
            if !watched {
                crate::sounds::play(core.backend(), crate::sounds::Cue::Start);
            }
        } else {
            emit_recording_started(Parts::of(core), &info, !watched);
        }
        Ok(StartOutcome {
            info,
            started: true,
        })
    }

    /// Takes the recording out to be stopped: the active one, or only
    /// `session_id` when given. `None` when there is nothing to stop.
    fn take_for_stop(&mut self, session_id: Option<&str>) -> Option<RecordingSession> {
        self.active
            .take_if(|session| session_id.is_none_or(|id| session.info.session_id == id))
    }

    pub(crate) fn active_session_id(&self) -> Option<&str> {
        self.active
            .as_ref()
            .map(|session| session.info.session_id.as_str())
    }

    /// The active recording, when it is `session_id`.
    fn active(&mut self, session_id: &str) -> Option<&mut RecordingSession> {
        self.active
            .as_mut()
            .filter(|session| session.info.session_id == session_id)
    }

    fn stopped_early(&self) -> Option<StoppedEarly> {
        self.active.as_ref()?.stopped_early
    }
}

/// Stops the active recording, or only `session_id` when given. `None` when
/// there is nothing to stop: never an earlier recording's result, which a
/// late stop would otherwise transcribe a second time (or a stop during
/// another recording's finish would take for its own). The session is
/// taken out of the audio service under
/// its lock, and the lock is let go before the grace, the writer's finish
/// and the join: a slow disk at the stop (up to `FINISH_CAP`) never holds
/// up the device list, a test clip's audio, the shutdown or anything else
/// that takes the lock. A start meanwhile finds no active recording, and
/// records beside the rest of the stop's job (`next_dictation`).
fn stop_audio(
    state: &BackendState,
    reason: StopReason,
    session_id: Option<&str>,
) -> Result<Option<RecordingResult>, CommandError> {
    // Taken out under the lock, which goes at the end of this statement.
    let Some(session) = state.audio()?.take_for_stop(session_id) else {
        return Ok(None);
    };
    let session_id = session.info.session_id.clone();
    let finished = finish_session(session, reason, state.next_dictation());
    report_ended(state, &session_id, &finished);
    let mut result = finished?;
    // Q and A may have made it something else while it recorded.
    if let Some(is_note) = state.send_voice().is_note(&result.session_id) {
        result.is_note = is_note;
    }
    Ok(Some(result))
}

/// Tells all-day listening how a recording ended. Every one that began comes
/// by here, also those no event is sent for.
fn report_ended(
    state: &BackendState,
    session_id: &str,
    finished: &Result<RecordingResult, CommandError>,
) {
    use RecordingResultStatus::{Completed, TimedOut};

    let reports = state.reports();
    let ended = finished
        .as_ref()
        .map_or_else(|_| Utc::now(), |r| r.stopped_at);
    reports.ended(session_id, ended);
    // The others are transcribed, which says what became of them.
    if !matches!(finished, Ok(result) if matches!(result.status, Completed | TimedOut)) {
        reports.gone(session_id);
    }
}

/// Ends a recording taken out of the audio service: the grace for the
/// last word, the stream, then the worker's (and its writer's) finish.
fn finish_session(
    mut session: RecordingSession,
    reason: StopReason,
    next: &NextDictation,
) -> Result<RecordingResult, CommandError> {
    #[cfg(test)]
    let watched = next.clock().map(|clock| clock.watch("stop"));
    // Completed means the user chose to stop (toggle press / hold
    // release): keep capturing briefly so the tail of the final word is
    // not cut off at the keypress. Cancel and timeout tear down at once,
    // and test clips must stay exactly as long as requested. The next
    // dictation, once it hears something, hears everything from there on.
    // Nothing to wait for when the microphone was closed already.
    if reason == StopReason::Completed && !session.info.is_test_clip && session.stream.is_some() {
        let stopped = session
            .stopped_early
            .map_or_else(|| next.now(), |early| early.at);
        next.grace(stopped, &session.heard);
    }
    // From here the recording's writer has `FINISH_LIMIT` in all, even
    // for a buffer the worker is still waiting to queue.
    session.stop_clock.start();
    drop(session.stream.take());
    #[cfg(test)]
    drop(watched);
    let _ = session.control_tx.send(WorkerControl::Stop(reason));
    let mut result = finished_recording(session.worker.join())?;
    // One stopped early played its stop cue then.
    result.start_cue_played =
        session.start_cue_played.load(Ordering::SeqCst) && session.stopped_early.is_none();
    Ok(result)
}

/// Starts the recording of a dictation while the one before it is still
/// being finished (`next_dictation`), once that one's recording was taken
/// out of the audio service. Returns its session.
pub(crate) fn start_next_recording(
    core: &Core,
    request: StartRecordingRequest,
    allow_auto_stop: bool,
    requested: Instant,
    heard: &Heard,
) -> Result<String, CommandError> {
    /// The stop takes its recording out at once; this only covers a press
    /// in the same moment.
    const TAKEN_WITHIN: Duration = Duration::from_secs(1);
    let state = core.backend();
    let settings = state.db()?.get_settings()?;
    let how = Start {
        requested: Some(requested),
        next: true,
        heard: heard.clone(),
    };
    let deadline = Instant::now() + TAKEN_WITHIN;
    loop {
        let started = state.audio()?.start(
            core,
            &settings,
            request.clone(),
            false,
            allow_auto_stop,
            how.clone(),
        );
        let outcome = announce_mic_off(Parts::of(core), started)?;
        if outcome.started {
            crate::session_model::global().pin(
                &outcome.info.session_id,
                settings.selected_model_id.as_deref(),
            );
            return Ok(outcome.info.session_id);
        }
        if Instant::now() >= deadline {
            return Err(CommandError::new(
                "recording_unavailable",
                "The last recording has not ended yet. Try again.",
            ));
        }
        thread::sleep(Duration::from_millis(5));
    }
}

/// The next dictation was stopped at `at` while it waits: pins the app in
/// front as where its text goes, and plays the stop cue.
pub(crate) fn stop_next_recording(core: &Core, session_id: &str, at: Instant) {
    let state = core.backend();
    let early = StoppedEarly {
        at,
        target: state.paste_target_at_stop(),
    };
    let Ok(mut audio) = state.audio() else {
        return;
    };
    let Some(session) = audio.active(session_id) else {
        return;
    };
    session.stopped_early = Some(early);
    let cue = session.start_cue_played.load(Ordering::SeqCst);
    drop(audio);
    if cue {
        crate::sounds::play(state, crate::sounds::Cue::Stop);
    }
}

/// Closes the microphone of the next dictation, which was stopped while it
/// waits. Its worker keeps the recording until the stop's job asks for it.
pub(crate) fn end_next_capture(core: &Core, session_id: &str) {
    let stream = core
        .backend()
        .audio()
        .ok()
        .and_then(|mut audio| audio.active(session_id)?.stream.take());
    // Outside the lock: it waits for the capture thread.
    drop(stream);
}

/// Discards the next dictation while it waits. The app state is still the
/// dictation's before it, so it stays as it is.
pub(crate) fn cancel_next_recording(core: &Core, session_id: &str) {
    let state = core.backend();
    match stop_audio(state, StopReason::Cancelled, Some(session_id)) {
        Ok(Some(result)) => {
            log::info!(
                "Recording cancelled: session {session_id} after {} ms, before its turn",
                result.duration_ms
            );
            if result.start_cue_played {
                crate::sounds::play(state, crate::sounds::Cue::Stop);
            }
        }
        Ok(None) => {}
        Err(error) => log::warn!("Could not discard session {session_id}: {}", error.message),
    }
    state.incremental().discard(session_id);
}

/// Tells the windows about the recording that waited, now that it is the
/// current dictation. Its start cue played when it began.
pub(crate) fn announce_next_recording(core: &Core) -> Result<(), CommandError> {
    let info = core
        .backend()
        .audio()?
        .active
        .as_ref()
        .map(|session| session.info.clone())
        .ok_or_else(|| {
            CommandError::new("recording_not_active", "The next recording is not running.")
        })?;
    emit_recording_started(Parts::of(core), &info, false);
    Ok(())
}

/// The input devices, with the one chosen in Settings marked.
pub fn list_microphones(core: &Core) -> Result<Vec<MicrophoneInfo>, CommandError> {
    let state = core.backend();
    let settings = state.db()?.get_settings()?;
    let microphones = state
        .audio()?
        .list_microphones(settings.selected_mic_id.as_deref())?;
    Ok(microphones)
}

/// `allow_auto_stop` marks the recording as eligible for silence auto-stop
/// (toggle hotkey / tray menu / UI Start). Hold-to-talk passes false.
pub fn start_recording(
    core: &Core,
    request: Option<StartRecordingRequest>,
    allow_auto_stop: bool,
) -> Result<RecordingSessionInfo, CommandError> {
    start_requested_recording(core, request, allow_auto_stop, None)
}

/// [`start_recording`], asked for at `requested` (the key press).
pub(crate) fn start_requested_recording(
    core: &Core,
    request: Option<StartRecordingRequest>,
    allow_auto_stop: bool,
    requested: Option<Instant>,
) -> Result<RecordingSessionInfo, CommandError> {
    let how = Start {
        requested,
        ..Start::default()
    };
    let parts = Parts::of(core);
    let state = core.backend();
    let settings = state.db()?.get_settings()?;
    let snapshot = state.app_state()?.snapshot();

    if matches!(
        snapshot.status,
        AppStatus::Idle | AppStatus::Ready | AppStatus::Error
    ) {
        if snapshot.status == AppStatus::Error {
            let snapshot = state.transition_app_state(AppEvent::ResetError)?;
            parts.publish(&snapshot);
        }
        refuse_without_model(core)?;

        let started = state.audio()?.start(
            core,
            &settings,
            request.unwrap_or_default(),
            false,
            allow_auto_stop,
            how,
        );
        let outcome = announce_mic_off(parts, started)?;

        if outcome.started {
            // This dictation keeps the model it starts with, even if another
            // model is chosen while it runs (applies from the next one).
            crate::session_model::global().pin(
                &outcome.info.session_id,
                settings.selected_model_id.as_deref(),
            );
            // Where the text goes is decided at the stop
            // (`stop_recording_with_reason`): the user may start in one app
            // and stop in another. Nothing from an earlier dictation carries
            // over. (Which app the user is in is followed from the engine's
            // start: `Core::new`.)
            state.set_paste_target(None);
            let snapshot = state.transition_app_state(AppEvent::StartRecording)?;
            parts.publish(&snapshot);
            // Load the speech model while the person speaks, if it isn't
            // loaded already ("Keep the speech model loaded" off, or a crash).
            core.warm_transcriber().prewarm();
        }

        Ok(outcome.info)
    } else if snapshot.status == AppStatus::Recording {
        // Normally reports the active session. If that session ended in the
        // meantime this is a real start, so an off microphone is announced
        // here too.
        let started = state.audio()?.start(
            core,
            &settings,
            request.unwrap_or_default(),
            false,
            allow_auto_stop,
            how,
        );
        Ok(announce_mic_off(parts, started)?.info)
    } else {
        Err(CommandError::new(
            "recording_unavailable",
            format!("Cannot start recording while app is {:?}.", snapshot.status),
        ))
    }
}

/// Before anything is recorded: a dictation whose speech model is surely not
/// there is refused, as one with no microphone is, and the user told why
/// (the error cue and a notification; the caller's report adds the notice in
/// the app). It could only end as a failed recording. Never asked of a
/// recording already made.
pub(crate) fn refuse_without_model(core: &Core) -> Result<(), CommandError> {
    let Some(error) = crate::model_manager::dictation_blocker(core) else {
        return Ok(());
    };
    log::warn!("Not recording ({}): {}", error.code, error.message);
    let state = core.backend();
    crate::sounds::play(state, crate::sounds::Cue::Error);
    if state
        .mic_off_notifications()
        .should_notify(&error.code, Instant::now())
    {
        if let Err(failed) = core.host().notify("Scribe didn't record", &error.message) {
            log::warn!("Could not show why Scribe didn't record: {failed}");
        }
    }
    Err(error)
}

/// Stops the active recording the way a toggle press does.
pub fn stop_recording(core: &Core) -> Result<RecordingResult, CommandError> {
    stop_recording_with_reason(Parts::of(core), StopReason::Completed, None)
}

/// Drops the active recording without transcribing it.
pub fn cancel_recording(core: &Core) -> Result<(), CommandError> {
    cancel_recording_on(Parts::of(core), Closing::No)
}

/// Scribe is closing while recording (`Core::shutdown`): the recording is
/// discarded as a cancel discards it, quietly. No stop cue, and no event
/// for a window that is closing; the shutdown then publishes Idle itself.
pub(crate) fn discard_recording_at_exit(core: &Core) -> Result<(), CommandError> {
    cancel_recording_on(Parts::of(core), Closing::Yes)
}

/// Whether a cancel happens because Scribe is closing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Closing {
    No,
    Yes,
}

fn cancel_recording_on(parts: Parts, closing: Closing) -> Result<(), CommandError> {
    let state = parts.backend;
    // Closing with a dictation that was said and stopped, but never got its
    // turn: its recording is finished and stays with its marker, so the next
    // start keeps it with the failed recordings.
    if closing == Closing::Yes && state.audio()?.stopped_early().is_some() {
        if let Some(result) = stop_audio(state, StopReason::Completed, None)? {
            log::info!(
                "Session {} was not transcribed yet; its recording is kept for the next start",
                result.session_id
            );
            state.incremental().discard(&result.session_id);
        }
        return Ok(());
    }
    let stopping = state.audio()?.active_session_id().map(str::to_owned);
    let stopped = stop_audio(state, StopReason::Cancelled, None);
    let result = match stopped {
        Ok(result) => result,
        Err(error) => {
            if let Some(session_id) = &stopping {
                state.incremental().discard(session_id);
            }
            return Err(error);
        }
    };

    if let Some(result) = result {
        log::info!(
            "Recording cancelled: session {} after {} ms",
            result.session_id,
            result.duration_ms
        );
        // No transcription will follow: drop any incremental session, and give
        // a transform recording's captured selection back to the clipboard.
        state.incremental().discard(&result.session_id);
        if result.is_transform {
            state.discard_pending_transform();
        }
        if closing == Closing::No {
            emit_recording_stopped(parts, &result);
        }
    }

    let snapshot = state.app_state()?.snapshot();
    if snapshot.status == AppStatus::Recording {
        let snapshot = state.transition_app_state(AppEvent::CancelRecording)?;
        if closing == Closing::No {
            parts.publish(&snapshot);
        }
    }

    Ok(())
}

/// Records a test clip of a fixed length.
pub fn record_test_clip(
    core: &Core,
    duration_ms: Option<u64>,
) -> Result<RecordingResult, CommandError> {
    let state = core.backend();
    // Only while no dictation is under way: a dictation's stop gives the
    // audio service back before its recording is finished and transcribed,
    // and a test clip then would record beside it. Error counts as idle, as
    // for a dictation's start: testing the microphone after a failed
    // dictation is when it is wanted most.
    let status = state.app_state()?.snapshot().status;
    if !matches!(
        status,
        AppStatus::Idle | AppStatus::Ready | AppStatus::Error
    ) {
        return Err(CommandError::new(
            "recording_unavailable",
            format!("Cannot record a test clip while app is {status:?}."),
        ));
    }
    let settings = state.db()?.get_settings()?;
    let duration_ms = duration_ms.unwrap_or(DEFAULT_TEST_CLIP_MS).clamp(
        settings.min_recording_ms as u64,
        settings.max_recording_ms as u64,
    );
    let request = StartRecordingRequest {
        microphone_id: None,
        max_duration_ms: Some(duration_ms.saturating_add(1_000)),
        is_note: false,
        is_transform: false,
    };
    // Test clips are never silence auto-stopped: they run for a fixed
    // duration and must capture whatever the mic hears.
    let started = state
        .audio()?
        .start(core, &settings, request, true, false, Start::default());
    let outcome = announce_mic_off(Parts::of(core), started)?;

    if !outcome.started {
        return Err(CommandError::new(
            "recording_already_active",
            "A recording is already active. Stop or cancel it before recording a test clip.",
        ));
    }

    thread::sleep(Duration::from_millis(duration_ms));
    let result = stop_audio(state, StopReason::Completed, Some(&outcome.info.session_id))?
        .ok_or_else(|| {
            CommandError::new("recording_failed", "Test recording ended unexpectedly.")
        })?;

    if let Some(wav_path) = result.wav_path.as_deref() {
        state.audio()?.set_last_test_clip(PathBuf::from(wav_path));
    }

    emit_recording_stopped(Parts::of(core), &result);
    Ok(result)
}

/// Passes a start's result through, first telling the user when it failed
/// because the microphone is off (muted, blocked or missing): the error cue,
/// a notification and `scribe:microphone-off`. Called once the audio lock is
/// released.
fn announce_mic_off<T>(parts: Parts, started: Result<T, CommandError>) -> Result<T, CommandError> {
    if let Err(error) = &started {
        if let Some(off) = MicOff::from_code(&error.code) {
            mic_check::announce(parts, off);
        }
    }
    started
}

/// The result of a stopped session's worker. When the worker failed (it
/// panicked, or the WAV could not be written), no recording-stopped event
/// and no stop cue follow, as before; the sound player is told the
/// recording is over so it stops holding the output open for it.
fn finished_recording(
    joined: thread::Result<Result<RecordingResult, CommandError>>,
) -> Result<RecordingResult, CommandError> {
    let result = joined
        .map_err(|_| CommandError::new("recording_failed", "Audio worker thread panicked."))
        .and_then(|result| result);
    if result.is_err() {
        crate::sounds::recording_ended();
    }
    result
}

/// Tells the UI a recording started and plays the start cue. Called once
/// capture is already running; the cue is only queued (it plays on its own
/// thread), so it never delays the recording. For a watched microphone
/// (`play_cue` false) the cue waits for its first sound instead
/// ([`act_on_live_signal`]), so a muted one plays only the error cue.
fn emit_recording_started(parts: Parts, info: &RecordingSessionInfo, play_cue: bool) {
    parts.host.emit(CoreEvent::RecordingStarted(info.clone()));
    if play_cue {
        crate::sounds::play(parts.backend, crate::sounds::Cue::Start);
    }
}

/// Tells the UI a recording ended and plays the stop cue. Every way a
/// recording ends (stop, cancel, too short, timeout, test clip) goes through
/// here, matching where the stop sound always played.
fn emit_recording_stopped(parts: Parts, result: &RecordingResult) {
    emit_recording_ended(parts, result, true);
}

/// Tells the UI a recording ended because the microphone went away or sent
/// only zeros from the start: no stop cue, since the error cue
/// ([`mic_check::announce`]) follows and one event gets one sound.
fn emit_recording_lost(parts: Parts, result: &RecordingResult) {
    emit_recording_ended(parts, result, false);
}

fn emit_recording_ended(parts: Parts, result: &RecordingResult, play_cue: bool) {
    #[cfg(test)]
    if let Some(room) = parts.backend.audio().unwrap().test_room.clone() {
        room.save(result.wav_path.as_deref());
    }
    parts.host.emit(CoreEvent::RecordingStopped(result.clone()));
    // A recording stopped before its held start cue played gets no stop cue
    // either: the cues come in pairs.
    if play_cue && result.start_cue_played {
        crate::sounds::play(parts.backend, crate::sounds::Cue::Stop);
    }
}

/// Returns the most recent test clip WAV as a base64 string for in-app
/// playback. Errors with code "no_test_clip" when no clip is available.
pub fn get_test_clip_audio(core: &Core) -> Result<String, CommandError> {
    test_clip_audio(core.backend())
}

fn test_clip_audio(state: &BackendState) -> Result<String, CommandError> {
    use base64::{engine::general_purpose::STANDARD, Engine as _};

    let path = state
        .audio()?
        .last_test_clip_path()
        .ok_or_else(no_test_clip)?;
    let bytes = fs::read(&path).map_err(|_| no_test_clip())?;
    Ok(STANDARD.encode(bytes))
}

fn no_test_clip() -> CommandError {
    CommandError::new(
        "no_test_clip",
        "No test clip is available yet. Record a test clip first.",
    )
}

/// Stops and transcribes a recording that ended on its own: the safety
/// ceiling, or the silence rule past the long-recording point (see
/// [`StopPolicy`]). Runs on the dictation worker; a no-op when `session_id` is
/// no longer the active recording (the user stopped it while this was
/// queued), so the transcript is never lost or duplicated.
pub(crate) fn finish_timed_out_recording(
    core: &Core,
    session_id: &str,
) -> Result<(), CommandError> {
    let Some(result) = stop_timed_out_recording(Parts::of(core), session_id)? else {
        return Ok(());
    };

    // Stopping moved the state machine into Transcribing: a timed-out
    // recording must be transcribed exactly like a manual stop, or the app
    // stays stuck on Transcribing forever.
    if result.status == RecordingResultStatus::TooShort {
        crate::dictation::emit_dictation_empty(Parts::of(core));
    } else {
        crate::dictation::transcribe_recording(core, result)?;
    }
    Ok(())
}

/// The stop half of [`finish_timed_out_recording`]: `None` (and nothing
/// sent) when `session_id` is no longer the active recording.
fn stop_timed_out_recording(
    parts: Parts,
    session_id: &str,
) -> Result<Option<RecordingResult>, CommandError> {
    let still_active = parts
        .backend
        .audio()?
        .active_session_id()
        .is_some_and(|active| active == session_id);
    if !still_active {
        return Ok(None);
    }

    let result = stop_recording_with_reason(parts, StopReason::Timeout, Some(session_id))?;
    parts.host.emit(CoreEvent::RecordingTimeout(result.clone()));
    Ok(Some(result))
}

/// A watched microphone sent only zeros in its first moments
/// (`mic_check::LiveWatch`). Runs on the dictation worker; a no-op when
/// `session_id` is no longer recording.
pub(crate) fn finish_silent_recording(core: &Core, session_id: &str) -> Result<(), CommandError> {
    let parts = Parts::of(core);
    let state = parts.backend;
    if !is_active_session(parts, session_id)? {
        return Ok(());
    }
    // Nothing but zeros so far: nothing to keep. Ends like a discard, with
    // the error cue in place of the stop cue.
    let Some(result) = stop_audio(state, StopReason::Cancelled, Some(session_id))? else {
        return Ok(());
    };
    log::info!(
        "Recording ended: session {} sent only zeros ({} ms); nothing to transcribe",
        result.session_id,
        result.duration_ms
    );
    state.incremental().discard(&result.session_id);
    if result.is_transform {
        state.discard_pending_transform();
    }
    emit_recording_lost(parts, &result);
    if state.app_state()?.snapshot().status == AppStatus::Recording {
        let snapshot = state.transition_app_state(AppEvent::CancelRecording)?;
        parts.publish(&snapshot);
    }
    mic_check::announce(parts, MicOff::Silent);
    Ok(())
}

fn is_active_session(parts: Parts, session_id: &str) -> Result<bool, CommandError> {
    Ok(parts
        .backend
        .audio()?
        .active_session_id()
        .is_some_and(|active| active == session_id))
}

/// Ends a recording whose microphone went away mid-recording: its capture
/// stream errored (unplugged, disabled) or stopped delivering audio. At once,
/// with the error cue and notification in place of the stop cue. What was
/// captured before is kept: when it holds speech it is transcribed and saved
/// to History, not pasted (the user is told so; they may have moved on, and
/// a cut-off sentence is not what they meant to type); when it doesn't,
/// nothing is saved. Runs on the dictation worker; a no-op when the session
/// already ended (the user stopped first, or a duplicate error callback
/// slipped past the guard).
pub(crate) fn finish_disconnected_recording(
    core: &Core,
    session_id: &str,
) -> Result<(), CommandError> {
    let parts = Parts::of(core);
    if !is_active_session(parts, session_id)? {
        log::info!(
            "The microphone of session {session_id} went away, but it was no longer recording"
        );
        return Ok(());
    }
    let result = match stop_recording_with_reason(parts, StopReason::Disconnected, Some(session_id))
    {
        Ok(result) => result,
        Err(error) => {
            log::info!(
                "The microphone of session {} went away, but it was no longer the active recording: {}",
                session_id,
                error.message
            );
            return Ok(());
        }
    };
    mic_check::announce(parts, MicOff::Lost);

    // Stopping moved the state machine into Transcribing (valid audio) or Idle
    // (too short, already said why). Finish the same way the manual-stop /
    // timeout paths do, or the app stays stuck in Transcribing forever.
    if result.status != RecordingResultStatus::TooShort {
        crate::dictation::transcribe_recording(core, result)?;
    }
    Ok(())
}

fn stop_recording_with_reason(
    parts: Parts,
    reason: StopReason,
    session_id: Option<&str>,
) -> Result<RecordingResult, CommandError> {
    let state = parts.backend;
    // The app the user is in at the stop is where the text goes: read now,
    // before the last word's grace and the final transcription, so switching
    // apps after the stop skips the paste (`output::paste_block_reason`).
    // Every stop comes through here: the toggle key, a hold-to-talk release,
    // the pill, the tray, the dashboard and a second launch (all as
    // `DictationCommand::Stop`), and the stops Scribe makes itself (silence,
    // the length limit), which take the app in front at that moment.
    // It is read when the dictation worker runs the stop, not at the key
    // press itself; that is the same moment, because the worker has nothing
    // else to do while a recording runs (start, stop and output run on it one
    // at a time, which is also what keeps the engine's one target slot safe).
    // A dictation stopped while the one before it was still being finished
    // chose at its press (`next_dictation`).
    let early = state.audio()?.stopped_early();
    let paste_target = match early {
        Some(early) => early.target,
        None => state.paste_target_at_stop(),
    };
    let should_transition = state.app_state()?.snapshot().status == AppStatus::Recording;

    if should_transition {
        // Three callers can stop a session — a manual/auto stop, the
        // recording ceiling, and the mic-disconnect handler — and the
        // state lock is released between the snapshot read above and here. If a
        // racing stopper already advanced the FSM past Recording, StopRecording
        // is no longer a legal edge; treat that as a benign no-op instead of
        // propagating an "invalid state transition" error, which the timeout
        // path would otherwise surface to the user as a confusing toast. The
        // stopper that actually takes the session still drives the rest.
        match state.transition_app_state(AppEvent::StopRecording) {
            Ok(snapshot) => parts.publish(&snapshot),
            Err(error) => log::debug!(
                "StopRecording transition skipped; another stopper already advanced the state: {}",
                error.message
            ),
        }
    }

    // The session this stop ends, for its incremental session if the stop
    // fails.
    let stopping = match session_id {
        Some(session_id) => Some(session_id.to_owned()),
        None => state.audio()?.active_session_id().map(str::to_owned),
    };
    let no_active_session =
        || CommandError::new("recording_not_active", "No active recording session.");
    let stop_result = stop_audio(state, reason, session_id)
        .and_then(|result| result.ok_or_else(no_active_session));
    let result = match stop_result {
        Ok(result) => result,
        Err(error) => {
            // No transcription will follow (the file could not be finished):
            // nothing will collect the incremental session either.
            if let Some(session_id) = &stopping {
                state.incremental().discard(session_id);
            }
            // The recording is gone either way: never strand the state
            // machine in Stopping (where the toggle hotkey would be a
            // no-op). Land back on Idle and surface the error to the caller.
            if state.app_state()?.snapshot().status == AppStatus::Stopping {
                let snapshot = state.transition_app_state(AppEvent::StopFailed)?;
                parts.publish(&snapshot);
            }
            return Err(error);
        }
    };

    // No window could be read at the press (Alt+Tab in the middle of a
    // switch): read again now, after the last word's grace. Still none, and
    // the text is not pasted anywhere (`StopTarget::Unknown`).
    let paste_target = match paste_target {
        StopTarget::Unknown if early.is_none() => state.paste_target_at_stop(),
        known => known,
    };
    // Only the stop that ended the session pins its target.
    state.set_paste_target(Some(paste_target));
    log::info!(
        "Recording stopped: session {} ({:?}, {:?}, {} ms); pastes into {}",
        result.session_id,
        reason,
        result.status,
        result.duration_ms,
        describe_paste_target(paste_target)
    );
    if !matches!(
        result.status,
        RecordingResultStatus::Completed | RecordingResultStatus::TimedOut
    ) {
        // No transcription will follow: drop any incremental session, and give
        // a transform recording's captured selection back to the clipboard.
        state.incremental().discard(&result.session_id);
        if result.is_transform {
            state.discard_pending_transform();
        }
    }
    if reason == StopReason::Disconnected || state.next_dictation().waits() {
        // The next dictation's start cue already played: a stop cue after
        // it would sound as if that one had ended.
        emit_recording_lost(parts, &result);
    } else {
        emit_recording_stopped(parts, &result);
    }

    let snapshot = state.app_state()?.snapshot();
    if snapshot.status == AppStatus::Stopping {
        let event = if result.status == RecordingResultStatus::TooShort {
            AppEvent::AudioTooShort
        } else {
            AppEvent::ValidAudio
        };
        let snapshot = state.transition_app_state(event)?;
        parts.publish(&snapshot);
    }

    Ok(result)
}

/// The stop's paste target for the log: a window and process number, never
/// a title.
fn describe_paste_target(target: StopTarget) -> String {
    match target {
        StopTarget::App(target) => format!(
            "window {:#x} of process {}",
            target.window, target.process_id
        ),
        StopTarget::NotAnApp => "nothing (the desktop or the taskbar was in front)".to_string(),
        StopTarget::Unknown => "nothing (no window could be read)".to_string(),
        StopTarget::Untracked => {
            "whatever app is in front (this system can't tell windows apart)".to_string()
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn recording_worker(
    core: Core,
    info: RecordingSessionInfo,
    chunk_rx: Receiver<AudioChunk>,
    control_rx: Receiver<WorkerControl>,
    temp_dir: PathBuf,
    source_sample_rate: u32,
    min_recording_ms: u64,
    silence_trim_enabled: bool,
    limits: StopLimits,
    mut incremental: Option<crate::incremental::WorkerLink>,
    live: LiveSetup,
    stop_clock: StopClock,
) -> Result<RecordingResult, CommandError> {
    // The audio goes to the recording's file as it comes, never kept whole
    // in memory (`recording_file`).
    let mut audio = CapturedAudio::new(RecordingWriter::start(
        &temp_dir,
        &core.backend().dirs().data_dir,
        &info.session_id,
        source_sample_rate,
        silence_trim_enabled,
        !info.is_test_clip,
        stop_clock,
    ));
    let mut last_level_emit = Instant::now()
        .checked_sub(LEVEL_EVENT_INTERVAL)
        .unwrap_or_else(Instant::now);
    let mut stop_policy = StopPolicy::new(limits, source_sample_rate);
    let mut watch = mic_check::LiveWatch::new(live.watched, source_sample_rate);
    let mut stall_reported = false;
    let mut last_audio = Moment::now();
    let mut got_audio = false;
    let mut first_sound = FirstSound::new(live.requested);
    // The ceiling by the clock, for a stream that stops delivering (or
    // delivers less than it should) without reporting an error;
    // [`StopPolicy`] stops at it by counting captured audio. Kept by this
    // thread's own timed wait: no thread of its own per recording.
    let ceiling_at = Instant::now().checked_add(Duration::from_millis(limits.ceiling_ms));
    // Before the wait for the reason: a next dictation is asked for its
    // recording only once the one before it is done.
    let mut closed = None;
    let stop_reason = loop {
        if ceiling_at.is_some_and(|at| Instant::now() >= at) && stop_policy.fire() {
            act_on_stop_signal(&core, &info.session_id, StopSignal::Ceiling, limits);
        }
        // The no-audio limit: short once the stream has delivered, longer
        // before its first buffer (`mic_check::NEVER_STARTED_AFTER`).
        let limit = if got_audio {
            live.no_audio.stalled_after
        } else {
            live.no_audio.never_started_after
        };
        // Once reported, only the stop (and the ceiling) is waited for.
        let now = Instant::now();
        let stalled_in = if stall_reported {
            Duration::from_secs(3_600)
        } else {
            (last_audio.steady + limit).saturating_duration_since(now)
        };
        let ceiling_in = match ceiling_at {
            Some(at) if !stop_policy.fired => at.saturating_duration_since(now),
            _ => Duration::from_secs(3_600),
        };
        let wait = stalled_in.min(ceiling_in);
        crossbeam_channel::select! {
            recv(control_rx) -> message => {
                match message {
                    Ok(WorkerControl::Stop(reason)) => break reason,
                    Err(_) => break StopReason::Completed,
                }
            }
            recv(chunk_rx) -> message => {
                match message {
                    Ok(chunk) => {
                        first_sound.observe(&chunk, &info);
                        live.heard.add(&chunk, source_sample_rate);
                        last_audio = Moment::now();
                        got_audio = true;
                        maybe_emit_level(core.host().as_ref(), &info.session_id, &chunk.samples, &mut last_level_emit);
                        let live_signal = watch.observe(&chunk.samples);
                        let stop_signal = stop_policy.observe(&chunk.samples);
                        // Zeros that end the recording (a short silence
                        // limit) are not also told as a mute.
                        let live_signal = live_signal.filter(|signal| {
                            *signal != mic_check::LiveSignal::WentSilent || !stop_policy.fired
                        });
                        if let Some(signal) = live_signal {
                            act_on_live_signal(&core, &info.session_id, signal, &live);
                        }
                        if let Some(signal) = stop_signal {
                            act_on_stop_signal(&core, &info.session_id, signal, limits);
                        }
                        if let Some(link) = incremental.as_mut() {
                            link.push_chunk(&chunk.samples);
                        }
                        if audio.push(chunk) {
                            // The file can't be written (disk full, file
                            // locked, the disk stopped answering): ended now,
                            // and the stop reports why.
                            log::error!(
                                "Session {}: the recording could not be saved to disk; stopping it",
                                info.session_id
                            );
                            stop_failed(&core, &info.session_id, &live.heard);
                        }
                    }
                    Err(_) => {
                        closed = Some(Moment::now());
                        break stop_reason_after_stream_end(&control_rx);
                    }
                }
            }
            // No audio and no error from the stream for this long: the
            // microphone is gone (a driver that hung, a Bluetooth link that
            // dropped without telling WASAPI). Ends like a disconnect.
            default(wait) => {
                if !stall_reported && last_audio.steady.elapsed() >= limit {
                    stall_reported = true;
                    log::error!(
                        "Audio stream sent nothing for {:?} ({}): session {} lost its microphone",
                        limit,
                        if got_audio { "after its first audio" } else { "since it started" },
                        info.session_id
                    );
                    core.dictation_worker().send(DictationCommand::FinishDisconnected {
                        session_id: info.session_id.clone(),
                    });
                }
            }
        }
    };

    while let Ok(chunk) = chunk_rx.try_recv() {
        last_audio = Moment::now();
        maybe_emit_level(
            core.host().as_ref(),
            &info.session_id,
            &chunk.samples,
            &mut last_level_emit,
        );
        watch.observe(&chunk.samples);
        if let Some(link) = incremental.as_mut() {
            link.push_chunk(&chunk.samples);
        }
        // Queued under the stop's limit, which the stop already started.
        audio.push(chunk);
    }
    // A lost microphone is noticed late, and a next dictation's stream stays
    // open until its turn: such a recording ended at its last audio.
    let ended = if stall_reported || live.heard.get().failed {
        last_audio
    } else {
        closed.unwrap_or_else(Moment::now)
    };
    if let Some(memory) = &live.memory {
        memory.learn(&live.device_id, watch.observation());
    }

    if let Some(link) = incremental.take() {
        let transcribable = stop_reason != StopReason::Cancelled
            && duration_ms(audio.samples, source_sample_rate) >= min_recording_ms
            && !audio.writer.failed();
        if transcribable {
            // Flush the tail phrase and let the coordinator assemble the
            // final text while the WAV is finished below.
            link.finish();
        } else {
            link.cancel();
            if audio.writer.failed() {
                // The stop fails, so no one collects the session.
                core.backend().incremental().discard(&info.session_id);
            }
        }
    }

    let mut result = finalize_recording(
        info,
        stop_reason,
        audio,
        source_sample_rate,
        min_recording_ms,
        ended.clock,
    )?;
    result.times = recording_times(live.began, ended);
    if result.times.is_none() {
        log::info!(
            "Session {}: the PC's clock does not agree with how long it ran, so it has no times",
            result.session_id
        );
    }
    Ok(result)
}

/// Logs how long the microphone took to deliver after the recording was
/// asked for: to its first sample, and, when it starts with exact zeros (a
/// Bluetooth headset switching profiles), to its first sound. Speech before
/// that is not in the recording.
struct FirstSound {
    requested: Option<Instant>,
    delivered: bool,
}

impl FirstSound {
    fn new(requested: Option<Instant>) -> Self {
        Self {
            requested,
            delivered: false,
        }
    }

    fn observe(&mut self, chunk: &AudioChunk, info: &RecordingSessionInfo) {
        let Some(requested) = self.requested else {
            return;
        };
        // The buffer arrives when its last sample was captured.
        let length = Duration::from_millis(duration_ms(chunk.samples.len(), info.sample_rate));
        let ms = chunk
            .captured
            .saturating_duration_since(requested)
            .saturating_sub(length)
            .as_millis();
        let silent = mic_check::is_digital_silence(&chunk.samples);
        if !self.delivered {
            self.delivered = true;
            log::info!(
                "Session {}: {ms} ms from the start request to the first audio{}",
                info.session_id,
                if silent { ", which is all zeros" } else { "" }
            );
        } else if !silent {
            log::info!(
                "Session {}: {ms} ms from the start request to the first sound",
                info.session_id
            );
        }
        if !silent {
            self.requested = None;
        }
    }
}

/// What the recording worker keeps of the audio: its length, whether it
/// was all digital silence so far, and the writer the samples go to.
struct CapturedAudio {
    samples: usize,
    digital_silence: mic_check::DigitalSilence,
    writer: RecordingWriter,
    /// The stop for a failed write was asked for.
    reported_failure: bool,
}

impl CapturedAudio {
    fn new(writer: RecordingWriter) -> Self {
        Self {
            samples: 0,
            digital_silence: mic_check::DigitalSilence::default(),
            writer,
            reported_failure: false,
        }
    }

    /// Counts and queues one buffer. True the first time the writer is
    /// found failed.
    fn push(&mut self, chunk: AudioChunk) -> bool {
        self.samples += chunk.samples.len();
        self.digital_silence.observe(&chunk.samples);
        self.writer.push(chunk.samples, chunk.captured);
        if self.writer.failed() && !self.reported_failure {
            self.reported_failure = true;
            return true;
        }
        false
    }
}

/// Why the recording ended, once the audio stream is gone. `stop` drops the
/// stream before it sends the reason, so the chunk channel closes first; the
/// reason (Cancelled, Timeout, Disconnected) still decides how the clip is
/// finalized. Waits for it, and counts a stop that never comes (the session
/// was dropped) as Completed.
fn stop_reason_after_stream_end(control_rx: &Receiver<WorkerControl>) -> StopReason {
    match control_rx.recv() {
        Ok(WorkerControl::Stop(reason)) => reason,
        Err(_) => StopReason::Completed,
    }
}

fn maybe_emit_level(
    host: &dyn Host,
    session_id: &str,
    samples: &[f32],
    last_level_emit: &mut Instant,
) {
    if samples.is_empty() || last_level_emit.elapsed() < LEVEL_EVENT_INTERVAL {
        return;
    }

    let peak = samples
        .iter()
        .fold(0.0_f32, |peak, sample| peak.max(sample.abs()));
    let rms = chunk_rms(samples);
    let event = AudioLevelEvent {
        session_id: session_id.to_string(),
        level: rms.clamp(0.0, 1.0),
        peak: peak.clamp(0.0, 1.0),
        rms: rms.clamp(0.0, 1.0),
    };
    host.emit(CoreEvent::AudioLevel(event));
    *last_level_emit = Instant::now();
}

/// How a recording's length and silence end it. Built once per session from
/// the settings and the kind of start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct StopLimits {
    /// Continuous silence that ends the recording (`silence_auto_stop_ms`),
    /// or `None` when silence auto-stop is off.
    silence_ms: Option<u64>,
    /// Whether the silence rule applies from the start (toggle-style starts:
    /// toggle hotkey, tray, UI Start). Hold-to-talk passes false: the user is
    /// still holding the key, so a pause must not cut them off.
    silence_from_start: bool,
    /// The long-recording point (`max_recording_ms`). It never cuts anyone
    /// off; past it the silence rule also covers hold-to-talk, and no longer
    /// needs speech first, so a stuck key or a forgotten open mic still ends.
    long_recording_ms: u64,
    /// Safety ceiling (`recording_ceiling_ms`): stops even mid-sentence.
    ceiling_ms: u64,
}

impl StopLimits {
    fn for_recording(
        settings: &AppSettings,
        request_max_ms: Option<u64>,
        is_test_clip: bool,
        allow_auto_stop: bool,
    ) -> Self {
        let min_ms = settings.min_recording_ms as u64;
        if is_test_clip {
            // Test clips run for a fixed length and must capture whatever the
            // mic hears: no silence rule, and the requested length is a hard
            // stop.
            let ceiling_ms = request_max_ms
                .unwrap_or(settings.recording_ceiling_ms as u64)
                .max(min_ms);
            return Self {
                silence_ms: None,
                silence_from_start: false,
                long_recording_ms: ceiling_ms,
                ceiling_ms,
            };
        }

        // A caller-chosen maximum is a hard stop, like the ceiling.
        let ceiling_ms = request_max_ms
            .unwrap_or(settings.recording_ceiling_ms as u64)
            .max(min_ms);
        Self {
            silence_ms: settings
                .silence_auto_stop_enabled
                .then_some(settings.silence_auto_stop_ms as u64),
            silence_from_start: allow_auto_stop,
            long_recording_ms: settings.max_recording_ms as u64,
            ceiling_ms,
        }
    }
}

/// Why [`StopPolicy`] wants the recording to end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StopSignal {
    /// The normal silence auto-stop of a toggle-style start: speech was heard,
    /// then `silence_ms` of silence. Stops exactly like a toggle press.
    Silence,
    /// Past the long-recording point, `silence_ms` of silence (any start, with
    /// or without speech). Stops through the timed-out salvage path.
    LongRecordingSilence,
    /// The safety ceiling. Stops through the timed-out salvage path, even
    /// mid-sentence.
    Ceiling,
}

/// Watches the captured audio and decides when a recording should end on its
/// own. A recording is never cut off at the long-recording point while the
/// user is talking: it ends when they stop it, after the silence rule, or at
/// the ceiling. Fires at most once per session. Pure (no app handle) so the
/// rules can be unit tested; the recording worker performs the stop.
struct StopPolicy {
    limits: StopLimits,
    sample_rate: u32,
    elapsed_samples: usize,
    speech_detected: bool,
    silence_samples: usize,
    fired: bool,
}

impl StopPolicy {
    fn new(limits: StopLimits, sample_rate: u32) -> Self {
        Self {
            limits,
            sample_rate,
            elapsed_samples: 0,
            speech_detected: false,
            silence_samples: 0,
            fired: false,
        }
    }

    fn observe(&mut self, samples: &[f32]) -> Option<StopSignal> {
        if self.fired || samples.is_empty() {
            return None;
        }

        self.elapsed_samples += samples.len();
        let rms = chunk_rms(samples);
        if rms >= AUTO_STOP_SPEECH_RMS {
            self.speech_detected = true;
            self.silence_samples = 0;
        } else if rms >= SILENCE_RMS_THRESHOLD {
            // Not loud enough to count as speech, but not silent either:
            // the continuous-silence run is broken.
            self.silence_samples = 0;
        } else {
            self.silence_samples += samples.len();
        }

        let signal = self.decide();
        self.fired = signal.is_some();
        signal
    }

    /// The ceiling reached by the clock. True if no stop had fired yet
    /// (one stop per session, whichever comes first).
    fn fire(&mut self) -> bool {
        !std::mem::replace(&mut self.fired, true)
    }

    fn decide(&self) -> Option<StopSignal> {
        let elapsed_ms = duration_ms(self.elapsed_samples, self.sample_rate);
        if elapsed_ms >= self.limits.ceiling_ms {
            return Some(StopSignal::Ceiling);
        }

        let silence_ms = self.limits.silence_ms?;
        if duration_ms(self.silence_samples, self.sample_rate) < silence_ms {
            return None;
        }
        if self.limits.silence_from_start && self.speech_detected {
            return Some(StopSignal::Silence);
        }
        if elapsed_ms >= self.limits.long_recording_ms {
            return Some(StopSignal::LongRecordingSilence);
        }
        None
    }
}

/// Carries out a [`mic_check::LiveSignal`] from the recording worker. A stop
/// is queued on the dictation worker, like [`act_on_stop_signal`]'s; telling
/// the user waits for nothing, so it is done here.
fn act_on_live_signal(
    core: &Core,
    session_id: &str,
    signal: mic_check::LiveSignal,
    live: &LiveSetup,
) {
    match signal {
        mic_check::LiveSignal::Alive => {
            if live.watched && !live.start_cue_played.swap(true, Ordering::SeqCst) {
                log::info!(
                    "The microphone sent sound: playing the start cue for session {session_id}"
                );
                crate::sounds::play(core.backend(), crate::sounds::Cue::Start);
            }
        }
        mic_check::LiveSignal::SilentFromStart => {
            log::warn!(
                "Session {session_id}: the microphone sent only zeros for its first {:?}; ending it",
                mic_check::SILENT_START
            );
            core.dictation_worker()
                .send(DictationCommand::FinishSilent {
                    session_id: session_id.to_string(),
                });
        }
        mic_check::LiveSignal::WentSilent => {
            // Stopped already, and only kept open for the last word: "still
            // recording" would be wrong.
            let stopping = core
                .backend()
                .app_state()
                .is_ok_and(|state| *state.status() == AppStatus::Stopping);
            if stopping {
                return;
            }
            log::warn!(
                "Session {session_id}: the microphone sent only zeros for {:?} after sending sound; still recording",
                mic_check::SILENT_STRETCH
            );
            mic_check::announce(Parts::of(core), MicOff::WentSilent);
        }
    }
}

/// Carries out a [`StopSignal`] from the recording worker. Every stop is
/// queued on the dictation worker: stopping joins this recording thread, so
/// it must not run on it.
fn act_on_stop_signal(core: &Core, session_id: &str, signal: StopSignal, limits: StopLimits) {
    match signal {
        StopSignal::Silence => {
            log::info!(
                "Silence auto-stop: session {} silent for {:?} ms, stopping dictation",
                session_id,
                limits.silence_ms
            );
            // Stops exactly like a toggle press, but timed as a stop nobody
            // asked for.
            stop_only(core, session_id);
        }
        StopSignal::LongRecordingSilence | StopSignal::Ceiling => {
            if signal == StopSignal::Ceiling {
                log::warn!(
                    "Recording ceiling: session {} reached {} ms, stopping and transcribing",
                    session_id,
                    limits.ceiling_ms
                );
            } else {
                log::info!(
                    "Long recording: session {} past {} ms and silent for {:?} ms, stopping and transcribing",
                    session_id,
                    limits.long_recording_ms,
                    limits.silence_ms
                );
            }
            // The session-scoped salvage path: it no-ops when the user
            // already stopped this session, and transcribes what was captured.
            core.dictation_worker()
                .send(DictationCommand::FinishTimedOut {
                    session_id: session_id.to_string(),
                });
        }
    }
}

/// Asks for the stop of this recording and no other: by the time the
/// dictation worker gets to it, the person may have stopped it, and the next
/// one may be recording.
fn stop_only(core: &Core, session_id: &str) {
    core.dictation_worker()
        .send_on_its_own(DictationCommand::StopSession {
            session_id: session_id.to_string(),
        });
}

/// Stops this recording, whose file can't be written: at once also while it
/// waits for the dictation before it, so nobody goes on talking to it.
fn stop_failed(core: &Core, session_id: &str, heard: &Heard) {
    if core.backend().next_dictation().stop_waiting(heard) {
        crate::send_voice::ended(core, session_id);
    } else {
        stop_only(core, session_id);
    }
}

/// Root-mean-square level of one chunk of mono samples; 0.0 for an empty
/// chunk. Shared by the level meter, silence auto-stop, the incremental
/// segmenter, and silence trimming.
pub(crate) fn chunk_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }

    (samples
        .iter()
        .map(|sample| (*sample as f64) * (*sample as f64))
        .sum::<f64>()
        / samples.len() as f64)
        .sqrt() as f32
}

/// Whether a recorded WAV contains any speech — true if any short (30 ms) window
/// reaches [`AUTO_STOP_SPEECH_RMS`]. Used to skip transcription on effectively
/// silent clips (e.g. a record toggle on/off with nothing said) so Whisper can't
/// hallucinate text from silence. **Fails open:** an unreadable/unsamplable WAV
/// returns `true`, so real audio is never dropped on a read hiccup.
pub(crate) fn wav_has_speech(path: &std::path::Path) -> bool {
    const WINDOW: usize = 480; // 30 ms at 16 kHz

    let Ok(mut reader) = hound::WavReader::open(path) else {
        return true;
    };

    let mut window: Vec<f32> = Vec::with_capacity(WINDOW);
    for sample in reader.samples::<i16>() {
        let Ok(sample) = sample else {
            return true; // decode hiccup → fail open
        };
        window.push(sample as f32 / i16::MAX as f32);
        if window.len() == WINDOW {
            if chunk_rms(&window) >= AUTO_STOP_SPEECH_RMS {
                return true;
            }
            window.clear();
        }
    }
    !window.is_empty() && chunk_rms(&window) >= AUTO_STOP_SPEECH_RMS
}

/// One moment, by the PC's clock, which can be set, and by one that only runs
/// on.
#[derive(Debug, Clone, Copy)]
struct Moment {
    clock: DateTime<Utc>,
    steady: Instant,
}

impl Moment {
    fn now() -> Self {
        Self {
            clock: Utc::now(),
            steady: Instant::now(),
        }
    }
}

/// How far the two clocks may drift apart over a recording. Further, and the
/// PC's clock was set meanwhile.
const CLOCK_SLACK: Duration = Duration::from_secs(1);

/// When a recording was made. None when the PC's clock was set while it ran,
/// forward or back: which of the two times is wrong can't be known.
///
/// On Windows the steady clock (`QueryPerformanceCounter`) runs on while the
/// PC sleeps, as the PC's clock does, so a recording across a sleep keeps its
/// times. On Linux and macOS it stands still then, and such a recording has
/// none.
fn recording_times(began: Moment, ended: Moment) -> Option<RecordingTimes> {
    let ran = ended.steady.saturating_duration_since(began.steady);
    let by_clock = (ended.clock - began.clock).to_std().ok()?;
    let there = began.clock.with_timezone(&Local);
    (by_clock.abs_diff(ran) <= CLOCK_SLACK).then_some(RecordingTimes {
        started_at: began.clock,
        stopped_at: ended.clock,
        utc_offset_minutes: there.offset().local_minus_utc() / 60,
    })
}

/// Ends the recording's file: deleted at once for a cancel or a recording
/// too short to keep, finished as `<session>.wav` otherwise. The silence
/// trim and the conversion to 16 kHz were done as the audio came
/// (`recording_file`).
fn finalize_recording(
    info: RecordingSessionInfo,
    stop_reason: StopReason,
    audio: CapturedAudio,
    source_sample_rate: u32,
    min_recording_ms: u64,
    stopped_at: DateTime<Utc>,
) -> Result<RecordingResult, CommandError> {
    let duration_ms = duration_ms(audio.samples, source_sample_rate);
    let disconnected = stop_reason == StopReason::Disconnected;

    if stop_reason == StopReason::Cancelled {
        audio.writer.discard();
        return Ok(recording_result(
            info,
            RecordingResultStatus::Cancelled,
            None,
            duration_ms,
            None,
            Some("Recording was cancelled.".to_string()),
            stopped_at,
            disconnected,
        ));
    }

    if duration_ms < min_recording_ms {
        audio.writer.discard();
        return Ok(recording_result(
            info,
            RecordingResultStatus::TooShort,
            None,
            duration_ms,
            None,
            Some(format!(
                "Recording was shorter than the {} ms minimum.",
                min_recording_ms
            )),
            stopped_at,
            disconnected,
        ));
    }

    // Decided over the whole recording, before trimming: a microphone that
    // sent nothing but exact zeros (a mute switch, a blocked device) from
    // start to stop. Leading zeros followed by any sound are not this.
    let digital_silence = audio.digital_silence.whole_recording();
    let saved = audio.writer.finish()?;
    let wav_path = saved.path;
    let bytes_written = saved.bytes;
    let status = if stop_reason == StopReason::Timeout {
        RecordingResultStatus::TimedOut
    } else {
        RecordingResultStatus::Completed
    };

    let mut result = recording_result(
        info,
        status,
        Some(wav_path.to_string_lossy().to_string()),
        duration_ms,
        bytes_written,
        None,
        stopped_at,
        disconnected,
    );
    result.digital_silence = digital_silence;
    Ok(result)
}

#[allow(clippy::too_many_arguments)]
fn recording_result(
    info: RecordingSessionInfo,
    status: RecordingResultStatus,
    wav_path: Option<String>,
    duration_ms: u64,
    bytes_written: Option<u64>,
    reason: Option<String>,
    stopped_at: DateTime<Utc>,
    disconnected: bool,
) -> RecordingResult {
    RecordingResult {
        session_id: info.session_id,
        status,
        wav_path,
        duration_ms,
        sample_rate: TARGET_SAMPLE_RATE,
        channels: TARGET_CHANNELS,
        bits_per_sample: TARGET_BITS_PER_SAMPLE,
        bytes_written,
        reason,
        started_at: info.started_at,
        stopped_at,
        times: None,
        is_note: info.is_note,
        is_transform: info.is_transform,
        disconnected,
        digital_silence: false,
        forced: false,
        start_cue_played: true,
    }
}

/// The running microphone stream. cpal streams are not `Send` on every system
/// (the recording session lives in shared state), so the stream is built,
/// played and dropped on a capture thread of its own. Dropping the handle
/// stops the stream and waits until it is gone, so no audio arrives after.
struct CaptureStream {
    stop_tx: Option<Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
    heard: Heard,
}

/// Who hears of a stream that failed: a stop that waits for its audio, and
/// the dictation worker, which ends the recording.
struct StreamEnd {
    heard: Heard,
    worker: DictationWorker,
    session_id: String,
}

impl StreamEnd {
    /// Never blocks: it runs in the stream's error callback.
    fn failed(&self) {
        self.heard.fail();
        self.worker.send(DictationCommand::FinishDisconnected {
            session_id: self.session_id.clone(),
        });
    }
}

impl CaptureStream {
    fn start(
        source: InputSource,
        chunk_tx: Sender<AudioChunk>,
        end: StreamEnd,
    ) -> Result<Self, CommandError> {
        match source {
            InputSource::Microphone {
                device,
                config,
                sample_format,
            } => Self::start_microphone(device, config, sample_format, chunk_tx, end),
            #[cfg(any(test, feature = "e2e-audio"))]
            InputSource::TestClip(clip) => Self::start_test_clip(clip, chunk_tx, end),
            #[cfg(test)]
            InputSource::Room(room) => {
                let (stop_tx, stop_rx) = bounded::<()>(1);
                let heard = end.heard.clone();
                let taken = heard.clone();
                // Each buffer is with the recording before the next one goes.
                let send = move |samples, reaches| {
                    let sent = chunk_tx.send(AudioChunk::heard(samples, reaches));
                    while sent.is_ok() && taken.get().until != Some(reaches) {
                        thread::sleep(Duration::from_micros(100));
                    }
                };
                let thread = room.play(stop_rx, send, move || end.failed());
                Ok(Self {
                    stop_tx: Some(stop_tx),
                    thread: Some(thread),
                    heard,
                })
            }
        }
    }

    /// Plays a test clip in place of the microphone (see `test_audio`). A
    /// clip whose microphone is unplugged reports it the way the cpal error
    /// callback does ([`build_input_stream`]).
    #[cfg(any(test, feature = "e2e-audio"))]
    fn start_test_clip(
        clip: crate::test_audio::Clip,
        chunk_tx: Sender<AudioChunk>,
        end: StreamEnd,
    ) -> Result<Self, CommandError> {
        let (stop_tx, stop_rx) = bounded::<()>(1);
        let heard = end.heard.clone();
        // The stand-in's audio starts now, however late its thread runs.
        let started = Instant::now();
        let thread = thread::Builder::new()
            .name("scribe-e2e-audio".to_string())
            .spawn(move || {
                crate::test_audio::play(
                    &clip,
                    started,
                    &stop_rx,
                    |samples| chunk_tx.send(AudioChunk::new(samples)).is_ok(),
                    || {
                        log::error!("Audio stream error: the test microphone was unplugged");
                        end.failed();
                    },
                )
            })
            .map_err(|error| {
                CommandError::new(
                    "recording_failed",
                    format!("Could not start the test audio thread. {}", error),
                )
            })?;
        Ok(Self {
            stop_tx: Some(stop_tx),
            thread: Some(thread),
            heard,
        })
    }

    fn start_microphone(
        device: Device,
        config: StreamConfig,
        sample_format: SampleFormat,
        chunk_tx: Sender<AudioChunk>,
        end: StreamEnd,
    ) -> Result<Self, CommandError> {
        let heard = end.heard.clone();
        let (ready_tx, ready_rx) = bounded::<Result<(), CommandError>>(1);
        let (stop_tx, stop_rx) = bounded::<()>(1);
        let thread = thread::Builder::new()
            .name("scribe-audio-capture".to_string())
            .spawn(move || {
                let started = build_input_stream(&device, &config, sample_format, chunk_tx, end)
                    .and_then(|stream| {
                        stream.play().map(|()| stream).map_err(|error| {
                            CommandError::new(
                                "recording_failed",
                                format!("Could not start recording stream. {}", error),
                            )
                        })
                    });
                let stream = match started {
                    Ok(stream) => stream,
                    Err(error) => {
                        let _ = ready_tx.send(Err(error));
                        return;
                    }
                };
                let _ = ready_tx.send(Ok(()));
                // Runs until stopped, or until the handle is gone.
                let _ = stop_rx.recv();
                drop(stream);
            })
            .map_err(|error| {
                CommandError::new(
                    "recording_failed",
                    format!("Could not start the audio capture thread. {}", error),
                )
            })?;

        let handle = Self {
            stop_tx: Some(stop_tx),
            thread: Some(thread),
            heard,
        };
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(handle),
            Ok(Err(error)) => Err(error),
            Err(_) => Err(CommandError::new(
                "recording_failed",
                "The audio capture thread stopped before the recording started.",
            )),
        }
    }
}

impl Drop for CaptureStream {
    fn drop(&mut self) {
        // Closing the channel wakes the capture thread whether or not a
        // stop message fits.
        drop(self.stop_tx.take());
        if let Some(thread) = self.thread.take() {
            if thread.join().is_err() {
                log::error!("The audio capture thread panicked");
            }
        }
        self.heard.end();
    }
}

fn build_input_stream(
    device: &Device,
    config: &StreamConfig,
    sample_format: SampleFormat,
    chunk_tx: Sender<AudioChunk>,
    end: StreamEnd,
) -> Result<Stream, CommandError> {
    let channels = config.channels as usize;
    // cpal delivers stream errors (the mic being unplugged, the WASAPI endpoint
    // dying) on its own thread via this callback. Logging alone leaves the
    // worker blocked on the now-dead chunk channel and the app wedged in
    // Recording until the user stops or the safety ceiling fires. Instead, queue the same stop +
    // transcribe path the timeout uses, exactly once, on the dictation worker
    // (the callback must never block, and queueing never does), and surface a
    // recording error so the UI can tell the user the mic dropped. `handled`
    // collapses repeated error callbacks into a single recovery.
    let handled = Arc::new(AtomicBool::new(false));
    let err_fn = move |error: cpal::StreamError| {
        log::error!("Audio stream error: {}", error);
        if handled.swap(true, Ordering::SeqCst) {
            return;
        }
        end.failed();
    };

    match sample_format {
        SampleFormat::F32 => {
            build_stream(device, config, channels, chunk_tx, err_fn, |sample: f32| {
                sample
            })
        }
        SampleFormat::F64 => {
            build_stream(device, config, channels, chunk_tx, err_fn, |sample: f64| {
                sample as f32
            })
        }
        SampleFormat::I8 => {
            build_stream(device, config, channels, chunk_tx, err_fn, |sample: i8| {
                sample as f32 / i8::MAX as f32
            })
        }
        SampleFormat::I16 => {
            build_stream(device, config, channels, chunk_tx, err_fn, |sample: i16| {
                sample as f32 / i16::MAX as f32
            })
        }
        SampleFormat::I32 => {
            build_stream(device, config, channels, chunk_tx, err_fn, |sample: i32| {
                sample as f32 / i32::MAX as f32
            })
        }
        SampleFormat::I64 => {
            build_stream(device, config, channels, chunk_tx, err_fn, |sample: i64| {
                sample as f32 / i64::MAX as f32
            })
        }
        SampleFormat::U8 => {
            build_stream(device, config, channels, chunk_tx, err_fn, |sample: u8| {
                unsigned_to_f32(sample as f32, u8::MAX as f32)
            })
        }
        SampleFormat::U16 => {
            build_stream(device, config, channels, chunk_tx, err_fn, |sample: u16| {
                unsigned_to_f32(sample as f32, u16::MAX as f32)
            })
        }
        SampleFormat::U32 => {
            build_stream(device, config, channels, chunk_tx, err_fn, |sample: u32| {
                unsigned_to_f32(sample as f32, u32::MAX as f32)
            })
        }
        SampleFormat::U64 => {
            build_stream(device, config, channels, chunk_tx, err_fn, |sample: u64| {
                unsigned_to_f32(sample as f32, u64::MAX as f32)
            })
        }
        _ => Err(CommandError::new(
            "recording_failed",
            format!("Unsupported microphone sample format: {:?}", sample_format),
        )),
    }
}

fn build_stream<T, F>(
    device: &Device,
    config: &StreamConfig,
    channels: usize,
    chunk_tx: Sender<AudioChunk>,
    err_fn: impl FnMut(cpal::StreamError) + Send + 'static,
    convert: F,
) -> Result<Stream, CommandError>
where
    T: cpal::SizedSample + Copy,
    F: Fn(T) -> f32 + Send + Sync + 'static,
{
    let mut downmix = Downmix::new(channels);
    let sample_rate = config.sample_rate.0;
    device
        .build_input_stream(
            config,
            move |data: &[T], info| {
                let now = Instant::now();
                let mono = downmix.mix(data, |sample| convert(sample).clamp(-1.0, 1.0));
                // No test sees the times a real device gives here: on Linux
                // there is none to ask, so only `last_sample_heard` is tested.
                let timestamp = info.timestamp();
                let reaches = last_sample_heard(
                    now,
                    timestamp.callback.duration_since(&timestamp.capture),
                    Duration::from_millis(duration_ms(mono.len(), sample_rate)),
                );
                let _ = chunk_tx.send(AudioChunk::heard(mono, reaches));
            },
            err_fn,
            None,
        )
        .map_err(|error| {
            CommandError::new(
                "recording_failed",
                format!("Could not build microphone input stream. {}", error),
            )
        })
}

/// When the last sample of a buffer that arrived at `now` was heard: its
/// first was heard `first_heard` ago, by the device's clock, and it is
/// `length` long. A device whose clock says nothing usable (some drivers
/// give no time, or one from long ago) counts as heard when it arrived.
fn last_sample_heard(now: Instant, first_heard: Option<Duration>, length: Duration) -> Instant {
    /// No buffer is on its way for longer than this.
    const LONGEST: Duration = Duration::from_secs(1);
    let ago = first_heard
        .filter(|ago| *ago <= LONGEST)
        .map_or(Duration::ZERO, |ago| ago.saturating_sub(length));
    now.checked_sub(ago).unwrap_or(now)
}

/// Turns a device's channels into one: the average of the channels that
/// carry sound. A microphone on one input of an audio interface leaves the
/// other inputs silent, and averaging those in would halve its level (or
/// quarter it), under the levels that tell speech from silence.
struct Downmix {
    /// The loudest buffer (RMS) of each channel so far.
    loudest: Vec<f32>,
}

/// A channel carries sound when its loudest buffer is at least this much of
/// the loudest channel's (-20 dB). An input with nothing plugged in is far
/// below; the two sides of a stereo microphone are close to each other.
const CHANNEL_WITH_SOUND: f32 = 0.1;

impl Downmix {
    fn new(channels: usize) -> Self {
        Self {
            loudest: vec![0.0; channels.max(1)],
        }
    }

    fn mix<T: Copy>(&mut self, data: &[T], convert: impl Fn(T) -> f32) -> Vec<f32> {
        let channels = self.loudest.len();
        if channels == 1 {
            return data.iter().map(|sample| convert(*sample)).collect();
        }
        let frames = data.len().div_ceil(channels);
        for (channel, loudest) in self.loudest.iter_mut().enumerate() {
            let power: f32 = data
                .iter()
                .skip(channel)
                .step_by(channels)
                .map(|sample| convert(*sample).powi(2))
                .sum();
            *loudest = loudest.max((power / frames.max(1) as f32).sqrt());
        }
        let level = self.loudest.iter().fold(0.0_f32, |a, b| a.max(*b)) * CHANNEL_WITH_SOUND;
        // All of them while there is only digital silence.
        let carries: Vec<bool> = self.loudest.iter().map(|rms| *rms >= level).collect();
        data.chunks(channels)
            .map(|frame| {
                let (sum, count) = frame
                    .iter()
                    .zip(&carries)
                    .filter(|(_, carries)| **carries)
                    .fold((0.0_f32, 0), |(sum, count), (sample, _)| {
                        (sum + convert(*sample), count + 1)
                    });
                sum / count.max(1) as f32
            })
            .collect()
    }
}

fn unsigned_to_f32(sample: f32, max: f32) -> f32 {
    (sample / max) * 2.0 - 1.0
}

fn device_candidates(selected_mic_id: Option<&str>) -> Result<Vec<DeviceCandidate>, CommandError> {
    let host = cpal::default_host();
    let default_name = host
        .default_input_device()
        .and_then(|device| device.name().ok());
    let endpoint_ids_by_name = crate::platform::audio_endpoint_ids_by_name();
    let mut endpoint_positions = HashMap::<String, usize>::new();
    let devices = host.input_devices().map_err(|error| {
        CommandError::new(
            "microphone_unavailable",
            format!("Could not enumerate microphones. {}", error),
        )
    })?;
    let mut candidates = Vec::new();

    for (index, device) in devices.enumerate() {
        let name = device
            .name()
            .unwrap_or_else(|_| format!("Microphone {}", index + 1));
        // Systems list plumbing devices too (ALSA resamplers, mixers and raw
        // hardware nodes on Linux); only real inputs are offered.
        let Some(label) = crate::platform::microphone_label(&name) else {
            continue;
        };
        let shares_its_name = endpoint_ids_by_name
            .get(&name)
            .is_some_and(|ids| ids.len() > 1);
        let endpoint_id = endpoint_ids_by_name.get(&name).and_then(|ids| {
            let position = endpoint_positions.entry(name.clone()).or_default();
            let id = ids.get(*position).cloned();
            *position += 1;
            id
        });
        let id = endpoint_id
            .clone()
            .or_else(|| crate::platform::microphone_id(&name))
            .unwrap_or_else(|| fallback_microphone_id(index, &name));
        let is_selected = selected_mic_id
            .map(|selected| selected == id || selected == label)
            .unwrap_or(false);

        candidates.push(DeviceCandidate {
            info: MicrophoneInfo {
                id,
                name: label,
                endpoint_id,
                is_default: default_name.as_deref() == Some(name.as_str()),
                is_selected,
                is_available: true,
            },
            device,
            shares_its_name,
        });
    }

    Ok(candidates)
}

/// Which input device to record from. Prefers the microphone chosen in
/// Settings; when it isn't connected (a headset was unplugged), falls back to
/// the system default, then to the first device, instead of failing every
/// dictation. Returns the index and whether that fallback happened.
fn choose_input_index(
    candidates: &[&MicrophoneInfo],
    selected_mic_id: Option<&str>,
) -> Option<(usize, bool)> {
    if let Some(selected_mic_id) = selected_mic_id {
        if let Some(index) = candidates
            .iter()
            .position(|info| info.id == selected_mic_id || info.name == selected_mic_id)
        {
            return Some((index, false));
        }
    }

    let fell_back = selected_mic_id.is_some();
    let index = candidates
        .iter()
        .position(|info| info.is_default)
        .or_else(|| (!candidates.is_empty()).then_some(0))?;
    Some((index, fell_back))
}

/// Where a recording's audio comes from.
enum InputSource {
    Microphone {
        device: Device,
        config: StreamConfig,
        sample_format: SampleFormat,
    },
    /// A WAV file, in builds made for the end-to-end tests (and unit tests)
    /// only.
    #[cfg(any(test, feature = "e2e-audio"))]
    TestClip(crate::test_audio::Clip),
    #[cfg(test)]
    Room(Arc<crate::test_room::Room>),
}

/// The input a recording is about to start from.
struct OpenedInput {
    info: MicrophoneInfo,
    /// The selected microphone isn't connected; this is the fallback.
    fallback: bool,
    sample_rate: u32,
    channels: u16,
    source: InputSource,
    /// Another capture device has the same name, so which endpoint is
    /// which is a guess ([`DeviceCandidate::shares_its_name`]).
    shares_its_name: bool,
    /// Whether this input is a microphone `mic_check::LiveWatch` may watch
    /// and learn about (every real one; test audio only when it names one).
    live_check: bool,
}

/// The endpoint whose mute switch the press-time check reads. When another
/// device has the same name, the endpoint id (and "is default") may belong
/// to the other one, so the mute is not checked at all: a wrong guess would
/// refuse a working microphone.
fn capture_endpoint(info: &MicrophoneInfo, shares_its_name: bool) -> CaptureEndpoint<'_> {
    match (&info.endpoint_id, info.is_default) {
        _ if shares_its_name => CaptureEndpoint::Unknown,
        (Some(id), _) => CaptureEndpoint::Id(id),
        (None, true) => CaptureEndpoint::Default,
        (None, false) => CaptureEndpoint::Unknown,
    }
}

impl OpenedInput {
    /// Why this input can't be heard, checked right before recording from
    /// it; `None` (also when the check itself fails) records as usual.
    fn mic_off(&self) -> Option<MicOff> {
        match &self.source {
            InputSource::Microphone { .. } => mic_check::check_before_recording(
                &mic_check::SystemMicState,
                capture_endpoint(&self.info, self.shares_its_name),
            ),
            #[cfg(any(test, feature = "e2e-audio"))]
            InputSource::TestClip(clip) => {
                mic_check::check_before_recording(&clip.simulated, CaptureEndpoint::Unknown)
            }
            #[cfg(test)]
            InputSource::Room(_) => None,
        }
    }

    /// A microphone in the test room.
    #[cfg(test)]
    fn in_room(room: Arc<crate::test_room::Room>) -> Self {
        room.open();
        OpenedInput {
            info: MicrophoneInfo {
                id: crate::test_room::Room::DEVICE.into(),
                name: "Room".into(),
                endpoint_id: None,
                is_default: true,
                is_selected: true,
                is_available: true,
            },
            fallback: false,
            sample_rate: crate::test_room::RATE,
            channels: 1,
            shares_its_name: false,
            live_check: room.live_check.load(Ordering::SeqCst),
            source: InputSource::Room(room),
        }
    }

    /// Test audio standing in for a microphone.
    #[cfg(any(test, feature = "e2e-audio"))]
    fn from_clip(clip: crate::test_audio::Clip) -> Result<Self, CommandError> {
        if clip.simulated.is_missing() {
            return Err(no_microphone());
        }
        Ok(OpenedInput {
            info: clip.microphone_info(),
            fallback: clip.simulated.is_fallback(),
            sample_rate: clip.sample_rate,
            channels: 1,
            shares_its_name: false,
            live_check: clip.device.is_some(),
            source: InputSource::TestClip(clip),
        })
    }
}

/// Opens the selected microphone (or the fallback), or the test clip when the
/// end-to-end test input is on.
fn open_input(selected_mic_id: Option<&str>) -> Result<OpenedInput, CommandError> {
    #[cfg(feature = "e2e-audio")]
    if let Some(clip) = crate::test_audio::clip_for_recording()? {
        return OpenedInput::from_clip(clip);
    }

    let (candidate, fallback) = select_input_device(selected_mic_id)?;
    let supported_config = candidate
        .device
        .default_input_config()
        .map_err(microphone_unavailable)?;
    let sample_format = supported_config.sample_format();
    let config: StreamConfig = supported_config.into();
    // Only a key that names one physical endpoint (a Windows endpoint id)
    // can be learned: `alsa:default`, `alsa:pipewire`, `alsa:pulse` and the
    // `cpal:<index>:<name>` fallback route to whatever device the system
    // picks, so what one recording teaches may not hold for the next.
    let live_check = candidate.info.endpoint_id.is_some() && !candidate.shares_its_name;
    Ok(OpenedInput {
        info: candidate.info,
        fallback,
        sample_rate: config.sample_rate.0,
        channels: config.channels,
        shares_its_name: candidate.shares_its_name,
        live_check,
        source: InputSource::Microphone {
            device: candidate.device,
            config,
            sample_format,
        },
    })
}

fn select_input_device(
    selected_mic_id: Option<&str>,
) -> Result<(DeviceCandidate, bool), CommandError> {
    let mut candidates = device_candidates(selected_mic_id)?;
    let infos: Vec<&MicrophoneInfo> = candidates.iter().map(|candidate| &candidate.info).collect();

    let (index, fell_back) =
        choose_input_index(&infos, selected_mic_id).ok_or_else(no_microphone)?;
    Ok((candidates.remove(index), fell_back))
}

/// The microphone a dictation would record from now, for all-day listening's
/// own stream, and its mute switch.
pub(crate) fn listening_microphone(
    selected_mic_id: Option<&str>,
) -> Result<(Device, MuteSwitch), CommandError> {
    let (candidate, _) = select_input_device(selected_mic_id)?;
    let mute = MuteSwitch {
        info: candidate.info,
        shares_its_name: candidate.shares_its_name,
    };
    Ok((candidate.device, mute))
}

pub(crate) struct MuteSwitch {
    info: MicrophoneInfo,
    shares_its_name: bool,
}

impl MuteSwitch {
    /// Whether Windows keeps the microphone silent, by its mute switch or by
    /// a privacy setting. `None` when it can't be told.
    pub(crate) fn is_muted(&self) -> Option<bool> {
        use mic_check::MicStateSource;

        let system = mic_check::SystemMicState;
        if let Ok(Some(_)) = system.privacy_block() {
            return Some(true);
        }
        let endpoint = capture_endpoint(&self.info, self.shares_its_name);
        system.endpoint_muted(endpoint).ok().flatten()
    }
}

/// There is no input device at all. Its code is [`MicOff::Missing`]'s, so a
/// dictation start announces it like a muted microphone.
fn no_microphone() -> CommandError {
    MicOff::Missing.error()
}

fn fallback_microphone_id(index: usize, name: &str) -> String {
    format!("cpal:{}:{}", index, name)
}

/// The message is logged, so it does not name the microphone.
fn microphone_unavailable(error: impl std::fmt::Display) -> CommandError {
    CommandError::new(
        "microphone_unavailable",
        format!("The microphone is unavailable. {}", error),
    )
}

/// Cuts leading and trailing silence (windows [`FaintSound`] doesn't hear),
/// keeping `TRIM_PADDING_MS` of padding on each side of the detected sound.
/// When the whole recording is silence the input is returned unchanged
/// rather than trimmed to nothing.
///
/// How the stop trimmed the whole recording in memory. Recordings are now
/// trimmed as they are written (`recording_file`); this stays as the
/// reference the streamed trim is tested against.
#[cfg(test)]
pub(crate) fn trim_silence(samples: Vec<f32>, sample_rate: u32, enabled: bool) -> Vec<f32> {
    use crate::recording_file::{TRIM_PADDING_MS, TRIM_WINDOW_MS};

    if !enabled || samples.is_empty() || sample_rate == 0 {
        return samples;
    }

    let window_len = ((sample_rate as usize * TRIM_WINDOW_MS as usize) / 1_000).max(1);
    let mut first_loud_sample = None;
    let mut loud_end_sample = 0usize;
    let mut sound = FaintSound::new(sample_rate);

    for (index, window) in samples.chunks(window_len).enumerate() {
        if sound.hears(window) {
            let window_start = index * window_len;
            if first_loud_sample.is_none() {
                first_loud_sample = Some(window_start);
            }
            loud_end_sample = window_start + window.len();
        }
    }

    let Some(first_loud_sample) = first_loud_sample else {
        // All silence: keep the recording unchanged instead of emptying it.
        return samples;
    };

    let padding = (sample_rate as usize * TRIM_PADDING_MS as usize) / 1_000;
    let start = first_loud_sample.saturating_sub(padding);
    let end = (loud_end_sample + padding).min(samples.len());
    // In place: a copy would double the memory of a long recording.
    let mut samples = samples;
    samples.truncate(end);
    samples.drain(..start);
    samples
}

/// Converts mono samples at the source rate into Whisper's 16 kHz input,
/// clamped to [-1, 1]. Takes the samples by value so a recording already at
/// 16 kHz is clamped in place instead of copied: a long recording's buffer is
/// the biggest allocation the app makes.
pub(crate) fn normalize_to_whisper_wav_samples(
    samples: Vec<f32>,
    source_sample_rate: u32,
) -> Vec<f32> {
    let mut resampled = if source_sample_rate == TARGET_SAMPLE_RATE {
        samples
    } else {
        let resampled = resample_to_target_rate(&samples, source_sample_rate, TARGET_SAMPLE_RATE);
        drop(samples);
        resampled
    };
    for sample in &mut resampled {
        *sample = sample.clamp(-1.0, 1.0);
    }
    resampled
}

fn resample_to_target_rate(
    samples: &[f32],
    source_sample_rate: u32,
    target_sample_rate: u32,
) -> Vec<f32> {
    if samples.is_empty() || source_sample_rate == 0 {
        return Vec::new();
    }

    if source_sample_rate == target_sample_rate {
        return samples.to_vec();
    }

    resample_with_rubato(samples, source_sample_rate, target_sample_rate)
        .unwrap_or_else(|| resample_linear(samples, source_sample_rate, target_sample_rate))
}

/// The sinc resampler over a whole buffer, in fixed blocks of
/// `RESAMPLE_CHUNK_FRAMES`: handing it the buffer as one block made it
/// allocate several more copies. Used for incremental segments (at most a
/// segment long); a recording is resampled as it comes
/// (`recording_file`), to the same samples.
fn resample_with_rubato(
    samples: &[f32],
    source_sample_rate: u32,
    target_sample_rate: u32,
) -> Option<Vec<f32>> {
    use crate::recording_file::{sinc_resampler, RESAMPLE_CHUNK_FRAMES};
    use rubato::Resampler;

    debug_assert_eq!(target_sample_rate, TARGET_SAMPLE_RATE);
    let mut resampler = sinc_resampler(source_sample_rate)?;
    let expected_len = ((samples.len() as f64) * (target_sample_rate as f64)
        / (source_sample_rate as f64))
        .round()
        .max(1.0) as usize;
    // SincFixedIn starts its output aligned with the input (measured: under
    // a sample of shift), so nothing is dropped from the front; the end is
    // flushed below until the whole length is out.
    let mut output = Vec::with_capacity(expected_len + resampler.output_frames_max());
    let mut buffer = resampler.output_buffer_allocate(true);

    let (chunks, remainder) = samples.as_chunks::<RESAMPLE_CHUNK_FRAMES>();
    for chunk in chunks {
        let (_, written) = resampler
            .process_into_buffer(&[chunk], &mut buffer, None)
            .ok()?;
        output.extend_from_slice(&buffer[0][..written]);
    }
    if !remainder.is_empty() {
        let (_, written) = resampler
            .process_partial_into_buffer(Some(&[remainder]), &mut buffer, None)
            .ok()?;
        output.extend_from_slice(&buffer[0][..written]);
    }
    while output.len() < expected_len {
        let (_, written) = resampler
            .process_partial_into_buffer(None::<&[&[f32]]>, &mut buffer, None)
            .ok()?;
        if written == 0 {
            break;
        }
        output.extend_from_slice(&buffer[0][..written]);
    }

    output.resize(expected_len, 0.0);
    Some(output)
}

pub(crate) fn resample_linear(
    samples: &[f32],
    source_sample_rate: u32,
    target_sample_rate: u32,
) -> Vec<f32> {
    if samples.is_empty() || source_sample_rate == 0 {
        return Vec::new();
    }

    if source_sample_rate == target_sample_rate {
        return samples.to_vec();
    }

    let output_len = ((samples.len() as f64) * (target_sample_rate as f64)
        / (source_sample_rate as f64))
        .round()
        .max(1.0) as usize;
    let source_step = source_sample_rate as f64 / target_sample_rate as f64;
    let mut output = Vec::with_capacity(output_len);

    for index in 0..output_len {
        let source_position = index as f64 * source_step;
        let left = source_position.floor() as usize;
        let right = (left + 1).min(samples.len() - 1);
        let fraction = (source_position - left as f64) as f32;
        output.push(samples[left] + (samples[right] - samples[left]) * fraction);
    }

    output
}

/// Writes 16 kHz mono PCM16, as [`wav_bytes`] builds it (tests compare the
/// two).
#[cfg(test)]
pub(crate) fn write_wav(path: &PathBuf, samples: &[f32]) -> Result<(), CommandError> {
    let file = fs::File::create(path).map_err(|error| {
        CommandError::new(
            "recording_failed",
            format!("Could not create normalized WAV file. {}", error),
        )
    })?;
    write_wav_to(std::io::BufWriter::new(file), samples)
}

/// The bytes [`write_wav`] would write, built in memory.
pub(crate) fn wav_bytes(samples: &[f32]) -> Result<Vec<u8>, CommandError> {
    let mut bytes = std::io::Cursor::new(Vec::with_capacity(44 + samples.len() * 2));
    write_wav_to(&mut bytes, samples)?;
    Ok(bytes.into_inner())
}

fn write_wav_to<W: std::io::Write + std::io::Seek>(
    sink: W,
    samples: &[f32],
) -> Result<(), CommandError> {
    let spec = hound::WavSpec {
        channels: TARGET_CHANNELS,
        sample_rate: TARGET_SAMPLE_RATE,
        bits_per_sample: TARGET_BITS_PER_SAMPLE,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::new(sink, spec).map_err(|error| {
        CommandError::new(
            "recording_failed",
            format!("Could not create normalized WAV file. {}", error),
        )
    })?;

    for sample in samples {
        let sample = (sample.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16;
        writer.write_sample(sample).map_err(|error| {
            CommandError::new(
                "recording_failed",
                format!("Could not write normalized WAV sample. {}", error),
            )
        })?;
    }

    writer.finalize().map_err(|error| {
        CommandError::new(
            "recording_failed",
            format!("Could not finalize normalized WAV file. {}", error),
        )
    })
}

pub(crate) fn duration_ms(sample_count: usize, sample_rate: u32) -> u64 {
    if sample_rate == 0 {
        return 0;
    }

    ((sample_count as u128 * 1_000) / sample_rate as u128) as u64
}

/// Logs the error and sends `audio://recording-error`.
pub fn emit_recording_error(host: &dyn Host, error: CommandError) {
    log::error!("Recording error {}: {}", error.code, error.message);
    host.emit(CoreEvent::RecordingError(RecordingErrorEvent {
        code: error.code,
        message: error.message,
    }));
}

#[cfg(test)]
mod tests {
    fn mic(id: &str, is_default: bool) -> MicrophoneInfo {
        MicrophoneInfo {
            id: id.to_string(),
            name: format!("{id} name"),
            endpoint_id: None,
            is_default,
            is_selected: false,
            is_available: true,
        }
    }

    #[test]
    fn the_mute_check_skips_a_device_whose_name_is_shared() {
        let mut info = mic("headset", true);
        assert_eq!(capture_endpoint(&info, false), CaptureEndpoint::Default);
        assert_eq!(capture_endpoint(&info, true), CaptureEndpoint::Unknown);
        info.endpoint_id = Some("{0.0.1.00000000}.{a}".into());
        assert_eq!(
            capture_endpoint(&info, false),
            CaptureEndpoint::Id("{0.0.1.00000000}.{a}")
        );
        assert_eq!(capture_endpoint(&info, true), CaptureEndpoint::Unknown);
        assert_eq!(
            capture_endpoint(&mic("usb", false), false),
            CaptureEndpoint::Unknown
        );
    }

    fn session_info() -> RecordingSessionInfo {
        RecordingSessionInfo {
            session_id: format!("silence-{}", Uuid::new_v4()),
            microphone_id: "mic".into(),
            microphone_name: "Mic".into(),
            sample_rate: 16_000,
            channels: 1,
            started_at: Utc::now(),
            max_duration_ms: 60_000,
            is_test_clip: false,
            is_note: false,
            is_transform: false,
            microphone_fallback: false,
        }
    }

    /// `samples` at `rate` through the writer, the way the recording worker
    /// hands them on, in buffers of `buffer` samples.
    fn captured(
        dir: &std::path::Path,
        info: &RecordingSessionInfo,
        samples: &[f32],
        rate: u32,
        buffer: usize,
        trim: bool,
    ) -> CapturedAudio {
        let mut audio = CapturedAudio::new(RecordingWriter::start(
            dir,
            dir,
            &info.session_id,
            rate,
            trim,
            !info.is_test_clip,
            StopClock::default(),
        ));
        for part in samples.chunks(buffer.max(1)) {
            audio.push(AudioChunk::new(part.to_vec()));
        }
        audio
    }

    /// What the PC's clock says went by, beside what did, in milliseconds.
    #[test]
    fn a_recording_has_times_unless_the_clock_was_set_while_it_ran() {
        const HOUR: i64 = 3_600_000;
        let cases = [
            ("as usual", 60_000, 60_000, true),
            ("the clocks drift a little", 60_400, 60_000, true),
            ("asleep, on Windows", 8 * HOUR, 8 * HOUR, true),
            ("asleep, on Linux and macOS", 8 * HOUR, 60_000, false),
            ("set back before the start", -30_000, 60_000, false),
            ("set back by less than it ran", 30_000, 60_000, false),
            ("set forward", HOUR + 60_000, 60_000, false),
            ("a short one, set back a little", -500, 400, false),
        ];
        let began = Moment::now();
        for (case, by_clock, ran, known) in cases {
            let ended = Moment {
                clock: began.clock + chrono::Duration::milliseconds(by_clock),
                steady: began.steady + chrono::Duration::milliseconds(ran).to_std().unwrap(),
            };
            let there = began.clock.with_timezone(&Local);
            let times = RecordingTimes {
                started_at: began.clock,
                stopped_at: ended.clock,
                utc_offset_minutes: there.offset().local_minus_utc() / 60,
            };
            assert_eq!(
                recording_times(began, ended),
                known.then_some(times),
                "{case}"
            );
        }
    }

    fn finalized(samples: Vec<f32>) -> RecordingResult {
        let dir = tempfile::tempdir().unwrap();
        let info = session_info();
        let audio = captured(dir.path(), &info, &samples, 16_000, 480, true);
        let result =
            finalize_recording(info, StopReason::Completed, audio, 16_000, 300, Utc::now())
                .unwrap();
        assert_eq!(result.status, RecordingResultStatus::Completed);
        result
    }

    /// Every way a recording ends, and what it leaves on disk: a cancel and
    /// a recording too short to keep leave nothing, at once; the others
    /// leave `<session>.wav` and nothing else.
    #[test]
    fn each_stop_leaves_the_file_it_always_did() {
        let cases = [
            (
                StopReason::Completed,
                2_000,
                RecordingResultStatus::Completed,
                true,
            ),
            (
                StopReason::Timeout,
                2_000,
                RecordingResultStatus::TimedOut,
                true,
            ),
            (
                StopReason::Disconnected,
                2_000,
                RecordingResultStatus::Completed,
                true,
            ),
            (
                StopReason::Cancelled,
                2_000,
                RecordingResultStatus::Cancelled,
                false,
            ),
            (
                StopReason::Completed,
                100,
                RecordingResultStatus::TooShort,
                false,
            ),
            (
                StopReason::Disconnected,
                100,
                RecordingResultStatus::TooShort,
                false,
            ),
        ];
        for (reason, ms, status, saved) in cases {
            let dir = tempfile::tempdir().unwrap();
            let info = session_info();
            let session = info.session_id.clone();
            // Half a second of silence first (trimmed), when there is room.
            let lead = if ms > 1_000 { 500 } else { 0 };
            let mut samples = silence(48 * lead);
            samples.extend(speech(48 * ms));
            let audio = captured(dir.path(), &info, &samples, 48_000, 480, true);
            let result = finalize_recording(info, reason, audio, 48_000, 300, Utc::now()).unwrap();
            assert_eq!(result.status, status, "{reason:?} after {ms} ms");
            assert_eq!(result.disconnected, reason == StopReason::Disconnected);
            assert_eq!(result.duration_ms, (lead + ms) as u64);
            let mut files: Vec<String> = fs::read_dir(dir.path())
                .unwrap()
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect();
            files.sort();
            if saved {
                let wav = format!("{session}.wav");
                // With its marker, until the dictation's result is out.
                assert_eq!(
                    files,
                    [format!("{session}.pending"), wav.clone()],
                    "{reason:?}"
                );
                assert_eq!(
                    result.wav_path,
                    Some(dir.path().join(&wav).to_string_lossy().into_owned())
                );
                assert_eq!(
                    result.bytes_written,
                    Some(fs::metadata(dir.path().join(&wav)).unwrap().len())
                );
            } else {
                assert!(files.is_empty(), "{reason:?} after {ms} ms: {files:?}");
                assert_eq!(result.wav_path, None);
            }
        }
    }

    #[test]
    fn a_recording_of_exact_zeros_is_marked_digital_silence() {
        assert!(finalized(vec![0.0; 16_000 * 2]).digital_silence);
    }

    #[test]
    fn leading_zeros_then_speech_are_transcribed_as_usual() {
        // Two seconds of exact zeros (a Bluetooth profile switch, a noise
        // gate, a pause), then speech: kept whole and transcribed.
        let mut samples = vec![0.0; 16_000 * 2];
        samples.extend(speech(16_000));
        let result = finalized(samples);
        assert!(!result.digital_silence);
        assert!(result.wav_path.is_some());
    }

    #[test]
    fn a_quiet_room_is_not_digital_silence() {
        let room: Vec<f32> = (0..16_000 * 2)
            .map(|index| if index % 2 == 0 { 3e-5 } else { -3e-5 })
            .collect();
        assert!(!finalized(room).digital_silence);
    }

    #[test]
    fn digital_silence_never_reaches_the_windows() {
        let mut result = finalized(vec![0.0; 16_000]);
        result.digital_silence = true;
        let payload = serde_json::to_value(&result).unwrap();
        assert!(payload.get("digitalSilence").is_none());
    }

    #[test]
    fn a_stream_that_ends_first_keeps_the_stop_reason() {
        for reason in [
            StopReason::Cancelled,
            StopReason::Timeout,
            StopReason::Disconnected,
            StopReason::Completed,
        ] {
            let (control_tx, control_rx) = unbounded();
            control_tx.send(WorkerControl::Stop(reason)).unwrap();
            assert_eq!(stop_reason_after_stream_end(&control_rx), reason);
        }

        // The session went away without a stop: finalize what was captured.
        let (control_tx, control_rx) = unbounded::<WorkerControl>();
        drop(control_tx);
        assert_eq!(
            stop_reason_after_stream_end(&control_rx),
            StopReason::Completed
        );
    }

    #[test]
    fn uses_the_selected_microphone_when_connected() {
        let (a, b) = (mic("a", true), mic("b", false));
        assert_eq!(choose_input_index(&[&a, &b], Some("b")), Some((1, false)));
        // Matching by display name also counts as the selected mic.
        assert_eq!(
            choose_input_index(&[&a, &b], Some("b name")),
            Some((1, false))
        );
    }

    #[test]
    fn falls_back_to_the_default_when_the_selected_mic_is_missing() {
        let (a, b) = (mic("a", false), mic("b", true));
        assert_eq!(
            choose_input_index(&[&a, &b], Some("headset")),
            Some((1, true))
        );
    }

    #[test]
    fn a_missing_microphone_is_logged_once_until_it_is_back() {
        let mut service = AudioService::new(std::env::temp_dir());
        // The first fallback is logged even with no saved choice.
        service.note_fallback(None);
        assert_eq!(service.fallback_logged.as_deref(), Some("None"));
        service.note_fallback(Some("usb-mic"));
        assert_eq!(
            service.fallback_logged.as_deref(),
            Some("Some(\"usb-mic\")")
        );
    }

    #[test]
    fn falls_back_to_the_first_device_without_a_default() {
        let (a, b) = (mic("a", false), mic("b", false));
        assert_eq!(
            choose_input_index(&[&a, &b], Some("headset")),
            Some((0, true))
        );
        assert_eq!(choose_input_index(&[&a, &b], None), Some((0, false)));
    }

    #[test]
    fn no_devices_means_no_choice() {
        assert_eq!(choose_input_index(&[], Some("headset")), None);
        assert_eq!(choose_input_index(&[], None), None);
    }

    use super::*;

    #[test]
    fn a_failed_stop_tells_the_sound_player_the_recording_ended() {
        let notices = || {
            crate::sounds::tests::RECORDING_ENDED_NOTICES.load(std::sync::atomic::Ordering::SeqCst)
        };
        let before = notices();
        let failed = finished_recording(Ok(Err(CommandError::new("disk_full", "Disk full."))));
        assert_eq!(failed.unwrap_err().code, "disk_full");
        assert_eq!(notices(), before + 1);

        let panicked = finished_recording(Err(Box::new("worker panic")));
        assert_eq!(panicked.unwrap_err().code, "recording_failed");
        assert_eq!(notices(), before + 2);
    }

    #[test]
    fn chunked_resampling_matches_one_shot_resampling() {
        use rubato::{
            Resampler, SincFixedIn, SincInterpolationParameters, SincInterpolationType,
            WindowFunction,
        };

        // A 220 Hz tone at 48 kHz, 2.5 s long: not a whole number of chunks.
        let tone = |i: usize, rate: f32| {
            (2.0 * std::f32::consts::PI * 220.0 * i as f32 / rate).sin() * 0.5
        };
        let source: Vec<f32> = (0..120_000).map(|i| tone(i, 48_000.0)).collect();

        // What the resampler gives when handed the whole recording at once
        // (how it was used before chunking).
        let params = SincInterpolationParameters {
            sinc_len: 128,
            f_cutoff: 0.95,
            interpolation: SincInterpolationType::Linear,
            oversampling_factor: 128,
            window: WindowFunction::BlackmanHarris2,
        };
        let mut one_shot = SincFixedIn::<f32>::new(1.0 / 3.0, 1.0, params, source.len(), 1)
            .unwrap()
            .process(std::slice::from_ref(&source), None)
            .unwrap()
            .remove(0);
        one_shot.truncate(39_900);

        let resampled = normalize_to_whisper_wav_samples(source, 48_000);
        assert_eq!(resampled.len(), 40_000);
        assert_eq!(&resampled[..one_shot.len()], one_shot.as_slice());
        // The end is flushed through the filter instead of padded with zeros.
        let tail = &resampled[39_950..];
        for (offset, sample) in tail.iter().enumerate() {
            let expected = tone(39_950 + offset, 16_000.0);
            assert!(
                (sample - expected).abs() < 0.05,
                "tail {offset}: {sample} vs {expected}"
            );
        }
    }

    #[test]
    fn normalizing_16_khz_audio_only_clamps() {
        let resampled = normalize_to_whisper_wav_samples(vec![0.25, 1.5, -2.0], 16_000);
        assert_eq!(resampled, vec![0.25, 1.0, -1.0]);
    }

    /// 1 kHz keeps the policy tests readable: one sample is one millisecond.
    const POLICY_RATE: u32 = 1_000;

    fn limits(silence_from_start: bool) -> StopLimits {
        StopLimits {
            silence_ms: Some(60_000),
            silence_from_start,
            long_recording_ms: 600_000,
            ceiling_ms: 1_800_000,
        }
    }

    /// Feeds `ms` of audio in 100 ms chunks and returns the first signal with
    /// the elapsed time (ms since the start of the recording) it fired at.
    fn run(policy: &mut StopPolicy, level: f32, ms: usize) -> Option<(StopSignal, u64)> {
        for _ in 0..ms / 100 {
            if let Some(signal) = policy.observe(&vec![level; 100]) {
                return Some((signal, duration_ms(policy.elapsed_samples, POLICY_RATE)));
            }
        }
        None
    }

    const TALK: f32 = 0.5;
    const QUIET: f32 = 0.0;

    #[test]
    fn talking_through_the_long_recording_point_keeps_recording() {
        for silence_from_start in [true, false] {
            let mut policy = StopPolicy::new(limits(silence_from_start), POLICY_RATE);
            // 20 minutes of talking with 30 s pauses: never stops.
            for _ in 0..20 {
                assert_eq!(run(&mut policy, TALK, 30_000), None);
                assert_eq!(run(&mut policy, QUIET, 30_000), None);
            }
        }
    }

    #[test]
    fn toggle_silence_auto_stop_is_unchanged_before_the_point() {
        let mut policy = StopPolicy::new(limits(true), POLICY_RATE);
        // Silence before any speech never stops a toggle recording early.
        assert_eq!(run(&mut policy, QUIET, 120_000), None);
        assert_eq!(run(&mut policy, TALK, 5_000), None);
        assert_eq!(
            run(&mut policy, QUIET, 61_000),
            Some((StopSignal::Silence, 185_000))
        );
    }

    #[test]
    fn hold_to_talk_never_stops_on_silence_before_the_point() {
        let mut policy = StopPolicy::new(limits(false), POLICY_RATE);
        assert_eq!(run(&mut policy, TALK, 5_000), None);
        assert_eq!(run(&mut policy, QUIET, 500_000), None);
    }

    #[test]
    fn a_pause_past_the_point_stops_after_the_silence_window() {
        for silence_from_start in [true, false] {
            let mut policy = StopPolicy::new(limits(silence_from_start), POLICY_RATE);
            // Talking up to 11 minutes, then a pause: stops 60 s into it.
            assert_eq!(run(&mut policy, TALK, 660_000), None);
            let expected = if silence_from_start {
                StopSignal::Silence
            } else {
                StopSignal::LongRecordingSilence
            };
            assert_eq!(run(&mut policy, QUIET, 61_000), Some((expected, 720_000)));
        }
    }

    #[test]
    fn a_stuck_hold_key_on_silence_ends_at_the_point() {
        // Nothing was ever said: the silence run already covers the window
        // when the point arrives, so it stops right there.
        let mut policy = StopPolicy::new(limits(false), POLICY_RATE);
        assert_eq!(
            run(&mut policy, QUIET, 700_000),
            Some((StopSignal::LongRecordingSilence, 600_000))
        );
        // Same for a forgotten toggle recording that never heard speech.
        let mut policy = StopPolicy::new(limits(true), POLICY_RATE);
        assert_eq!(
            run(&mut policy, QUIET, 700_000),
            Some((StopSignal::LongRecordingSilence, 600_000))
        );
    }

    #[test]
    fn the_ceiling_stops_even_mid_sentence() {
        for silence_from_start in [true, false] {
            let mut policy = StopPolicy::new(limits(silence_from_start), POLICY_RATE);
            assert_eq!(
                run(&mut policy, TALK, 2_000_000),
                Some((StopSignal::Ceiling, 1_800_000))
            );
        }
    }

    #[test]
    fn with_silence_auto_stop_off_only_the_ceiling_stops() {
        let mut limits = limits(false);
        limits.silence_ms = None;
        let mut policy = StopPolicy::new(limits, POLICY_RATE);
        assert_eq!(run(&mut policy, QUIET, 1_700_000), None);
        assert_eq!(
            run(&mut policy, QUIET, 200_000),
            Some((StopSignal::Ceiling, 1_800_000))
        );
    }

    #[test]
    fn room_noise_breaks_the_silence_run() {
        // Between the silence and speech thresholds: not silent, so the
        // silence rule never fires, and the ceiling still does.
        let mut policy = StopPolicy::new(limits(false), POLICY_RATE);
        assert_eq!(
            run(&mut policy, 0.02, 2_000_000),
            Some((StopSignal::Ceiling, 1_800_000))
        );
    }

    #[test]
    fn the_policy_fires_once() {
        let mut policy = StopPolicy::new(limits(false), POLICY_RATE);
        assert!(run(&mut policy, QUIET, 700_000).is_some());
        assert_eq!(run(&mut policy, QUIET, 3_000_000), None);
    }

    #[test]
    fn limits_follow_the_settings_and_the_start_kind() {
        let settings = AppSettings::default();
        let toggle = StopLimits::for_recording(&settings, None, false, true);
        assert_eq!(
            toggle,
            StopLimits {
                silence_ms: Some(60_000),
                silence_from_start: true,
                long_recording_ms: 600_000,
                ceiling_ms: 1_800_000,
            }
        );
        let hold = StopLimits::for_recording(&settings, None, false, false);
        assert!(!hold.silence_from_start);
        assert_eq!(hold.silence_ms, Some(60_000));

        let off = AppSettings {
            silence_auto_stop_enabled: false,
            ..AppSettings::default()
        };
        assert_eq!(
            StopLimits::for_recording(&off, None, false, true).silence_ms,
            None
        );

        // A test clip: fixed length, no silence rule.
        let clip = StopLimits::for_recording(&settings, Some(4_000), true, false);
        assert_eq!(clip.silence_ms, None);
        assert_eq!(clip.ceiling_ms, 4_000);
        assert_eq!(clip.long_recording_ms, 4_000);
    }

    /// One microphone on a two or four input interface keeps its level; a
    /// stereo microphone is averaged as before, whichever side is louder.
    #[test]
    fn a_silent_channel_does_not_lower_the_level() {
        let voice = |index: usize| 0.4 * (index as f32 * 0.05).sin();
        // An unused input: its own faint noise.
        let unused = |index: usize| if index.is_multiple_of(2) { 1e-4 } else { -1e-4 };
        for channels in [2, 4] {
            for used in 0..channels {
                let mut downmix = Downmix::new(channels);
                let data: Vec<f32> = (0..480 * channels)
                    .map(|at| match at % channels {
                        channel if channel == used => voice(at / channels),
                        _ => unused(at / channels),
                    })
                    .collect();
                let mono = downmix.mix(&data, |sample| sample);
                assert_eq!(mono.len(), 480);
                assert!((0..480).all(|index| mono[index] == voice(index)));
            }
        }
        let mut downmix = Downmix::new(2);
        let stereo: Vec<f32> = (0..480)
            .flat_map(|index| [voice(index), 0.5 * voice(index)])
            .collect();
        let mono = downmix.mix(&stereo, |sample| sample);
        assert!((0..480).all(|index| (mono[index] - 0.75 * voice(index)).abs() < 1e-6));
        // Silence stays exact silence (a muted microphone is told by it).
        let mut downmix = Downmix::new(2);
        assert_eq!(downmix.mix(&[0.0_f32; 8], |sample| sample), [0.0; 4]);
        assert_eq!(Downmix::new(1).mix(&[0.25_f32, -0.5], |s| s), [0.25, -0.5]);
    }

    /// A buffer of 10 ms: its first sample was heard 35 ms before it
    /// arrived, so its last one 25 ms before. A device clock that can't be
    /// right is not used.
    #[test]
    fn a_buffer_is_placed_by_the_devices_clock_when_it_makes_sense() {
        let now = Instant::now();
        let ms = Duration::from_millis;
        let ago = |first| now - last_sample_heard(now, first, ms(10));
        assert_eq!(ago(Some(ms(35))), ms(25));
        assert_eq!(ago(Some(ms(4))), ms(0));
        assert_eq!(ago(Some(ms(40_000_000))), ms(0));
        assert_eq!(ago(None), ms(0));
    }

    #[test]
    fn duration_uses_source_sample_rate() {
        assert_eq!(duration_ms(4_800, 48_000), 100);
        assert_eq!(duration_ms(16_000, 16_000), 1_000);
    }

    fn silence(samples: usize) -> Vec<f32> {
        vec![0.0; samples]
    }

    fn speech(samples: usize) -> Vec<f32> {
        vec![0.5; samples]
    }

    const TEST_SAMPLE_RATE: u32 = 16_000;
    /// 300 ms of padding at 16 kHz.
    const PADDING_SAMPLES: usize = 4_800;

    #[test]
    fn trims_leading_and_trailing_silence_keeping_padding() {
        // 1 s silence + 0.5 s speech + 1 s silence at 16 kHz.
        let mut samples = silence(16_000);
        samples.extend(speech(8_000));
        samples.extend(silence(16_000));

        let trimmed = trim_silence(samples.clone(), TEST_SAMPLE_RATE, true);

        let expected_start = 16_000 - PADDING_SAMPLES;
        let expected_end = 24_000 + PADDING_SAMPLES;
        assert_eq!(trimmed, samples[expected_start..expected_end].to_vec());
        assert_eq!(trimmed.len(), 8_000 + 2 * PADDING_SAMPLES);
    }

    #[test]
    fn trim_returns_all_silence_unchanged() {
        let samples = silence(32_000);

        let trimmed = trim_silence(samples.clone(), TEST_SAMPLE_RATE, true);

        assert_eq!(trimmed, samples);
    }

    #[test]
    fn chunk_rms_handles_empty_and_constant_signals() {
        assert_eq!(chunk_rms(&[]), 0.0);
        assert!((chunk_rms(&[0.5; 64]) - 0.5).abs() < 1e-6);
        assert!(chunk_rms(&[0.0; 64]) < SILENCE_RMS_THRESHOLD);
    }

    #[test]
    fn wav_has_speech_distinguishes_silence_from_speech() {
        // A silent clip → no speech (so transcription is skipped).
        let silent = std::env::temp_dir().join(format!("scribe-silent-{}.wav", Uuid::new_v4()));
        write_wav(&silent, &vec![0.0_f32; 16_000]).unwrap();
        assert!(
            !wav_has_speech(&silent),
            "all-silence WAV must report no speech"
        );
        let _ = fs::remove_file(&silent);

        // A loud clip (well above AUTO_STOP_SPEECH_RMS) → speech present.
        let loud = std::env::temp_dir().join(format!("scribe-loud-{}.wav", Uuid::new_v4()));
        write_wav(&loud, &vec![0.5_f32; 16_000]).unwrap();
        assert!(wav_has_speech(&loud), "loud WAV must report speech");
        let _ = fs::remove_file(&loud);

        // A missing file fails open (true) so real audio is never dropped.
        assert!(wav_has_speech(std::path::Path::new("/no/such/scribe.wav")));
    }

    // The recording paths on the engine's parts: the events each one sends,
    // in order, with no microphone, output device or model.

    use crate::dictation_state::test_parts::Fixture;
    use serde_json::json;

    #[test]
    fn a_start_refused_for_an_off_microphone_is_announced_once() {
        for off in [MicOff::Muted, MicOff::DesktopAppsBlocked, MicOff::Missing] {
            let fixture = Fixture::new();
            crate::sounds::tests::take_played();
            let error = announce_mic_off::<()>(fixture.parts(), Err(off.error())).unwrap_err();
            assert_eq!(error.code, off.code(), "the caller still gets the error");
            assert_eq!(
                crate::sounds::tests::take_played(),
                [crate::sounds::Cue::Error]
            );
            let sent = fixture.sent();
            assert_eq!(sent.len(), 1, "{off:?}: {sent:?}");
            assert_eq!(sent[0].0, "scribe:microphone-off");
            assert_eq!(sent[0].1["message"], off.message());
        }
        // The device lookup's own "no microphone" error is announced too.
        assert_eq!(
            MicOff::from_code(&no_microphone().code),
            Some(MicOff::Missing)
        );
    }

    #[test]
    fn other_start_results_pass_through_silently() {
        let fixture = Fixture::new();
        crate::sounds::tests::take_played();
        assert_eq!(announce_mic_off(fixture.parts(), Ok(7)).unwrap(), 7);
        let error = CommandError::new("recording_failed", "The stream broke.");
        assert_eq!(
            announce_mic_off::<()>(fixture.parts(), Err(error))
                .unwrap_err()
                .code,
            "recording_failed"
        );
        assert!(crate::sounds::tests::take_played().is_empty());
        assert!(fixture.sent().is_empty());
    }

    #[test]
    fn a_stop_with_no_recording_goes_back_to_idle_and_says_why() {
        let fixture = Fixture::new();
        fixture.drive(&[AppEvent::StartRecording]);
        // The stop that ended the recording already chose where it pastes;
        // a stop that finds nothing to end leaves that alone.
        let chosen = StopTarget::App(crate::output::PasteTarget {
            window: 0x10,
            process_id: 100,
        });
        fixture.backend.set_paste_target(Some(chosen));
        *fixture.backend.test_foreground.lock().unwrap() =
            vec![StopTarget::App(crate::output::PasteTarget {
                window: 0x20,
                process_id: 200,
            })];

        let error =
            stop_recording_with_reason(fixture.parts(), StopReason::Completed, None).unwrap_err();

        assert_eq!(fixture.backend.take_paste_target(), Some(chosen));
        assert_eq!(error.code, "recording_not_active");
        // Stopping, then Idle (never stranded in Stopping), and no
        // recording-stopped event or stop cue for a recording that is gone.
        assert_eq!(fixture.published_states(), ["Stopping", "Idle"]);
        assert_eq!(fixture.sent().len(), 2);
        assert_eq!(fixture.status(), AppStatus::Idle);
    }

    #[test]
    fn a_cancel_with_no_recording_still_leaves_recording() {
        let fixture = Fixture::new();
        fixture.drive(&[AppEvent::StartRecording]);

        cancel_recording_on(fixture.parts(), Closing::No).unwrap();
        assert_eq!(fixture.published_states(), ["Idle"]);
        assert_eq!(fixture.sent().len(), 1);

        // Nothing to cancel and nothing recording: nothing is sent.
        cancel_recording_on(fixture.parts(), Closing::No).unwrap();
        assert_eq!(fixture.sent().len(), 1);
    }

    #[test]
    fn a_timeout_for_a_recording_that_already_ended_does_nothing() {
        let fixture = Fixture::new();
        fixture.drive(&[AppEvent::StartRecording]);

        let result = stop_timed_out_recording(fixture.parts(), "an-earlier-session").unwrap();

        assert!(result.is_none());
        assert!(fixture.sent().is_empty());
        assert_eq!(fixture.status(), AppStatus::Recording);
    }

    #[test]
    fn recording_errors_and_levels_go_to_the_host_with_todays_payloads() {
        let fixture = Fixture::new();
        let host = fixture.host.as_ref();

        emit_recording_error(
            host,
            CommandError::new("microphone_unavailable", "The mic went away."),
        );
        let mut last_level_emit = Instant::now()
            .checked_sub(LEVEL_EVENT_INTERVAL)
            .unwrap_or_else(Instant::now);
        maybe_emit_level(host, "session-1", &[0.5, -0.5], &mut last_level_emit);
        // Inside the level interval: not sent.
        maybe_emit_level(host, "session-1", &[0.9], &mut last_level_emit);

        assert_eq!(
            fixture.sent(),
            [
                (
                    "audio://recording-error",
                    json!({"code": "microphone_unavailable", "message": "The mic went away."})
                ),
                (
                    "audio://level",
                    json!({"sessionId": "session-1", "level": 0.5, "peak": 0.5, "rms": 0.5})
                ),
            ]
        );
    }

    #[test]
    fn playing_the_test_clip_before_recording_one_says_so() {
        let fixture = Fixture::new();
        let error = test_clip_audio(&fixture.backend).unwrap_err();
        assert_eq!(error.code, "no_test_clip");
    }
}

/// The stop's timing: every sample captured before the stop reaches both
/// the saved recording and the live transcript's last segment.
#[cfg(test)]
mod stop_timing {
    use super::*;
    use crate::core::test_core::TestCore;

    /// A common microphone rate, so the sinc resampler is in the path.
    const RATE: u32 = 48_000;
    /// 10 ms, a typical WASAPI buffer.
    const CHUNK: usize = 480;

    fn tone(from: usize, len: usize, amplitude: f32) -> Vec<f32> {
        (from..from + len)
            .map(|index| {
                let t = index as f32 / RATE as f32;
                amplitude * (2.0 * std::f32::consts::PI * 180.0 * t).sin()
            })
            .collect()
    }

    fn room(len: usize) -> Vec<f32> {
        (0..len)
            .map(|index| {
                (((index.wrapping_mul(2_654_435_761) >> 7) % 2_001) as f32 / 1_000.0 - 1.0) * 1e-3
            })
            .collect()
    }

    /// The 16 kHz length of `len` samples at [`RATE`].
    fn at_16k(len: usize) -> usize {
        (len as f64 * TARGET_SAMPLE_RATE as f64 / RATE as f64).round() as usize
    }

    fn rms_i16(samples: &[i16]) -> f32 {
        let floats: Vec<f32> = samples
            .iter()
            .map(|sample| *sample as f32 / i16::MAX as f32)
            .collect();
        chunk_rms(&floats)
    }

    /// Runs the recording worker as the audio service does, with a live
    /// link: `audio` arrives in 10 ms buffers, then the stream goes and the
    /// stop is sent. The saved WAV's samples and the live segments.
    fn record(audio: &[f32], chunk: usize) -> (Vec<i16>, Vec<Vec<i16>>) {
        let test = TestCore::new();
        test.host.forget_level_events();
        let temp_dir = test.dir.path().join("cache").join("recordings");
        fs::create_dir_all(&temp_dir).unwrap();
        let info = RecordingSessionInfo {
            session_id: format!("timing-{}", Uuid::new_v4()),
            microphone_id: "probe".into(),
            microphone_name: "Probe".into(),
            sample_rate: RATE,
            channels: 1,
            started_at: Utc::now(),
            max_duration_ms: 3_600_000,
            is_test_clip: false,
            is_note: false,
            is_transform: false,
            microphone_fallback: false,
        };
        let limits = StopLimits {
            silence_ms: None,
            silence_from_start: false,
            long_recording_ms: 3_600_000,
            ceiling_ms: 3_600_000,
        };
        let live = LiveSetup {
            watched: false,
            memory: None,
            device_id: "probe".into(),
            start_cue_played: Arc::new(AtomicBool::new(true)),
            requested: None,
            began: Moment::now(),
            no_audio: mic_check::NoAudioLimits::default(),
            heard: Heard::default(),
        };
        let (link, sent) =
            crate::incremental::test_link(&temp_dir, &info.session_id, RATE, Some(3_000), 25_000);
        let (chunk_tx, chunk_rx) = unbounded::<AudioChunk>();
        let (control_tx, control_rx) = unbounded::<WorkerControl>();
        let core = test.core.clone();
        let worker = thread::spawn(move || {
            recording_worker(
                core,
                info,
                chunk_rx,
                control_rx,
                temp_dir,
                RATE,
                300,
                true,
                limits,
                Some(link),
                live,
                StopClock::default(),
            )
        });
        for samples in audio.chunks(chunk) {
            chunk_tx.send(AudioChunk::new(samples.to_vec())).unwrap();
        }
        // As `finish_session` does: the stream goes, then the reason.
        drop(chunk_tx);
        control_tx
            .send(WorkerControl::Stop(StopReason::Completed))
            .unwrap();
        let result = worker.join().unwrap().unwrap();
        let wav = result.wav_path.expect("a saved recording");
        let saved = hound::WavReader::open(&wav)
            .unwrap()
            .into_samples::<i16>()
            .map(Result::unwrap)
            .collect();
        let segments = sent();
        test.core.shutdown();
        (saved, segments)
    }

    /// The person is still talking at the stop: the last buffer before it
    /// is speech. All of it is in the WAV, to its last sample, and in the
    /// live transcript's last segment.
    #[test]
    fn every_sample_before_the_stop_reaches_the_wav_and_the_last_segment() {
        for chunk in [CHUNK, 441, 1_000, 4_096 + 7] {
            let quiet = RATE as usize / 2;
            let talking = 2 * RATE as usize + 123;
            let mut audio = room(quiet);
            audio.extend(tone(quiet, talking, 0.3));
            let (saved, segments) = record(&audio, chunk);

            // The leading quiet is trimmed to the 300 ms padding (to the
            // 20 ms window), the end is kept whole.
            let window = RATE as usize / 50;
            let start = (quiet / window) * window - RATE as usize * 3 / 10;
            let kept = audio.len() - start;
            let expected = at_16k(kept);
            assert_eq!(saved.len(), expected, "chunk {chunk}: the WAV's length");
            // Its last 10 ms is the speech, at its level: the reference is
            // the same audio converted by straight interpolation, which has
            // no filter delay.
            let reference = resample_linear(&audio[start..], RATE, TARGET_SAMPLE_RATE);
            let reference_rms = chunk_rms(&reference[reference.len() - 160..]);
            let end_rms = rms_i16(&saved[saved.len() - 160..]);
            assert!(
                end_rms > reference_rms * 0.95,
                "chunk {chunk}: the WAV's last 10 ms: {end_rms} against {reference_rms}"
            );
            let last_ms = rms_i16(&saved[saved.len() - 16..]);
            let reference_last = chunk_rms(&reference[reference.len() - 16..]);
            assert!(
                last_ms > reference_last * 0.6,
                "chunk {chunk}: the WAV's last 1 ms: {last_ms} against {reference_last}"
            );

            // The live transcript: one segment, the speech from its first
            // buffer with sound to the stop, then the pad of silence.
            assert_eq!(segments.len(), 1, "chunk {chunk}");
            let segment = &segments[0];
            let pad = TARGET_SAMPLE_RATE as usize * 300 / 1_000;
            let speech = &segment[..segment.len() - pad];
            assert!(segment[segment.len() - pad..].iter().all(|s| *s == 0));
            let first_sound = (quiet / chunk) * chunk;
            // And the lead-in before that buffer.
            let lead = (RATE as usize * 3 / 10).min(first_sound);
            let tail = audio.len() - first_sound + lead;
            assert_eq!(
                speech.len(),
                at_16k(tail),
                "chunk {chunk}: the last segment's length"
            );
            let end_rms = rms_i16(&speech[speech.len() - 160..]);
            assert!(
                end_rms > reference_rms * 0.95,
                "chunk {chunk}: the last segment's last 10 ms: {end_rms} against {reference_rms}"
            );
        }
    }

    /// Where the sinc resampler puts an impulse: its output must be aligned
    /// with its input, or the end of every recording is cut by the delay.
    #[test]
    fn the_resampler_does_not_delay_its_output() {
        for at in [10_000usize, 47_999, 96_000 - 300] {
            let mut audio = vec![0.0_f32; 96_000];
            audio[at] = 1.0;
            let out = normalize_to_whisper_wav_samples(audio, RATE);
            let peak = out
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
                .unwrap()
                .0;
            let expected = at / 3;
            assert!(
                peak.abs_diff(expected) <= 1,
                "impulse at {at} (16 kHz {expected}) came out at {peak}"
            );
        }
    }
}

/// The owner's report: memory grew about 10 MB a minute while he talked (a
/// 48 kHz microphone, 11 minutes). The recording worker is fed minutes of
/// synthetic 48 kHz audio faster than real time, with no microphone, and
/// the test binary's counting allocator (`test_heap`) says how much more the
/// process held at its peak, start to stop included. Each length runs in a
/// test process of its own, so no other test's allocations are counted.
#[cfg(test)]
mod recording_memory {
    use super::*;
    use crate::core::test_core::TestCore;

    const PROBE_SECONDS: &str = "SCRIBE_RECORDING_MEMORY_PROBE_SECONDS";
    /// `<from>,<for>`: the disk stops answering at second `from` of the
    /// recording, for `for` seconds of audio.
    const PROBE_FREEZE: &str = "SCRIBE_RECORDING_MEMORY_PROBE_FREEZE";
    const RATE: u32 = 48_000;
    /// 10 ms, a typical WASAPI buffer.
    const CHUNK: usize = 480;
    /// What a recording holds once the writer has caught up, at most (about
    /// 2.2 MB, the test host's records included): the probe waits for it
    /// before the stop.
    const SETTLED: usize = 4 * 1_024 * 1_024;

    /// The synthetic talker: a minute of 4 s phrases with 1 s pauses, then an
    /// 8 s pause, again and again. Quiet stretches are a quiet room (about
    /// -60 dBFS), never exact zeros.
    fn sample(index: usize) -> f32 {
        let second = (index / RATE as usize) % 60;
        let talking = second < 52 && (index / RATE as usize) % 5 != 4;
        let noise = ((index.wrapping_mul(2_654_435_761) >> 7) % 2_001) as f32 / 1_000.0 - 1.0;
        if talking {
            let t = index as f32 / RATE as f32;
            0.3 * (2.0 * std::f32::consts::PI * 180.0 * t).sin() + 1e-3 * noise
        } else {
            1e-3 * noise
        }
    }

    /// What a probe measured, in bytes held above what the process held
    /// before the start.
    #[derive(Debug, Default)]
    struct Probe {
        /// The most held, start to stop.
        peak: usize,
        duration_ms: u64,
        /// The samples the WAV holds.
        saved: u32,
        /// Held just before a frozen disk came back (0 without a freeze).
        frozen: usize,
        /// Held once all the audio was sent and the writer caught up.
        settled: usize,
        /// The WAV's SHA-256.
        wav: String,
    }

    /// Records `seconds` of the synthetic talker, the disk stopping for
    /// `freeze` (from, for) seconds of it.
    fn record(seconds: usize, freeze: Option<(usize, usize)>) -> Probe {
        use sha2::Digest;

        let test = TestCore::new();
        // The test host keeps every event: the level meter's would grow
        // with the time the probe takes, not with what the engine holds.
        test.host.forget_level_events();
        let folder = if freeze.is_some() {
            crate::recording_file::tests::SIMULATE_FROZEN_DISK
        } else {
            "recordings"
        };
        let temp_dir = test.dir.path().join("cache").join(folder);
        fs::create_dir_all(&temp_dir).unwrap();
        let switch = temp_dir.join(crate::recording_file::tests::FREEZE_SWITCH);
        let (freeze_at, thaw_at) = freeze.map_or((usize::MAX, usize::MAX), |(from, length)| {
            (from * RATE as usize, (from + length) * RATE as usize)
        });
        let info = RecordingSessionInfo {
            session_id: format!("memory-{}", Uuid::new_v4()),
            microphone_id: "probe".into(),
            microphone_name: "Probe".into(),
            sample_rate: RATE,
            channels: 1,
            started_at: Utc::now(),
            max_duration_ms: 3_600_000,
            is_test_clip: false,
            is_note: false,
            is_transform: false,
            microphone_fallback: false,
        };
        let limits = StopLimits {
            silence_ms: None,
            silence_from_start: false,
            long_recording_ms: 3_600_000,
            ceiling_ms: 3_600_000,
        };
        let live = LiveSetup {
            watched: false,
            memory: None,
            device_id: "probe".into(),
            start_cue_played: Arc::new(AtomicBool::new(true)),
            requested: None,
            began: Moment::now(),
            no_audio: mic_check::NoAudioLimits::default(),
            heard: Heard::default(),
        };
        let (chunk_tx, chunk_rx) = unbounded::<AudioChunk>();
        let (control_tx, control_rx) = unbounded::<WorkerControl>();

        let before = crate::test_heap::live_bytes();
        crate::test_heap::reset_peak();
        let core = test.core.clone();
        let worker = thread::spawn(move || {
            recording_worker(
                core,
                info,
                chunk_rx,
                control_rx,
                temp_dir,
                RATE,
                300,
                true,
                limits,
                None,
                live,
                StopClock::default(),
            )
        });
        let held = || crate::test_heap::live_bytes().saturating_sub(before);
        let mut frozen = 0;
        let total = seconds * RATE as usize;
        let mut index = 0;
        while index < total {
            // As fast as the worker takes it, never queued up ahead. And,
            // outside a freeze, never more than the writer's queue holds:
            // fed this much faster than real time, any moment the writer
            // stood still past `QUEUE_WAIT` (a busy runner, a virus scan)
            // would otherwise let the worker queue past the full queue
            // dozens of seconds of audio in a fraction of a second (a
            // 300 ms stall: 5 MB more at the peak), which a microphone, at
            // its real pace, never sends. What a stalled disk holds is the
            // frozen-disk test's to measure.
            let paced = index < freeze_at || index > thaw_at;
            while chunk_tx.len() > 16
                || (paced
                    && crate::recording_file::tests::newest_writer_queued() + chunk_tx.len() + 1
                        >= crate::recording_file::WRITER_QUEUE)
            {
                thread::yield_now();
            }
            if index == freeze_at {
                fs::write(&switch, b"").unwrap();
            }
            if index == thaw_at {
                // Everything sent while the disk was frozen has reached the
                // worker.
                while !chunk_tx.is_empty() {
                    thread::yield_now();
                }
                frozen = held();
                fs::remove_file(&switch).unwrap();
            }
            let samples = (index..(index + CHUNK).min(total)).map(sample).collect();
            index += CHUNK;
            chunk_tx.send(AudioChunk::new(samples)).unwrap();
        }
        // The writer catches up with what it was sent.
        let deadline = Instant::now() + Duration::from_secs(120);
        let mut settled = held();
        while settled > SETTLED && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
            settled = held();
        }
        // As `AudioService::stop` does: the stream goes, then the reason.
        drop(chunk_tx);
        control_tx
            .send(WorkerControl::Stop(StopReason::Completed))
            .unwrap();
        let result = worker.join().unwrap().unwrap();
        let peak = crate::test_heap::peak_bytes().saturating_sub(before);
        let wav = result.wav_path.as_deref().expect("a saved recording");
        let saved = hound::WavReader::open(wav).unwrap().duration();
        let digest = sha2::Sha256::digest(fs::read(wav).unwrap());
        let wav = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        test.core.shutdown();
        Probe {
            peak,
            duration_ms: result.duration_ms,
            saved,
            frozen,
            settled,
            wav,
        }
    }

    /// Run only by the tests below, in a process of its own.
    #[test]
    #[ignore = "a child process of the recording memory tests"]
    fn probe() {
        let Ok(seconds) = std::env::var(PROBE_SECONDS) else {
            return;
        };
        let freeze = std::env::var(PROBE_FREEZE).ok().map(|freeze| {
            let (from, length) = freeze.split_once(',').unwrap();
            (from.parse().unwrap(), length.parse().unwrap())
        });
        let probe = record(seconds.parse().unwrap(), freeze);
        println!(
            "PROBE peak={} duration_ms={} saved_samples={} frozen={} settled={} wav={}",
            probe.peak, probe.duration_ms, probe.saved, probe.frozen, probe.settled, probe.wav
        );
    }

    fn run_probe(seconds: usize) -> (usize, u64, u32) {
        let probe = run_probe_with(seconds, None);
        (probe.peak, probe.duration_ms, probe.saved)
    }

    fn run_probe_with(seconds: usize, freeze: Option<(usize, usize)>) -> Probe {
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "audio::recording_memory::probe",
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(PROBE_SECONDS, seconds.to_string());
        if let Some((from, length)) = freeze {
            command.env(PROBE_FREEZE, format!("{from},{length}"));
        }
        let output = command.output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success(),
            "the {seconds} s probe failed:\n{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let line = stdout
            .lines()
            .find_map(|line| line.split_once("PROBE ").map(|(_, probe)| probe))
            .unwrap_or_else(|| panic!("no probe line in:\n{stdout}"));
        let text = |name: &str| -> String {
            line.split_whitespace()
                .find_map(|pair| pair.strip_prefix(&format!("{name}=")))
                .unwrap()
                .to_string()
        };
        let field = |name: &str| -> u64 { text(name).parse().unwrap() };
        Probe {
            peak: field("peak") as usize,
            duration_ms: field("duration_ms"),
            saved: field("saved_samples") as u32,
            frozen: field("frozen") as usize,
            settled: field("settled") as usize,
            wav: text("wav"),
        }
    }

    /// The disk stops answering for 30 s in the middle of a 2-minute
    /// recording: the audio waits in memory (30 s at 48 kHz is 5.5 MB),
    /// none of it is lost (the WAV is the one a disk that never stopped
    /// gives, byte for byte), and once the disk is back and the writer has
    /// caught up, memory is back to what a recording holds.
    #[test]
    fn a_frozen_disk_holds_the_audio_in_memory_then_lets_it_go() {
        let plain = run_probe_with(120, None);
        let frozen = run_probe_with(120, Some((30, 30)));
        println!(
            "recording memory with a 30 s freeze: {} KB held at the thaw, {} KB once caught up ({} KB without a freeze); peak {} KB ({} KB)",
            frozen.frozen / 1_024,
            frozen.settled / 1_024,
            plain.settled / 1_024,
            frozen.peak / 1_024,
            plain.peak / 1_024
        );
        assert_eq!(frozen.duration_ms, 120_000);
        assert_eq!(frozen.saved, plain.saved);
        assert_eq!(frozen.wav, plain.wav, "the frozen recording's WAV differs");
        assert!(
            frozen.frozen > 5 * 1_024 * 1_024,
            "the 30 s did not wait in memory ({} KB)",
            frozen.frozen / 1_024
        );
        assert!(
            frozen.settled <= SETTLED && frozen.settled < plain.settled + 1_024 * 1_024,
            "still {} KB held after the writer caught up ({} KB without a freeze)",
            frozen.settled / 1_024,
            plain.settled / 1_024
        );
    }

    #[test]
    fn a_long_recording_keeps_memory_flat() {
        let (short_peak, short_ms, _) = run_probe(30);
        // Two minutes already hold every kind of moment the talker has,
        // the long pause included.
        let (two_peak, two_ms, _) = run_probe(120);
        let (long_peak, long_ms, long_saved) = run_probe(600);
        println!(
            "recording memory: peak over the start: 30 s {} KB, 2 min {} KB, 10 min {} KB",
            short_peak / 1_024,
            two_peak / 1_024,
            long_peak / 1_024
        );
        assert_eq!((short_ms, two_ms, long_ms), (30_000, 120_000, 600_000));
        // The whole 10 minutes were saved: at 16 kHz, less the silence
        // trimmed from the end (the talker ends on a pause).
        assert!(long_saved > 590 * TARGET_SAMPLE_RATE, "{long_saved}");
        // The owner's target: 10 minutes add at most a few MB over 30 s
        // (before, about 150 MB).
        assert!(
            long_peak < short_peak + 3 * 1_024 * 1_024,
            "10 minutes held {} KB more than 30 seconds",
            long_peak.saturating_sub(short_peak) / 1_024
        );
        // And nothing grows with the length: 10 minutes hold what 2 do (to
        // the byte in practice), give or take how full the writer's queue
        // happened to get (the probe keeps it under `WRITER_QUEUE` buffers
        // of 10 ms, 255 x 1,920 bytes, about 0.5 MB, however long the
        // writer stands still; in real time it stays nearly empty). Keeping
        // it all, as before, adds 88 MB, so this still catches that.
        assert!(
            long_peak < two_peak + 1_024 * 1_024,
            "10 minutes held {} KB more than 2 minutes",
            long_peak.saturating_sub(two_peak) / 1_024
        );
    }
}

/// The safety ceiling by the clock, kept by the recording worker's own
/// timed wait (no sleeping thread per recording).
#[cfg(test)]
mod ceiling_by_clock {
    use super::*;
    use crate::core::test_core::TestCore;

    const RATE: u32 = 16_000;

    struct Run {
        test: TestCore,
        chunk_tx: Sender<AudioChunk>,
        control_tx: Sender<WorkerControl>,
        worker: thread::JoinHandle<Result<RecordingResult, CommandError>>,
    }

    /// A recording worker with a `ceiling_ms` ceiling, fed by the test.
    fn start(ceiling_ms: u64) -> Run {
        start_at(ceiling_ms, Moment::now())
    }

    fn start_at(ceiling_ms: u64, began: Moment) -> Run {
        let test = TestCore::new();
        let temp_dir = test.dir.path().join("cache").join("recordings");
        fs::create_dir_all(&temp_dir).unwrap();
        let info = RecordingSessionInfo {
            session_id: format!("ceiling-{}", Uuid::new_v4()),
            microphone_id: "ceiling".into(),
            microphone_name: "Ceiling".into(),
            sample_rate: RATE,
            channels: 1,
            started_at: Utc::now(),
            max_duration_ms: ceiling_ms,
            is_test_clip: false,
            is_note: false,
            is_transform: false,
            microphone_fallback: false,
        };
        let limits = StopLimits {
            silence_ms: None,
            silence_from_start: false,
            long_recording_ms: ceiling_ms,
            ceiling_ms,
        };
        let live = LiveSetup {
            watched: false,
            memory: None,
            device_id: "ceiling".into(),
            start_cue_played: Arc::new(AtomicBool::new(true)),
            requested: None,
            began,
            no_audio: mic_check::NoAudioLimits::default(),
            heard: Heard::default(),
        };
        let (chunk_tx, chunk_rx) = unbounded::<AudioChunk>();
        let (control_tx, control_rx) = unbounded::<WorkerControl>();
        let core = test.core.clone();
        let worker = thread::spawn(move || {
            recording_worker(
                core,
                info,
                chunk_rx,
                control_rx,
                temp_dir,
                RATE,
                0,
                false,
                limits,
                None,
                live,
                StopClock::default(),
            )
        });
        Run {
            test,
            chunk_tx,
            control_tx,
            worker,
        }
    }

    impl Run {
        fn send_ms(&self, ms: usize) {
            for _ in 0..ms / 10 {
                self.chunk_tx
                    .send(AudioChunk::new(vec![0.01; RATE as usize / 100]))
                    .unwrap();
            }
        }

        /// Waits until the worker took everything sent.
        fn taken(&self) {
            let deadline = Instant::now() + Duration::from_secs(20);
            while !self.chunk_tx.is_empty() {
                assert!(Instant::now() < deadline, "the worker took nothing");
                thread::sleep(Duration::from_millis(5));
            }
        }

        fn ceiling_stops(&self) -> usize {
            self.test
                .ran
                .lock()
                .unwrap()
                .iter()
                .filter(|command| command.starts_with("FinishTimedOut"))
                .count()
        }

        fn stop(self) -> usize {
            self.control_tx
                .send(WorkerControl::Stop(StopReason::Cancelled))
                .unwrap();
            let Run { test, worker, .. } = self;
            let _ = worker.join().unwrap();
            let ran = test.ran.lock().unwrap();
            ran.iter()
                .filter(|command| command.starts_with("FinishTimedOut"))
                .count()
        }
    }

    /// The clock was set back 20 seconds in a recording of about 30: its end
    /// still comes after its start, and it has no times.
    #[test]
    fn a_clock_set_back_leaves_the_recording_without_times() {
        for (set_back, known) in [(0, true), (20, false)] {
            let mut began = Moment::now();
            let ago = Duration::from_secs(30);
            began.steady = began.steady.checked_sub(ago).unwrap();
            began.clock -= chrono::Duration::seconds(30 - set_back);
            let run = start_at(60_000, began);
            run.send_ms(400);
            let Run {
                test: _test,
                chunk_tx,
                control_tx,
                worker,
            } = run;
            drop(chunk_tx);
            let stop = WorkerControl::Stop(StopReason::Completed);
            control_tx.send(stop).unwrap();
            let result = worker.join().unwrap().unwrap();
            assert_eq!(result.status, RecordingResultStatus::Completed);
            assert_eq!(result.times.is_some(), known, "{:?}", result.times);
        }
    }

    /// The microphone sends a little, then nothing and no error: the ceiling
    /// (here 300 ms) still ends the recording, through the timed-out path.
    #[test]
    fn fires_when_the_microphone_stops_delivering() {
        let run = start(300);
        run.send_ms(100);
        run.taken();
        let deadline = Instant::now() + Duration::from_secs(20);
        while run.ceiling_stops() == 0 {
            assert!(
                Instant::now() < deadline,
                "no ceiling stop: {:?}",
                run.test.ran.lock().unwrap()
            );
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(run.stop(), 1);
    }

    /// The ceiling reached by counting audio and then by the clock asks for
    /// one stop, not two.
    #[test]
    fn fires_once() {
        let run = start(300);
        // Past the ceiling by the audio's count, at once.
        run.send_ms(400);
        run.taken();
        // And past it by the clock; each buffer after is a turn of the
        // worker's loop, which looks at the clock first.
        thread::sleep(Duration::from_millis(400));
        run.send_ms(10);
        run.taken();
        run.send_ms(10);
        run.taken();
        assert_eq!(run.stop(), 1);
    }
}

/// The hotkey, the dictation worker, the recording pipeline and the
/// announcement, run for real on the engine (`TestCore::with_real_dictation`)
/// with a clip standing in for the microphone, the way the user meets them:
/// press the key, and what is heard and shown when.
#[cfg(test)]
mod live_check_end_to_end {
    use std::{
        path::{Path, PathBuf},
        time::{Duration, Instant},
    };

    use crate::{
        app_state::AppStatus,
        core::test_core::TestCore,
        dictation_worker::{self, DictationCommand, Intent},
        events::CoreEvent,
        host::HostCall,
        output::{PasteTarget, StopTarget},
        sounds::{tests::played_for, Cue},
    };

    const RATE: u32 = 16_000;
    const DEVICE: &str = "fifine";
    /// A stop waits this long for a disk that stands still, and so does a
    /// wait for its end.
    const DISK_STALL_MS: u64 = crate::recording_file::DISK_STALL_LIMIT.as_millis() as u64;

    mod no_sample_lost;

    struct Bench {
        test: TestCore,
        clip: PathBuf,
        since: Instant,
        calls_from: usize,
        events_from: usize,
    }

    impl Bench {
        fn new() -> Self {
            let test = TestCore::with_real_dictation();
            let clip = test.dir.path().join("microphone.wav");
            test.core.backend().audio().unwrap().test_clip = Some(clip.clone());
            let bench = Self {
                test,
                clip,
                since: Instant::now(),
                calls_from: 0,
                events_from: 0,
            };
            bench.download_model();
            bench
        }

        /// The default speech model's file: it must be there for a
        /// recording to start, and is never run.
        fn model_file(&self) -> PathBuf {
            let model = crate::models::catalog_model(crate::models::DEFAULT_MODEL_ID).unwrap();
            crate::model_manager::models_dir(self.test.core.host().as_ref()).join(model.filename)
        }

        fn download_model(&self) {
            let file = self.model_file();
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, b"not a model").unwrap();
        }

        /// What the stand-in microphone sends from the next recording on.
        fn microphone(&self, samples: &[f32], device: Option<&str>) {
            write_wav(&self.clip, samples);
            let named = PathBuf::from(format!("{}.device", self.clip.display()));
            match device {
                Some(device) => std::fs::write(named, device).unwrap(),
                None => {
                    let _ = std::fs::remove_file(named);
                }
            }
        }

        fn unplug_after_the_clip(&self, how: &str) {
            std::fs::write(format!("{}.unplug", self.clip.display()), how).unwrap();
        }

        fn press(&self, intent: Intent) {
            dictation_worker::submit(&self.test.core, intent);
        }

        fn status(&self) -> AppStatus {
            self.test
                .core
                .backend()
                .app_state()
                .unwrap()
                .status()
                .clone()
        }

        fn wait_until(&self, what: &str, timeout_ms: u64, done: impl Fn() -> bool) {
            let deadline = Instant::now() + Duration::from_millis(timeout_ms);
            while !done() {
                assert!(
                    Instant::now() < deadline,
                    "timed out waiting for {what} while {:?}",
                    self.status()
                );
                std::thread::sleep(Duration::from_millis(5));
            }
        }

        fn wait_idle(&self, timeout_ms: u64) {
            self.wait_until("Idle", timeout_ms, || {
                matches!(self.status(), AppStatus::Idle | AppStatus::Ready)
                    && !self.test.core.dictation_worker().has_work()
            });
        }

        /// Waits until the recording was handed on and the worker is done:
        /// Idle, or Error when it went to a speech model, which tests don't
        /// have (so it was kept, not dropped).
        fn wait_settled(&self, timeout_ms: u64) {
            let timeout_ms = timeout_ms + DISK_STALL_MS;
            self.wait_until("the recording to be handed on", timeout_ms, || {
                matches!(
                    self.status(),
                    AppStatus::Idle | AppStatus::Ready | AppStatus::Error
                ) && !self.test.core.dictation_worker().has_work()
            });
        }

        fn wait_recording(&self) {
            self.wait_until("Recording", 2_000, || self.status() == AppStatus::Recording);
        }

        /// Starts counting cues, notifications and events from now.
        fn mark(&mut self) {
            self.since = Instant::now();
            self.calls_from = self.test.host.calls().len();
            self.events_from = self.test.host.events().len();
        }

        /// The cues since [`Bench::mark`], each with ms after it.
        fn cues(&self) -> Vec<(Cue, u128)> {
            played_for(self.test.core.backend())
                .into_iter()
                .filter(|(_, at)| *at >= self.since)
                .map(|(cue, at)| (cue, (at - self.since).as_millis()))
                .collect()
        }

        fn cue_names(&self) -> Vec<Cue> {
            self.cues().into_iter().map(|(cue, _)| cue).collect()
        }

        fn notifications(&self) -> Vec<String> {
            self.test
                .host
                .calls()
                .into_iter()
                .skip(self.calls_from)
                .filter_map(|call| match call {
                    HostCall::Notify { title, .. } => Some(title),
                    _ => None,
                })
                .collect()
        }

        fn events(&self) -> Vec<&'static str> {
            self.test
                .host
                .events()
                .iter()
                .skip(self.events_from)
                .map(CoreEvent::name)
                .collect()
        }

        /// Three short dictations from a working microphone, discarded:
        /// Scribe learns it answers at once.
        fn learn_working_microphone(&self) {
            self.microphone(&room_noise(2_000), Some(DEVICE));
            for _ in 0..crate::mic_check::LEARNED_AFTER {
                self.press(Intent::Toggle);
                self.wait_recording();
                std::thread::sleep(Duration::from_millis(150));
                self.press(Intent::Cancel);
                self.wait_idle(3_000);
            }
            assert!(self
                .test
                .core
                .backend()
                .mic_memory()
                .watches(&format!("e2e-test-audio:{DEVICE}")));
        }
    }

    /// A microphone is often named after its owner. Neither its name nor its
    /// saved id, which can hold the name, is logged.
    #[test]
    fn the_microphones_name_is_not_logged() {
        crate::test_log::start();
        let mut bench = Bench::new();
        bench.clip = bench.test.dir.path().join("Gazelle's headset.wav");
        bench.test.core.backend().audio().unwrap().test_clip = Some(bench.clip.clone());
        bench.microphone(&room_noise(2_000), Some(DEVICE));
        bench.press(Intent::Toggle);
        bench.wait_recording();
        let named = bench.test.core.backend().audio().unwrap();
        let name = named.active.as_ref().unwrap().info.microphone_name.clone();
        drop(named);
        assert!(name.contains("Gazelle"), "{name}");
        bench.press(Intent::Cancel);
        bench.wait_idle(3_000);

        for _ in 0..2 {
            let mut audio = bench.test.core.backend().audio().unwrap();
            audio.note_fallback(Some("cpal:0:Gazelle's old headset"));
        }
        super::emit_recording_error(
            bench.test.host.as_ref(),
            super::microphone_unavailable("The device is in use."),
        );
        assert_eq!(crate::test_log::lines_with("Gazelle"), Vec::<String>::new());
        for said in ["Recording started: session", "is not connected", "in use"] {
            assert!(!crate::test_log::lines_with(said).is_empty(), "{said}");
        }
    }

    fn write_wav(path: &Path, samples: &[f32]) {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: RATE,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(path, spec).unwrap();
        for sample in samples {
            writer
                .write_sample((sample * i16::MAX as f32) as i16)
                .unwrap();
        }
        writer.finalize().unwrap();
    }

    fn zeros(ms: usize) -> Vec<f32> {
        vec![0.0; RATE as usize * ms / 1_000]
    }

    /// A working microphone in a quiet room, about -60 dBFS: a few 16-bit
    /// steps, never exact zeros for long, far below speech.
    fn room_noise(ms: usize) -> Vec<f32> {
        let mut state = 0x1234_5678_u32;
        (0..RATE as usize * ms / 1_000)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                (state as f32 / u32::MAX as f32 * 2.0 - 1.0) * 1e-3
            })
            .collect()
    }

    /// A new install, before any speech model is downloaded: every way to
    /// start a dictation says what is needed instead of recording words that
    /// could only be lost, and once the model is there the next press
    /// records.
    #[test]
    fn a_press_without_a_speech_model_records_nothing_and_says_why() {
        let mut bench = Bench::new();
        std::fs::remove_file(bench.model_file()).unwrap();
        bench.microphone(&room_noise(2_000), None);
        for (n, intent) in [Intent::Toggle, Intent::ToggleNote, Intent::StartHold]
            .into_iter()
            .enumerate()
        {
            bench.mark();
            bench.press(intent);
            bench.wait_until("the reason", 2_000, || {
                bench.events().contains(&"audio://recording-error")
            });
            bench.wait_idle(2_000);
            assert!(!bench.events().contains(&"audio://recording-started"));
            assert_eq!(bench.cue_names(), [Cue::Error]);
            // One notification, not one per press.
            let told: &[&str] = if n == 0 {
                &["Scribe didn't record"]
            } else {
                &[]
            };
            assert_eq!(bench.notifications(), told);
        }
        let errors: Vec<(String, String)> = bench
            .test
            .host
            .events()
            .iter()
            .filter_map(|event| match event {
                CoreEvent::RecordingError(error) => {
                    Some((error.code.clone(), error.message.clone()))
                }
                _ => None,
            })
            .collect();
        let needed = (
            "speech_model_needed".to_string(),
            "Scribe needs a speech model first. Download one on the Models & language page."
                .to_string(),
        );
        assert_eq!(errors, vec![needed; 3]);

        bench.download_model();
        bench.press(Intent::Toggle);
        bench.wait_recording();
        bench.press(Intent::Cancel);
        bench.wait_idle(3_000);
        bench.test.core.shutdown();
    }

    /// The model's file goes while a recording runs: the check is for starts
    /// only, so what was said is kept, never dropped.
    #[test]
    fn a_model_that_goes_while_recording_loses_no_recording() {
        let bench = Bench::new();
        voice_detector_answers(&bench, Ok(Duration::from_secs(1)));
        bench.microphone(&room_noise(3_000), None);
        bench.press(Intent::Toggle);
        bench.wait_recording();
        std::thread::sleep(Duration::from_millis(900));
        std::fs::remove_file(bench.model_file()).unwrap();
        bench.press(Intent::Toggle);
        bench.wait_settled(5_000);
        let failed = bench.test.dir.path().join("data").join("failed");
        assert_eq!(recording_files(&failed).len(), 1);
        bench.test.core.shutdown();
    }

    /// The owner's report: a hardware mute switch on, he presses the toggle
    /// key. Scribe must not play the start cue and record; it must end the
    /// recording by itself within a fraction of a second, play only the
    /// error cue, show one notification, and transcribe nothing.
    #[test]
    fn a_muted_microphone_plays_only_the_error_cue_soon_after_the_press() {
        let mut bench = Bench::new();
        bench.learn_working_microphone();
        bench.microphone(&zeros(5_000), Some(DEVICE));
        bench.mark();

        bench.press(Intent::Toggle);
        bench.wait_until("the error cue", 1_500, || !bench.cues().is_empty());
        bench.wait_idle(1_000);

        let cues = bench.cues();
        assert_eq!(bench.cue_names(), [Cue::Error], "one sound, nothing else");
        assert!(
            cues[0].1 < 1_000,
            "the error cue came {} ms after the press",
            cues[0].1
        );
        assert_eq!(bench.notifications(), ["Scribe can't hear your microphone"]);
        assert!(bench
            .test
            .core
            .backend()
            .last_transcript()
            .unwrap()
            .is_none());
        assert!(!bench.events().contains(&"scribe:dictation-empty"));

        // Pressing again: the error cue again, the same notification is not
        // stacked, and the second press of a toggle doesn't record either.
        bench.press(Intent::Toggle);
        bench.wait_until("the second error cue", 1_500, || bench.cues().len() == 2);
        bench.wait_idle(1_000);
        assert_eq!(bench.cue_names(), [Cue::Error, Cue::Error]);
        assert_eq!(bench.notifications().len(), 1);
    }

    #[test]
    fn hold_to_talk_on_a_muted_microphone_ends_while_held_and_the_release_does_nothing() {
        let mut bench = Bench::new();
        bench.learn_working_microphone();
        bench.microphone(&zeros(5_000), Some(DEVICE));
        bench.mark();

        bench.press(Intent::StartHold);
        bench.wait_until("the error cue", 1_500, || !bench.cues().is_empty());
        bench.wait_idle(1_000);
        std::thread::sleep(Duration::from_millis(300));
        bench.press(Intent::Stop);
        std::thread::sleep(Duration::from_millis(300));
        bench.wait_idle(1_000);

        assert_eq!(bench.cue_names(), [Cue::Error]);
        assert_eq!(bench.notifications(), ["Scribe can't hear your microphone"]);
        assert!(!bench.events().contains(&"scribe:dictation-empty"));
    }

    #[test]
    fn a_working_microphone_hears_the_start_cue_at_its_first_sound_and_keeps_recording() {
        let mut bench = Bench::new();
        bench.learn_working_microphone();
        bench.mark();

        bench.press(Intent::Toggle);
        bench.wait_until("the start cue", 1_000, || !bench.cues().is_empty());
        let cues = bench.cues();
        assert_eq!(cues[0].0, Cue::Start);
        assert!(cues[0].1 < 300, "the start cue waited {} ms", cues[0].1);
        std::thread::sleep(Duration::from_millis(2_500));
        assert_eq!(bench.status(), AppStatus::Recording, "never cut short");
        bench.press(Intent::Cancel);
        bench.wait_idle(3_000);
        assert_eq!(bench.cue_names(), [Cue::Start, Cue::Stop]);
        assert!(bench.notifications().is_empty());
    }

    /// A microphone Scribe hasn't learned (or one with a noise gate) keeps
    /// the old behavior: never cut short, and the check at the stop.
    #[test]
    fn an_unlearned_muted_microphone_is_told_at_the_stop() {
        let mut bench = Bench::new();
        bench.microphone(&zeros(5_000), Some("new-headset"));
        bench.mark();

        bench.press(Intent::Toggle);
        bench.wait_recording();
        std::thread::sleep(Duration::from_millis(1_000));
        assert_eq!(bench.status(), AppStatus::Recording);
        bench.press(Intent::Toggle);
        bench.wait_idle(5_000);

        assert_eq!(bench.cue_names(), [Cue::Start, Cue::Stop, Cue::Error]);
        assert_eq!(bench.notifications(), ["Scribe can't hear your microphone"]);
        assert!(bench
            .test
            .core
            .backend()
            .last_transcript()
            .unwrap()
            .is_none());
    }

    /// A Bluetooth headset switching to its hands-free profile can take
    /// seconds before its first buffer: the 3 s no-audio limit only starts
    /// after the first audio, and a stream that never delivers anything is
    /// given 10 s. Run here with both limits five times shorter.
    #[test]
    fn a_stream_slow_to_start_is_not_lost_at_the_stall_limit() {
        let shipped = crate::mic_check::NoAudioLimits::default();
        assert_eq!(shipped.stalled_after, Duration::from_secs(3));
        assert_eq!(shipped.never_started_after, Duration::from_secs(10));
        let mut bench = Bench::new();
        bench.test.core.backend().audio().unwrap().no_audio = crate::mic_check::NoAudioLimits {
            stalled_after: shipped.stalled_after / 5,
            never_started_after: shipped.never_started_after / 5,
        };
        bench.microphone(&[], None);
        bench.unplug_after_the_clip("stall");
        bench.mark();

        bench.press(Intent::Toggle);
        bench.wait_recording();
        std::thread::sleep(Duration::from_millis(1_000));
        assert_eq!(bench.status(), AppStatus::Recording, "lost too early");
        assert!(!bench.cue_names().contains(&Cue::Error));
        bench.wait_until("the never-started limit", 3_000, || {
            bench.cue_names().contains(&Cue::Error)
        });
        let cues = bench.cues();
        let error = cues.iter().find(|(cue, _)| *cue == Cue::Error).unwrap();
        assert!(
            (1_900..4_000).contains(&error.1),
            "lost after {} ms",
            error.1
        );
        // The notification follows the cue on the dictation worker: wait for
        // the worker to finish before reading it.
        bench.wait_idle(3_000);
        assert_eq!(bench.notifications(), ["Scribe lost your microphone"]);
    }

    /// Two quick presses on a watched microphone that sends nothing yet:
    /// the start cue was still held, so no stop cue plays (never a stop
    /// with no start); the silence is said once, with the error cue.
    #[test]
    fn a_quick_double_press_on_a_watched_microphone_never_plays_a_lone_stop_cue() {
        let mut bench = Bench::new();
        bench.learn_working_microphone();
        let mut audio = zeros(2_000);
        audio.extend(room_noise(1_000));
        bench.microphone(&audio, Some(DEVICE));
        bench.mark();
        bench.press(Intent::Toggle);
        bench.wait_recording();
        bench.press(Intent::Toggle);
        bench.wait_idle(3_000);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(bench.cue_names(), [Cue::Error]);
        assert_eq!(bench.notifications(), ["Scribe can't hear your microphone"]);
    }

    /// Holds the first dictation in Transcribing until the sender is used
    /// (its speech check waits; the clip must be under the speech level).
    fn hold_the_first(bench: &Bench) -> std::sync::mpsc::Sender<()> {
        voice_detector_answers(bench, Ok(Duration::ZERO));
        let (release, released) = std::sync::mpsc::channel();
        let (answered, _) = std::sync::mpsc::channel();
        *bench
            .test
            .core
            .backend()
            .test_voice_detector_hold
            .lock()
            .unwrap() = Some(crate::dictation::DetectorHold {
            release: released,
            answered,
        });
        release
    }

    /// How long each recording was that ended, in order.
    fn ended_ms(bench: &Bench) -> Vec<u64> {
        use crate::events::CoreEvent::RecordingStopped;
        bench
            .test
            .host
            .events()
            .iter()
            .filter_map(|event| match event {
                RecordingStopped(result) => Some(result.duration_ms),
                _ => None,
            })
            .collect()
    }

    /// The times of the recording that ended last.
    fn last_times(bench: &Bench) -> crate::transcript::RecordingTimes {
        let events = bench.test.host.events();
        let last = events.iter().rev().find_map(|event| match event {
            CoreEvent::RecordingStopped(result) => result.times,
            _ => None,
        });
        last.unwrap()
    }

    /// Waits for `count` recordings to have ended.
    fn wait_ended(bench: &Bench, count: usize) {
        let what = format!("{count} recordings to end");
        bench.wait_until(&what, 5_000 + DISK_STALL_MS, || {
            ended_ms(bench).len() == count
        });
    }

    /// Waits for the status a stop leads to.
    fn wait_status(bench: &Bench, status: AppStatus) {
        bench.wait_until(&format!("{status:?}"), 3_000 + DISK_STALL_MS, || {
            bench.status() == status
        });
    }

    /// The owner's "I stop, think of one more thing and press again": the
    /// second dictation records from the press, while the first is still
    /// being transcribed, and becomes the current one when that is done. The
    /// press after that stops it.
    #[test]
    fn a_press_while_the_last_dictation_is_transcribed_starts_the_next_one() {
        for start in [Intent::Toggle, Intent::StartHold, Intent::ToggleNote] {
            let mut bench = Bench::new();
            let release = hold_the_first(&bench);
            bench.microphone(&room_noise(600), None);
            bench.press(Intent::Toggle);
            bench.wait_recording();
            std::thread::sleep(Duration::from_millis(500));
            bench.press(Intent::Toggle);
            wait_status(&bench, AppStatus::Transcribing);

            bench.mark();
            bench.press(start);
            bench.wait_until("the start cue", 2_000, || bench.cue_names() == [Cue::Start]);
            assert_eq!(bench.status(), AppStatus::Transcribing);
            std::thread::sleep(Duration::from_millis(600));
            release.send(()).unwrap();
            bench.wait_recording();
            let second = bench.test.core.backend().audio().unwrap();
            let note = second.active.as_ref().unwrap().info.is_note;
            drop(second);
            assert_eq!(note, start == Intent::ToggleNote);

            bench.press(Intent::Stop);
            bench.wait_settled(5_000);
            let ended = ended_ms(&bench);
            assert_eq!(ended.len(), 2, "{start:?}: {ended:?}");
            // 600 ms beside the first, and the 400 ms grace.
            assert!(ended[1] >= 950, "{start:?}: {ended:?}");
            assert_eq!(bench.cue_names(), [Cue::Start, Cue::Stop]);
            bench.test.core.shutdown();
        }
    }

    /// Q and A choose for the dictation that records, not for the one before
    /// it that is still being transcribed, and start the next one as what they
    /// say. A stop as audio is seen by what the pill shows and by the choice
    /// that waits for the output.
    #[test]
    fn q_and_a_choose_for_the_second_dictation_and_leave_the_first() {
        use crate::{events::CoreEvent::RecordingStopped, send_voice};
        for (first_as_voice, starts_with_a, ends_with_q) in [
            (false, false, false),
            (false, false, true),
            (true, false, true),
            (false, true, false),
            (false, true, true),
        ] {
            let case = format!("{first_as_voice}, {starts_with_a}, {ends_with_q}");
            let mut bench = Bench::new();
            bench.test.host.turn_voice(true);
            bench.test.host.turn_letters_on();
            let core = bench.test.core.clone();
            let choices = core.backend().send_voice();
            *choices.test_keys.lock().unwrap() = Some(send_voice::Keys::default());
            let release = hold_the_first(&bench);
            bench.microphone(&room_noise(600), None);
            bench.press(Intent::Toggle);
            bench.wait_recording();
            std::thread::sleep(Duration::from_millis(500));
            bench.press(if first_as_voice {
                Intent::ToggleVoice
            } else {
                Intent::Toggle
            });
            wait_status(&bench, AppStatus::Transcribing);

            bench.mark();
            bench.press(if starts_with_a {
                Intent::ToggleVoice
            } else {
                Intent::Toggle
            });
            bench.wait_until("the start cue", 2_000, || bench.cue_names() == [Cue::Start]);
            std::thread::sleep(Duration::from_millis(600));
            // Its own state, while the pill still shows the first one.
            send_voice::choose(&core, crate::letter_keys::Letter::Note);
            bench.press(if ends_with_q {
                Intent::Toggle
            } else {
                Intent::ToggleVoice
            });
            release.send(()).unwrap();
            wait_ended(&bench, 2);
            let stopped: Vec<_> = bench
                .test
                .host
                .events()
                .iter()
                .filter_map(|event| match event {
                    RecordingStopped(result) => Some((result.session_id.clone(), result.is_note)),
                    _ => None,
                })
                .collect();
            bench.wait_settled(5_000);
            let [(first, first_note), (second, second_note)] = stopped.as_slice() else {
                panic!("{case}: {stopped:?}");
            };
            assert_eq!((*first_note, *second_note), (false, ends_with_q), "{case}");
            // Nothing was heard, so no output took either choice.
            assert_eq!(send_voice::take(&core, first), first_as_voice, "{case}");
            assert_eq!(send_voice::take(&core, second), !ends_with_q, "{case}");
            core.shutdown();
        }
    }

    /// Q with no dictation recording, only one being transcribed, starts a
    /// note: the dictation before stays what it was. A turns that note into
    /// audio, which the pill hears only once it shows it.
    #[test]
    fn q_while_the_last_dictation_is_transcribed_starts_a_note() {
        let bench = Bench::new();
        bench.test.host.turn_voice(true);
        bench.test.host.turn_letters_on();
        let core = &bench.test.core;
        let choices = core.backend().send_voice();
        *choices.test_keys.lock().unwrap() = Some(Default::default());
        let release = hold_the_first(&bench);
        bench.microphone(&room_noise(600), None);
        bench.press(Intent::Toggle);
        bench.wait_recording();
        let first = core
            .backend()
            .audio()
            .unwrap()
            .active_session_id()
            .unwrap()
            .to_string();
        std::thread::sleep(Duration::from_millis(500));
        bench.press(Intent::Toggle);
        wait_status(&bench, AppStatus::Transcribing);

        bench.press(Intent::ToggleNote);
        assert_eq!(choices.is_note(&first), Some(false));
        std::thread::sleep(Duration::from_millis(600));
        release.send(()).unwrap();
        bench.wait_recording();
        let second = core.backend().audio().unwrap();
        assert!(second.active.as_ref().unwrap().info.is_note);
        drop(second);
        let voice = |event: &CoreEvent| matches!(event, CoreEvent::VoiceSend(_));
        assert!(!bench.test.host.events().iter().any(voice));
        // A stops it, as audio.
        bench.press(Intent::ToggleVoice);
        wait_ended(&bench, 2);
        bench.wait_settled(5_000);
        let events = bench.test.host.events();
        assert!(events.iter().any(voice));
        let notes = events.iter().filter_map(|event| match event {
            CoreEvent::RecordingStopped(result) => Some(result.is_note),
            _ => None,
        });
        assert_eq!(notes.collect::<Vec<_>>(), [false, false]);
        core.shutdown();
    }

    /// Both presses of the second dictation come before the first is done:
    /// it ends at its own stop, not when its turn comes, its text goes to
    /// the app that was in front at that stop, and it is still finished.
    #[test]
    fn a_dictation_said_whole_while_the_last_one_is_transcribed_is_finished_after_it() {
        let target = |process_id| {
            StopTarget::App(PasteTarget {
                window: 1,
                process_id,
            })
        };
        let mut bench = Bench::new();
        let release = hold_the_first(&bench);
        *bench.test.core.backend().test_foreground.lock().unwrap() =
            vec![target(1), target(2), target(3)];
        bench.microphone(&room_noise(600), None);
        bench.press(Intent::Toggle);
        bench.wait_recording();
        std::thread::sleep(Duration::from_millis(500));
        bench.press(Intent::Toggle);
        wait_status(&bench, AppStatus::Transcribing);

        bench.mark();
        bench.press(Intent::Toggle);
        std::thread::sleep(Duration::from_millis(700));
        bench.press(Intent::Toggle);
        bench.wait_until("both cues", 2_000, || {
            bench.cue_names() == [Cue::Start, Cue::Stop]
        });
        // Long enough that a recording still running would show it.
        std::thread::sleep(Duration::from_millis(1_500));
        assert_eq!(ended_ms(&bench).len(), 1);
        assert_eq!(bench.status(), AppStatus::Transcribing);
        let turn = chrono::Utc::now();
        release.send(()).unwrap();
        wait_ended(&bench, 2);
        let waited = turn - last_times(&bench).stopped_at;
        assert!(waited.num_milliseconds() > 700, "it ended {waited} before");
        bench.wait_settled(5_000);

        let second = ended_ms(&bench)[1];
        assert!((900..2_300).contains(&second), "{second} ms");
        assert_eq!(bench.cue_names(), [Cue::Start, Cue::Stop]);
        assert_eq!(
            bench.test.core.backend().take_paste_target(),
            Some(target(2))
        );
        bench.test.core.shutdown();
    }

    /// A waiting dictation whose microphone is lost ends at its last audio,
    /// not when its turn comes or when the person stops it.
    #[test]
    fn a_waiting_dictation_that_loses_its_microphone_ends_at_its_last_audio() {
        for (how, stopped) in [("error", false), ("error", true), ("stall", false)] {
            let mut bench = Bench::new();
            let release = hold_the_first(&bench);
            bench.microphone(&room_noise(600), None);
            bench.press(Intent::Toggle);
            bench.wait_recording();
            std::thread::sleep(Duration::from_millis(500));
            bench.press(Intent::Toggle);
            wait_status(&bench, AppStatus::Transcribing);

            bench.unplug_after_the_clip(how);
            bench.mark();
            bench.press(Intent::Toggle);
            bench.wait_until("the start cue", 5_000, || bench.cue_names() == [Cue::Start]);
            // The 600 ms of audio, and then long enough to tell the two apart.
            std::thread::sleep(Duration::from_millis(2_600));
            let after = chrono::Utc::now();
            if stopped {
                bench.press(Intent::Toggle);
                std::thread::sleep(Duration::from_millis(300));
            }
            release.send(()).unwrap();
            wait_ended(&bench, 2);
            let since = after - last_times(&bench).stopped_at;
            assert!(
                since.num_milliseconds() > 700,
                "{how}, stopped {stopped}: it ended {since} before"
            );
            bench.wait_settled(10_000);
            bench.test.core.shutdown();
        }
    }

    /// A microphone that goes quiet without an error is noticed after 3
    /// seconds, which are not part of the recording.
    #[test]
    fn a_dictation_whose_microphone_stalls_ends_at_its_last_audio() {
        let bench = Bench::new();
        bench.microphone(&room_noise(600), None);
        bench.unplug_after_the_clip("stall");
        bench.press(Intent::Toggle);
        wait_ended(&bench, 1);
        let since = chrono::Utc::now() - last_times(&bench).stopped_at;
        assert!(since.num_milliseconds() > 2_000, "it ended {since} before");
        bench.wait_settled(10_000);
        bench.test.core.shutdown();
    }

    /// Another program that writes to the database, until it is dropped.
    fn hold_the_database(bench: &Bench) -> rusqlite::Connection {
        let file = bench.test.dir.path().join("data/scribe.sqlite3");
        let other = rusqlite::Connection::open(file).unwrap();
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        other
    }

    /// Well under the 5 seconds a write waits for a held database.
    const NOT_HELD_UP: Duration = Duration::from_millis(2_500);

    /// The start's hotkey is counted while the key may be pressed again: a
    /// count that can't be saved must not keep the microphone open.
    #[test]
    fn a_held_database_does_not_hold_up_a_stop() {
        let bench = Bench::new();
        let core = &bench.test.core;
        bench.microphone(&room_noise(600), None);
        // The very first start here writes to the database itself.
        bench.press(Intent::Toggle);
        bench.wait_recording();
        std::thread::sleep(Duration::from_millis(150));
        bench.press(Intent::Cancel);
        bench.wait_idle(3_000);

        let other = hold_the_database(&bench);
        dictation_worker::submit_hotkey(core, Intent::Toggle);
        bench.wait_recording();
        let pressed = Instant::now();
        dictation_worker::submit_hotkey(core, Intent::Toggle);
        bench.wait_until("the stop", 15_000, || {
            bench.status() != AppStatus::Recording
        });
        let took = pressed.elapsed();
        drop(other);
        assert!(took < NOT_HELD_UP, "{took:?}");
        bench.wait_settled(5_000);
        core.shutdown();
    }

    /// The same for a dictation that waits. Its stop cue plays once the app
    /// its text goes to was read.
    #[test]
    fn a_held_database_does_not_hold_up_the_stop_of_a_waiting_dictation() {
        let mut bench = Bench::new();
        let release = hold_the_first(&bench);
        bench.microphone(&room_noise(600), None);
        bench.press(Intent::Toggle);
        bench.wait_recording();
        std::thread::sleep(Duration::from_millis(500));
        bench.press(Intent::Toggle);
        wait_status(&bench, AppStatus::Transcribing);
        bench.mark();

        let other = hold_the_database(&bench);
        dictation_worker::submit_hotkey(&bench.test.core, Intent::Toggle);
        bench.wait_until("the start cue", 2_000, || bench.cue_names() == [Cue::Start]);
        std::thread::sleep(Duration::from_millis(400));
        let pressed = Instant::now();
        dictation_worker::submit_hotkey(&bench.test.core, Intent::Toggle);
        bench.wait_until("the stop cue", 15_000, || {
            bench.cue_names() == [Cue::Start, Cue::Stop]
        });
        let took = pressed.elapsed();
        drop(other);
        assert!(took < NOT_HELD_UP, "{took:?}");
        release.send(()).unwrap();
        bench.wait_settled(5_000);
        bench.test.core.shutdown();
    }

    /// The discard key while the second dictation waits discards that one
    /// only; the next press starts a fresh one.
    #[test]
    fn a_waiting_dictation_can_be_discarded() {
        let bench = Bench::new();
        let release = hold_the_first(&bench);
        bench.microphone(&room_noise(600), None);
        bench.press(Intent::Toggle);
        bench.wait_recording();
        std::thread::sleep(Duration::from_millis(500));
        bench.press(Intent::Toggle);
        wait_status(&bench, AppStatus::Transcribing);
        let core = &bench.test.core;
        dictation_worker::submit_hotkey(core, Intent::Toggle);
        std::thread::sleep(Duration::from_millis(300));
        dictation_worker::submit_hotkey(core, Intent::Cancel);
        dictation_worker::submit_hotkey(core, Intent::Cancel);
        bench.wait_until("both uses to be counted", 5_000, || {
            let uses = core.backend().db().unwrap();
            let uses = uses.hotkey_uses(chrono::NaiveDate::MIN).unwrap().days;
            let uses: Vec<_> = uses.iter().map(|day| (day.action, day.uses)).collect();
            use crate::hotkey_uses::HotkeyUse;
            uses == [
                (HotkeyUse::DiscardDictation, 1),
                (HotkeyUse::ToggleDictation, 1),
            ]
        });
        bench.wait_until("the microphone to close", 2_000, || {
            bench
                .test
                .core
                .backend()
                .audio()
                .unwrap()
                .active_session_id()
                .is_none()
        });
        assert_eq!(bench.status(), AppStatus::Transcribing);
        release.send(()).unwrap();
        bench.wait_settled(5_000);
        assert_eq!(ended_ms(&bench).len(), 1);
        bench.press(Intent::Toggle);
        bench.wait_recording();
        bench.press(Intent::Cancel);
        bench.wait_idle(3_000);
        bench.test.core.shutdown();
    }

    /// A third dictation, or a Transform Selection, on top: the press says
    /// why nothing starts, and changes nothing for the ones under way.
    #[test]
    fn a_press_that_cannot_start_says_so() {
        let mut bench = Bench::new();
        let release = hold_the_first(&bench);
        bench.microphone(&room_noise(600), None);
        bench.press(Intent::Toggle);
        bench.wait_recording();
        std::thread::sleep(Duration::from_millis(500));
        bench.press(Intent::Toggle);
        wait_status(&bench, AppStatus::Transcribing);
        let refused = |bench: &Bench| {
            bench
                .test
                .host
                .events()
                .iter()
                .filter(|event| {
                    matches!(event, CoreEvent::RecordingError(error) if error.code == "still_finishing")
                })
                .count()
        };
        bench.press(Intent::ToggleTransform);
        assert_eq!(refused(&bench), 1);
        bench.mark();
        bench.press(Intent::Toggle);
        std::thread::sleep(Duration::from_millis(500));
        bench.press(Intent::Toggle);
        bench.wait_until("both cues", 2_000, || {
            bench.cue_names() == [Cue::Start, Cue::Stop]
        });
        bench.press(Intent::Toggle);
        assert_eq!(refused(&bench), 2);
        assert_eq!(bench.cue_names(), [Cue::Start, Cue::Stop, Cue::Error]);
        release.send(()).unwrap();
        wait_ended(&bench, 2);
        bench.wait_settled(5_000);
        bench.test.core.shutdown();
    }

    /// Quitting with a dictation that was said and stopped but not yet
    /// transcribed: its recording stays, marked, for the next start to keep.
    #[test]
    fn quitting_keeps_a_dictation_that_waits_for_its_turn() {
        let bench = Bench::new();
        let release = hold_the_first(&bench);
        bench.microphone(&room_noise(600), None);
        bench.press(Intent::Toggle);
        bench.wait_recording();
        std::thread::sleep(Duration::from_millis(500));
        bench.press(Intent::Toggle);
        wait_status(&bench, AppStatus::Transcribing);
        bench.press(Intent::Toggle);
        std::thread::sleep(Duration::from_millis(600));
        let session = bench
            .test
            .core
            .backend()
            .audio()
            .unwrap()
            .active_session_id()
            .unwrap()
            .to_owned();
        bench.press(Intent::Toggle);
        std::thread::sleep(Duration::from_millis(600));
        bench.test.core.shutdown();
        let files = recording_files(&bench.test.dir.path().join("cache").join("recordings"));
        assert!(files.contains(&format!("{session}.wav")), "{files:?}");
        assert!(files.contains(&format!("{session}.pending")), "{files:?}");
        let _ = release.send(());
    }

    /// The finished text waits for a held key: a paste lets go of every key
    /// that is down, which would end the held recording.
    #[test]
    fn a_paste_waits_while_the_next_dictation_is_held() {
        let bench = Bench::new();
        let release = hold_the_first(&bench);
        bench.microphone(&room_noise(600), None);
        bench.press(Intent::Toggle);
        bench.wait_recording();
        std::thread::sleep(Duration::from_millis(500));
        bench.press(Intent::Toggle);
        wait_status(&bench, AppStatus::Transcribing);
        bench.press(Intent::StartHold);
        let core = bench.test.core.clone();
        let waiting = std::thread::spawn(move || {
            core.backend().next_dictation().wait_while_held();
        });
        std::thread::sleep(Duration::from_millis(500));
        assert!(!waiting.is_finished());
        bench.press(Intent::Stop);
        bench.wait_until("the wait to end", 2_000, || waiting.is_finished());
        release.send(()).unwrap();
        wait_ended(&bench, 2);
        bench.wait_settled(5_000);
        bench.test.core.shutdown();
    }

    /// The key's click at the press, then the room, then the click of the
    /// second press: what a working microphone hears when nothing is said.
    fn nothing_said(ms: usize) -> Vec<f32> {
        let mut audio = room_noise(150);
        audio.extend(key_click(1));
        audio.extend(room_noise(ms));
        audio.extend(key_click(2));
        audio.extend(room_noise(200));
        audio
    }

    fn key_click(seed: u32) -> Vec<f32> {
        let mut state = seed.wrapping_mul(0x9E37_79B9).max(1);
        let length = RATE as usize * 40 / 1_000;
        (0..length)
            .map(|index| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                let decay = (-(index as f32) / length as f32 * 12.0).exp();
                (state as f32 / u32::MAX as f32 * 2.0 - 1.0) * 0.6 * decay
            })
            .collect()
    }

    fn voice_detector_answers(bench: &Bench, answer: Result<Duration, String>) {
        *bench
            .test
            .core
            .backend()
            .test_voice_detector
            .lock()
            .unwrap() = Some(answer);
    }

    fn kept_nothing_heard(bench: &Bench) -> Option<crate::nothing_heard::KeptRecording> {
        crate::nothing_heard::last(bench.test.core.backend().dirs()).map(|(_, about)| about)
    }

    /// Where the kept "Nothing heard" audio is, if anywhere.
    fn kept_nothing_heard_at(bench: &Bench) -> Option<PathBuf> {
        crate::nothing_heard::last(bench.test.core.backend().dirs()).map(|(path, _)| path)
    }

    fn keep_by_hand(dirs: &crate::data_hygiene::DataDirs, keeping: crate::nothing_heard::Keeping) {
        let wav = dirs.data_dir.join("by-hand.wav");
        std::fs::create_dir_all(&dirs.data_dir).unwrap();
        std::fs::write(&wav, b"RIFF-by-hand").unwrap();
        assert!(crate::nothing_heard::keep(
            dirs,
            keeping,
            &wav,
            &crate::nothing_heard::KeptRecording {
                recorded_at: chrono::Utc::now(),
                duration_ms: 1,
                is_note: false,
                times: None,
            },
        ));
    }

    /// Presses the key twice around `ms` of `samples` and waits for the end.
    fn dictate(bench: &mut Bench, samples: &[f32], ms: u64) {
        bench.microphone(samples, None);
        bench.mark();
        bench.press(Intent::Toggle);
        bench.wait_recording();
        std::thread::sleep(Duration::from_millis(ms));
        bench.press(Intent::Toggle);
        bench.wait_settled(10_000);
    }

    fn nothing_heard_payload(bench: &Bench) -> crate::dictation::DictationEmptyPayload {
        bench
            .test
            .host
            .events()
            .into_iter()
            .skip(bench.events_from)
            .find_map(|event| match event {
                CoreEvent::DictationEmpty(payload) => Some(payload),
                _ => None,
            })
            .expect("\"Nothing heard\"")
    }

    fn failed_count(bench: &Bench) -> usize {
        std::fs::read_dir(bench.test.core.backend().dirs().failed_recordings())
            .map(|entries| entries.count())
            .unwrap_or(0)
    }

    /// History off: the "Nothing heard" audio is kept for this run only, in
    /// the temp area, and goes when the next dictation ends and when Scribe
    /// exits. It is never saved with the app's data.
    #[test]
    fn with_history_off_the_nothing_heard_audio_lasts_this_run_only() {
        let mut bench = Bench::new();
        {
            let db = bench.test.core.backend().db().unwrap();
            let mut settings = db.get_settings().unwrap();
            settings.history_enabled = false;
            db.save_settings(&settings).unwrap();
        }
        let dirs = bench.test.core.backend().dirs().clone();
        voice_detector_answers(&bench, Ok(Duration::ZERO));

        dictate(&mut bench, &room_noise(3_000), 1_500);
        assert!(nothing_heard_payload(&bench).recoverable);
        let kept = kept_nothing_heard_at(&bench).expect("kept for this run");
        assert!(kept.starts_with(&dirs.cache_dir), "{kept:?}");
        assert!(!dirs
            .data_dir
            .join("nothing-heard")
            .join("last.wav")
            .exists());

        // The next dictation (key clicks: transcribed, which fails without
        // a model in tests) ends, and the recording kept for this run goes.
        dictate(&mut bench, &nothing_said(1_500), 2_000);
        assert!(kept_nothing_heard(&bench).is_none());

        // Scribe exits: one kept for this run goes, a saved one stays.
        keep_by_hand(&dirs, crate::nothing_heard::Keeping::ThisRunOnly);
        bench.test.core.shutdown();
        assert!(kept_nothing_heard(&bench).is_none());
        keep_by_hand(&dirs, crate::nothing_heard::Keeping::Saved);
        bench.test.core.shutdown();
        assert!(kept_nothing_heard(&bench).is_some());
    }

    /// A recording that can't be kept is quarantined in `failed/`, and the
    /// notice offers no "Transcribe anyway" (which would find no recording,
    /// never the older one).
    #[test]
    fn a_nothing_heard_recording_that_cannot_be_kept_is_quarantined_and_not_offered() {
        let mut bench = Bench::new();
        let dirs = bench.test.core.backend().dirs().clone();
        // An earlier kept recording, then files where both folders go.
        keep_by_hand(&dirs, crate::nothing_heard::Keeping::Saved);
        std::fs::remove_dir_all(dirs.data_dir.join("nothing-heard")).unwrap();
        std::fs::write(dirs.data_dir.join("nothing-heard"), b"blocked").unwrap();
        std::fs::create_dir_all(&dirs.cache_dir).unwrap();
        let _ = std::fs::remove_dir_all(dirs.cache_dir.join("nothing-heard"));
        std::fs::write(dirs.cache_dir.join("nothing-heard"), b"blocked").unwrap();
        voice_detector_answers(&bench, Ok(Duration::ZERO));

        dictate(&mut bench, &room_noise(3_000), 1_500);

        assert!(!nothing_heard_payload(&bench).recoverable);
        assert!(kept_nothing_heard(&bench).is_none());
        assert_eq!(failed_count(&bench), 1, "the audio was quarantined");
        assert_eq!(bench.status(), AppStatus::Idle);
    }

    /// The owner's report: a working microphone, nothing said, the key
    /// pressed twice. Neither the voice detector nor the loudness gate
    /// hears speech: no speech model runs, nothing is typed or saved, the
    /// app goes back to Idle with "Nothing heard" (offering "Transcribe
    /// anyway"), the only sounds are the start and stop cues, and the audio
    /// is kept, never deleted.
    #[test]
    fn nothing_said_types_nothing_and_keeps_the_audio() {
        let mut bench = Bench::new();
        voice_detector_answers(&bench, Ok(Duration::ZERO));
        bench.microphone(&room_noise(3_000), None);
        bench.mark();

        bench.press(Intent::Toggle);
        bench.wait_recording();
        std::thread::sleep(Duration::from_millis(2_000));
        bench.press(Intent::Toggle);
        bench.wait_idle(5_000);

        let empty = bench
            .test
            .host
            .events()
            .into_iter()
            .skip(bench.events_from)
            .find_map(|event| match event {
                CoreEvent::DictationEmpty(payload) => Some(payload),
                _ => None,
            })
            .expect("\"Nothing heard\"");
        assert!(empty.recoverable, "offers Transcribe anyway");
        let events = bench.events();
        assert!(
            !events.contains(&"audio://recording-error"),
            "the speech model was asked: {events:?}"
        );
        assert_eq!(bench.status(), AppStatus::Idle);
        // Each recording event goes out once, beside its cue.
        for event in ["audio://recording-started", "audio://recording-stopped"] {
            let sent = events.iter().filter(|name| **name == event).count();
            assert_eq!(sent, 1, "{event}: {events:?}");
        }
        assert_eq!(bench.cue_names(), [Cue::Start, Cue::Stop]);
        assert!(bench.notifications().is_empty());
        assert!(bench
            .test
            .core
            .backend()
            .last_transcript()
            .unwrap()
            .is_none());
        let kept = kept_nothing_heard(&bench).expect("the audio is kept");
        assert!(kept.duration_ms >= 1_500, "{kept:?}");
    }

    /// A key click alone is loud enough for the old gate: the voice
    /// detector finding no voice makes it unsure, so it goes to the speech
    /// model (whose silence words are then not typed); it is never skipped
    /// untranscribed and never deleted.
    #[test]
    fn key_clicks_with_no_voice_go_to_the_model_and_are_never_deleted() {
        let mut bench = Bench::new();
        voice_detector_answers(&bench, Ok(Duration::ZERO));
        bench.microphone(&nothing_said(1_500), None);
        bench.mark();
        bench.press(Intent::Toggle);
        bench.wait_recording();
        std::thread::sleep(Duration::from_millis(2_000));
        bench.press(Intent::Toggle);
        // No speech model in tests: the attempt fails, which shows it was
        // made; the failed recording is quarantined, not deleted.
        bench.wait_settled(10_000);
        let failed = bench.test.core.backend().dirs().data_dir.join("failed");
        assert!(
            std::fs::read_dir(&failed)
                .map(|entries| entries.count())
                .unwrap_or(0)
                == 1,
            "the audio was kept in {failed:?}"
        );
        assert!(bench
            .test
            .core
            .backend()
            .last_transcript()
            .unwrap()
            .is_none());
    }

    fn recording_files(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .map(|entries| {
                entries
                    .flatten()
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .filter(|name| !name.contains("-segment-"))
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    /// The recording is on disk while it is made, never kept whole in
    /// memory; a cancel deletes it before the app is back to Idle.
    #[test]
    fn a_cancelled_recording_leaves_no_file() {
        let bench = Bench::new();
        let temp = bench.test.dir.path().join("cache").join("recordings");
        bench.microphone(&nothing_said(3_000), None);
        bench.press(Intent::Toggle);
        bench.wait_recording();
        bench.wait_until("the recording's file", 3_000, || {
            recording_files(&temp)
                .iter()
                .any(|name| name.ends_with(crate::recording_file::PARTIAL_SUFFIX))
        });
        std::thread::sleep(Duration::from_millis(500));
        bench.press(Intent::Cancel);
        bench.wait_idle(3_000);
        assert!(
            recording_files(&temp).is_empty(),
            "{:?}",
            recording_files(&temp)
        );
    }

    /// The disk fills up while the user talks: the recording ends at once
    /// with the usual recording error, the app goes back to Idle, nothing
    /// is transcribed, and nothing hangs.
    #[test]
    fn a_disk_that_fills_up_mid_recording_ends_it_with_an_error() {
        let mut bench = Bench::new();
        let temp = bench
            .test
            .dir
            .path()
            .join(crate::recording_file::tests::SIMULATE_DISK_FULL);
        std::fs::create_dir_all(&temp).unwrap();
        bench.test.core.backend().audio().unwrap().temp_dir = temp.clone();
        bench.microphone(&room_noise(6_000), None);
        bench.mark();

        bench.press(Intent::Toggle);
        bench.wait_recording();
        bench.wait_until("the recording error", 5_000, || {
            bench.events().contains(&"audio://recording-error")
        });
        bench.wait_idle(3_000);

        let error = bench
            .test
            .host
            .events()
            .into_iter()
            .skip(bench.events_from)
            .find_map(|event| match event {
                CoreEvent::RecordingError(error) => Some(error),
                _ => None,
            })
            .unwrap();
        assert_eq!(error.code, "recording_failed");
        assert!(error.message.contains("No space left"), "{}", error.message);
        assert!(bench
            .test
            .core
            .backend()
            .last_transcript()
            .unwrap()
            .is_none());
        // What was written is kept with the failed recordings at once.
        assert!(
            recording_files(&temp).is_empty(),
            "{:?}",
            recording_files(&temp)
        );
        let failed = bench.test.dir.path().join("data").join("failed");
        assert_eq!(recording_files(&failed).len(), 1);
        bench.mark();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(bench.status(), AppStatus::Idle);
    }

    /// The file fails only at the stop (here its rename): the stop reports
    /// the recording error, and the incremental session the recording
    /// started is dropped, not left behind for no one.
    #[test]
    fn a_stop_that_fails_at_the_end_drops_the_incremental_session() {
        let mut bench = Bench::new();
        let temp = bench
            .test
            .dir
            .path()
            .join(crate::recording_file::tests::SIMULATE_RENAME_FAILS);
        std::fs::create_dir_all(&temp).unwrap();
        bench.test.core.backend().audio().unwrap().temp_dir = temp.clone();
        bench.microphone(&nothing_said(3_000), None);
        bench.mark();

        bench.press(Intent::Toggle);
        bench.wait_recording();
        let session = bench
            .test
            .core
            .backend()
            .audio()
            .unwrap()
            .active_session_id()
            .unwrap()
            .to_owned();
        assert!(
            bench.test.core.backend().incremental().contains(&session),
            "the recording has an incremental session"
        );
        std::thread::sleep(Duration::from_millis(1_000));
        bench.press(Intent::Toggle);
        bench.wait_until("the recording error", 5_000, || {
            bench.events().contains(&"audio://recording-error")
        });
        bench.wait_idle(5_000);
        assert!(!bench.test.core.backend().incremental().contains(&session));
        assert!(
            recording_files(&temp).is_empty(),
            "{:?}",
            recording_files(&temp)
        );
        let failed = bench.test.dir.path().join("data").join("failed");
        assert_eq!(recording_files(&failed), [format!("{session}.wav")]);
    }

    /// A disk that keeps moving, but four times slower than the microphone:
    /// the recording carries on, what the disk has not taken yet waiting in
    /// memory, and the stop does not wait for the writer to get through it
    /// (its limit here is 1 s and its cap 3 s; the writer needs at least
    /// 40 ms for each of the buffers still queued, seconds of work). It
    /// answers with the recording error while the writer is still at it,
    /// so before the recording is kept: nothing is transcribed, and the
    /// writer keeps the whole recording with the failed ones when it gets
    /// there. No assertion on how long anything took.
    #[test]
    fn a_stop_with_a_crawling_disk_ends_within_its_limit() {
        let mut bench = Bench::new();
        let temp = bench
            .test
            .dir
            .path()
            .join(crate::recording_file::tests::SIMULATE_SLOW_DISK);
        std::fs::create_dir_all(&temp).unwrap();
        bench.test.core.backend().audio().unwrap().temp_dir = temp.clone();
        bench.microphone(&room_noise(20_000), None);
        bench.mark();

        bench.press(Intent::Toggle);
        bench.wait_recording();
        // About 2 s of audio: the writer has taken about a quarter of it.
        std::thread::sleep(Duration::from_millis(2_000));
        bench.press(Intent::Toggle);
        let failed = bench.test.dir.path().join("data").join("failed");
        let kept_when_answered = std::cell::Cell::new(None);
        bench.wait_until("the recording error", 60_000, || {
            let answered = bench.events().contains(&"audio://recording-error");
            if answered {
                kept_when_answered.set(Some(recording_files(&failed).len()));
            }
            answered
        });
        assert_eq!(
            kept_when_answered.get(),
            Some(0),
            "the stop waited for the writer to finish"
        );
        bench.wait_idle(5_000);
        let error = bench
            .test
            .host
            .events()
            .into_iter()
            .skip(bench.events_from)
            .find_map(|event| match event {
                CoreEvent::RecordingError(error) => Some(error),
                _ => None,
            })
            .unwrap();
        assert_eq!(error.code, "recording_failed");
        // The cap, or the pace's estimate that the cap would not be enough.
        assert!(
            error.message.contains("longer than") || error.message.contains("would take"),
            "{}",
            error.message
        );
        assert!(bench
            .test
            .core
            .backend()
            .last_transcript()
            .unwrap()
            .is_none());
        bench.wait_until("the recording kept", 60_000, || {
            recording_files(&failed).len() == 1 && recording_files(&temp).is_empty()
        });
        // All of it: the 2 s before the press and the grace after it.
        let kept = failed.join(&recording_files(&failed)[0]);
        let kept = hound::WavReader::open(kept).unwrap().duration();
        assert!(kept >= 2 * RATE, "{kept} samples kept");
    }

    /// Scribe closes while recording: the recording is discarded as a
    /// cancel discards it, its files gone before the shutdown returns, and
    /// quietly: no stop cue, and no recording or state event for a window
    /// that is closing.
    #[test]
    fn quitting_while_recording_discards_the_recording() {
        let mut bench = Bench::new();
        let temp = bench.test.dir.path().join("cache").join("recordings");
        bench.microphone(&nothing_said(5_000), None);
        bench.press(Intent::Toggle);
        bench.wait_recording();
        bench.wait_until("the recording's file", 3_000, || {
            recording_files(&temp)
                .iter()
                .any(|name| name.ends_with(crate::recording_file::PARTIAL_SUFFIX))
        });
        std::thread::sleep(Duration::from_millis(500));
        bench.test.host.forget_level_events();
        bench.mark();

        bench.test.core.shutdown();

        assert_eq!(bench.cue_names(), [], "a cue while closing");
        assert_eq!(bench.events(), Vec::<&str>::new(), "events while closing");
        assert!(
            recording_files(&temp).is_empty(),
            "{:?}",
            recording_files(&temp)
        );
        assert!(bench
            .test
            .core
            .backend()
            .audio()
            .unwrap()
            .active_session_id()
            .is_none());
        assert!(!bench.test.dir.path().join("data").join("failed").exists());
    }

    /// A recording whose stop is held up: the disk stops answering just
    /// before the stop, so the writer's finish waits (until the switch is
    /// removed, or the 5 s no-progress rule). Returns the folder, the
    /// switch and the session, once the stop has taken the session out of
    /// the audio service. The audio service answering at all here is part
    /// of what the tests check: the stop no longer holds it while it waits.
    fn a_stop_held_by_the_disk(bench: &mut Bench) -> (PathBuf, PathBuf, String) {
        let temp = bench
            .test
            .dir
            .path()
            .join(crate::recording_file::tests::SIMULATE_FROZEN_DISK);
        std::fs::create_dir_all(&temp).unwrap();
        let switch = temp.join(crate::recording_file::tests::FREEZE_SWITCH);
        bench.test.core.backend().audio().unwrap().temp_dir = temp.clone();
        // Someone talking (a steady tone), so the recording is kept.
        let talking: Vec<f32> = (0..RATE as usize * 20)
            .map(|index| 0.3 * (index as f32 * 0.07).sin())
            .collect();
        bench.microphone(&talking, None);
        bench.press(Intent::Toggle);
        bench.wait_recording();
        let session = bench
            .test
            .core
            .backend()
            .audio()
            .unwrap()
            .active_session_id()
            .unwrap()
            .to_string();
        std::thread::sleep(Duration::from_millis(500));
        bench.mark();
        std::fs::write(&switch, b"").unwrap();
        bench.press(Intent::Toggle);
        bench.wait_until("the stop to take the session", 5_000, || {
            bench
                .test
                .core
                .backend()
                .audio()
                .unwrap()
                .active_session_id()
                .is_none()
        });
        (temp, switch, session)
    }

    /// The stop is still waiting for the writer: it has not answered.
    fn still_stopping(bench: &Bench) -> bool {
        bench.test.core.dictation_worker().has_work()
            && !bench.events().contains(&"audio://recording-error")
            && !bench.events().contains(&"audio://recording-stopped")
    }

    /// While a stop waits for a slow disk, the audio service is free: the
    /// device list and the test clip's audio answer at once. A start
    /// pressed meanwhile records beside it (`next_dictation`), and is the
    /// current dictation once the stop is done. Proved by order, not by
    /// time: the checks run while the disk still holds the stop.
    #[test]
    fn a_stop_waiting_for_the_disk_holds_nothing_else_up() {
        let mut bench = Bench::new();
        let (_temp, switch, session) = a_stop_held_by_the_disk(&mut bench);

        let microphones = super::list_microphones(&bench.test.core);
        assert!(microphones.is_ok(), "{microphones:?}");
        let _ = super::get_test_clip_audio(&bench.test.core);
        // A test clip is refused, not recorded beside the dictation.
        let clip = super::record_test_clip(&bench.test.core, Some(200)).unwrap_err();
        assert_eq!(clip.code, "recording_unavailable", "{}", clip.message);
        // A stop with nothing active gives nothing, not another
        // recording's result (here, the one still being finished).
        assert!(super::stop_audio(
            bench.test.core.backend(),
            super::StopReason::Completed,
            None
        )
        .unwrap()
        .is_none());
        let active = |bench: &Bench| {
            let audio = bench.test.core.backend().audio().unwrap();
            audio.active_session_id().map(str::to_owned)
        };
        bench.press(Intent::Toggle);
        bench.wait_until("the next recording", 5_000, || active(&bench).is_some());
        let next = active(&bench).unwrap();
        assert_ne!(next, session);
        assert_ne!(bench.status(), AppStatus::Recording);
        assert!(
            still_stopping(&bench),
            "the stop answered before the disk came back: {:?}",
            bench.events()
        );

        std::fs::remove_file(&switch).unwrap();
        bench.wait_until("the next one's turn", 20_000, || {
            bench.status() == AppStatus::Recording
        });
        assert_eq!(active(&bench), Some(next));
        // Never the finished recording's result once it is done: a late
        // stop would transcribe it a second time.
        assert!(super::stop_audio(
            bench.test.core.backend(),
            super::StopReason::Completed,
            Some(&session)
        )
        .unwrap()
        .is_none());
        bench.press(Intent::Cancel);
        bench.wait_idle(10_000);
    }

    /// Scribe closes while a stop waits for a slow disk: the shutdown does
    /// not wait for it (the shell gives the shutdown 5 s), and does not
    /// discard the recording being finished. The writer goes on; if the
    /// process ends first, the `.partial.wav` it leaves is moved into the
    /// failed recordings at the next start (the crash rule,
    /// `recording_file::keep_interrupted_recordings`).
    #[test]
    fn quitting_while_a_stop_waits_for_the_disk_keeps_the_recording() {
        let mut bench = Bench::new();
        let (temp, switch, session) = a_stop_held_by_the_disk(&mut bench);

        bench.test.core.shutdown();
        assert!(
            still_stopping(&bench),
            "the shutdown waited for the stop: {:?}",
            bench.events()
        );
        let partial = format!("{session}{}", crate::recording_file::PARTIAL_SUFFIX);
        assert!(
            recording_files(&temp).contains(&partial),
            "{:?}",
            recording_files(&temp)
        );

        // The disk comes back: the recording is finished, not discarded.
        std::fs::remove_file(&switch).unwrap();
        bench.wait_settled(20_000);
        let data = bench.test.dir.path().join("data");
        let failed = data.join("failed");
        let saved = format!("{session}.wav");
        // The next start: whatever the quitting run got to (a transcription
        // that failed keeps it in failed/; a process that ended between the
        // finish and the transcription leaves `<session>.wav` in temp), the
        // recording is then in failed/, never left for the sweep of old
        // temp files.
        crate::recording_file::keep_interrupted_recordings(
            &temp,
            &data,
            None,
            // A start later than the margin, as a real next start is.
            std::time::SystemTime::now()
                + crate::recording_file::ORPHAN_MARGIN
                + Duration::from_secs(60),
        );
        assert!(
            recording_files(&failed).contains(&saved) && !recording_files(&temp).contains(&saved),
            "temp {:?}, failed {:?}",
            recording_files(&temp),
            recording_files(&failed)
        );
    }

    /// Scribe ends between a stop and the transcription's result (quit
    /// while the transcription waits, or a crash): the finished
    /// `<session>.wav` is in the temp folder. The next start
    /// (`run_startup_maintenance`, as the shells call it) moves it into
    /// failed/, byte for byte, in the same pass and before the sweep of temp
    /// files older than a day could delete it. One finished within the
    /// margin before the start is left, and the sweep leaves it too (it is
    /// far younger than a day): a later start takes it. Never deleted.
    #[test]
    fn a_recording_finished_but_never_transcribed_is_kept_at_the_next_start() {
        let test = TestCore::new();
        let dirs = test.core.backend().dirs().clone();
        let temp = dirs.temp_recordings();
        std::fs::create_dir_all(&temp).unwrap();
        let now = std::time::SystemTime::now();
        // This start is an hour after the files were made.
        let started = now + Duration::from_secs(60 * 60);
        test.core.backend().set_started(started);
        // A dictation's recording, marked as the writer marks it.
        let made = |name: &str, at: std::time::SystemTime| {
            let wav = temp.join(format!("{name}.wav"));
            write_wav(&wav, &[0.2_f32; 16_000]);
            std::fs::File::options()
                .write(true)
                .open(&wav)
                .unwrap()
                .set_modified(at)
                .unwrap();
            std::fs::write(crate::recording_file::pending_marker(&temp, name), b"").unwrap();
            (wav.clone(), std::fs::read(&wav).unwrap())
        };
        // Two days old: the sweep would delete it, were it not taken first.
        let (old, bytes) = made("left", now - Duration::from_secs(2 * 24 * 60 * 60));
        // Finished 10 minutes before this start.
        let (young, _) = made("young", started - Duration::from_secs(10 * 60));

        crate::data_hygiene::run_startup_maintenance(test.core.backend(), None, false);

        assert_eq!(
            std::fs::read(dirs.failed_recordings().join("left.wav")).unwrap(),
            bytes
        );
        assert!(!old.exists());
        assert!(
            young.exists(),
            "a recording within the margin was taken or swept"
        );
        assert!(!dirs.failed_recordings().join("young.wav").exists());

        // A later start, past the margin: now it is kept.
        test.core
            .backend()
            .set_started(started + crate::recording_file::ORPHAN_MARGIN);
        crate::data_hygiene::run_startup_maintenance(test.core.backend(), None, false);
        assert!(dirs.failed_recordings().join("young.wav").exists());
        assert!(!young.exists());
    }

    /// What older versions leave in the temp folder (test clips, "Transcribe
    /// anyway" copies and pasted leftovers, all `<uuid>.wav` with no
    /// marker) is never taken for an orphan: the start sweeps the two-day
    /// old ones exactly as before and leaves the younger ones, and the
    /// failed recordings stay as they were, their limit of 20 never
    /// reached by them.
    #[test]
    fn what_older_versions_leave_is_swept_as_before_not_kept() {
        let test = TestCore::new();
        let dirs = test.core.backend().dirs().clone();
        let temp = dirs.temp_recordings();
        std::fs::create_dir_all(&temp).unwrap();
        let failed = dirs.failed_recordings();
        std::fs::create_dir_all(&failed).unwrap();
        std::fs::write(failed.join("real.wav"), b"RIFF-real").unwrap();
        let now = std::time::SystemTime::now();
        test.core
            .backend()
            .set_started(now + Duration::from_secs(60 * 60));
        let made = |name: String, at: std::time::SystemTime| {
            let wav = temp.join(name);
            write_wav(&wav, &[0.2_f32; 16_000]);
            std::fs::File::options()
                .write(true)
                .open(&wav)
                .unwrap()
                .set_modified(at)
                .unwrap();
            wav
        };
        let two_days_ago = now - Duration::from_secs(2 * 24 * 60 * 60);
        let old: Vec<_> = (0..25)
            .map(|_| made(format!("{}.wav", uuid::Uuid::new_v4()), two_days_ago))
            .collect();
        let recent = made(
            format!("{}.wav", uuid::Uuid::new_v4()),
            now - Duration::from_secs(2 * 60 * 60),
        );

        crate::data_hygiene::run_startup_maintenance(test.core.backend(), None, false);

        assert!(old.iter().all(|wav| !wav.exists()), "swept as before");
        assert!(recent.exists(), "left as before");
        assert_eq!(recording_files(&failed), ["real.wav"]);
    }

    /// The error cue plays once the recording's file is finished, which takes
    /// as long as the disk takes: so not how soon it comes is checked here,
    /// but that nothing except the loss itself can have brought it.
    #[test]
    fn an_unplugged_microphone_ends_the_recording_at_once_with_the_error_cue() {
        let never = Duration::from_secs(3_600);
        for how in ["error", "stall"] {
            let mut bench = Bench::new();
            let shipped = crate::mic_check::NoAudioLimits::default();
            bench.test.core.backend().audio().unwrap().no_audio = crate::mic_check::NoAudioLimits {
                stalled_after: if how == "error" {
                    never
                } else {
                    shipped.stalled_after
                },
                never_started_after: never,
            };
            bench.microphone(&room_noise(500), None);
            bench.unplug_after_the_clip(how);
            bench.mark();

            bench.press(Intent::Toggle);
            bench.wait_until("the error cue", 60_000, || {
                bench.cue_names().contains(&Cue::Error)
            });
            bench.wait_settled(60_000);
            assert_eq!(
                bench.cue_names(),
                [Cue::Start, Cue::Error],
                "{how}: no stop cue"
            );
            assert_eq!(
                bench.notifications(),
                ["Scribe lost your microphone"],
                "{how}"
            );
            // Not dropped for the loss: handed on to be transcribed (no
            // speech model here, so nothing is saved).
            assert!(bench
                .test
                .core
                .backend()
                .last_transcript()
                .unwrap()
                .is_none());
        }
    }

    const THREAD_PROBE: &str = "SCRIBE_THREAD_PROBE";

    /// The threads of this process, where the platform can count them.
    fn thread_count() -> Option<usize> {
        #[cfg(target_os = "linux")]
        {
            Some(std::fs::read_dir("/proc/self/task").ok()?.count())
        }
        #[cfg(windows)]
        {
            use windows::Win32::{
                Foundation::CloseHandle,
                System::{
                    Diagnostics::ToolHelp::{
                        CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD,
                        THREADENTRY32,
                    },
                    Threading::GetCurrentProcessId,
                },
            };
            // SAFETY: a snapshot handle of our own, walked with an entry
            // sized as the API asks, then closed.
            unsafe {
                let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0).ok()?;
                let process = GetCurrentProcessId();
                let mut entry = THREADENTRY32 {
                    dwSize: std::mem::size_of::<THREADENTRY32>() as u32,
                    ..Default::default()
                };
                let mut count = 0;
                let mut more = Thread32First(snapshot, &mut entry).is_ok();
                while more {
                    if entry.th32OwnerProcessID == process {
                        count += 1;
                    }
                    more = Thread32Next(snapshot, &mut entry).is_ok();
                }
                let _ = CloseHandle(snapshot);
                Some(count)
            }
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            None
        }
    }

    /// Run alone in a process of its own by
    /// [`quick_dictations_leave_no_threads_behind`]: one dictation to start
    /// what lives on, then five more, and the threads once they are done.
    #[test]
    #[ignore = "run by quick_dictations_leave_no_threads_behind"]
    fn thread_probe() {
        if std::env::var_os(THREAD_PROBE).is_none() {
            return;
        }
        let bench = Bench::new();
        bench.microphone(&room_noise(2_000), Some(DEVICE));
        let dictation = || {
            bench.press(Intent::Toggle);
            bench.wait_recording();
            std::thread::sleep(Duration::from_millis(150));
            bench.press(Intent::Cancel);
            bench.wait_idle(5_000);
        };
        // Past the dictations that teach Scribe the microphone, so all five
        // after are alike.
        for _ in 0..=crate::mic_check::LEARNED_AFTER {
            dictation();
        }
        let settled = || {
            // Threads end a little after the dictation is done (the
            // stream's, the recording's writer): the count that holds.
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut count = thread_count().unwrap();
            let mut since = Instant::now();
            while Instant::now() < deadline && since.elapsed() < Duration::from_secs(1) {
                std::thread::sleep(Duration::from_millis(20));
                let now = thread_count().unwrap();
                if now != count {
                    count = now;
                    since = Instant::now();
                }
            }
            count
        };
        let before = settled();
        for _ in 0..5 {
            dictation();
        }
        let after = settled();
        println!("THREADS before={before} after={after}");
    }

    /// Quick dictations leave no thread behind: after five, the process has
    /// no more threads than after the first, give or take the system's own
    /// pool threads (a sleeping ceiling timer per
    /// recording used to stay for the whole ceiling, an hour).
    #[test]
    fn quick_dictations_leave_no_threads_behind() {
        if thread_count().is_none() {
            return;
        }
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "audio::live_check_end_to_end::thread_probe",
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(THREAD_PROBE, "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success(),
            "the thread probe failed:\n{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let line = stdout
            .lines()
            .find_map(|line| line.split_once("THREADS ").map(|(_, counts)| counts))
            .unwrap_or_else(|| panic!("no thread count in:\n{stdout}"));
        let count = |name: &str| -> usize {
            line.split_whitespace()
                .find_map(|pair| pair.strip_prefix(&format!("{name}=")))
                .unwrap()
                .parse()
                .unwrap()
        };
        // The count is the whole process's (Toolhelp on Windows), the
        // system's own pool threads included, which come and go on their
        // own: up to 2 more is that. The ceiling timers this guards
        // against left one per dictation, 4 more after five.
        assert!(
            count("after") <= count("before") + THREADS_THE_SYSTEM_MAY_ADD,
            "five dictations left threads behind: {line}"
        );
    }

    /// Threads the system's own pools may add between two counts.
    const THREADS_THE_SYSTEM_MAY_ADD: usize = 2;

    // -- where the text goes: the app in front at the stop ------------------
    //
    // Tests have no speech model, so these dictations end before any paste
    // and the target the stop chose stays for the test to read.

    const START_APP: PasteTarget = PasteTarget {
        window: 0x10,
        process_id: 100,
    };
    const STOP_APP: PasteTarget = PasteTarget {
        window: 0x20,
        process_id: 200,
    };
    const EARLIER: PasteTarget = PasteTarget {
        window: 0x30,
        process_id: 300,
    };

    fn app(target: PasteTarget) -> StopTarget {
        StopTarget::App(target)
    }

    impl Bench {
        /// The app the system reports in front from now on.
        fn in_front(&self, target: PasteTarget) {
            self.reads(&[app(target)]);
        }

        /// What the next reads of the window in front find, in order (the
        /// last one again after that).
        fn reads(&self, reads: &[StopTarget]) {
            *self.test.core.backend().test_foreground.lock().unwrap() = reads.to_vec();
        }

        fn take_paste_target(&self) -> Option<StopTarget> {
            self.test.core.backend().take_paste_target()
        }

        fn session_id(&self) -> String {
            self.test
                .core
                .backend()
                .audio()
                .unwrap()
                .active_session_id()
                .unwrap()
                .to_owned()
        }
    }

    /// The owner's case: he starts a dictation while a video plays, clicks
    /// into the app he means, and stops there. The text goes there, not to
    /// the app he started in, and nothing from an earlier dictation carries
    /// over.
    #[test]
    fn a_stop_in_another_app_pastes_there_not_where_it_started() {
        let bench = Bench::new();
        bench.microphone(&room_noise(2_000), None);
        bench
            .test
            .core
            .backend()
            .set_paste_target(Some(app(EARLIER)));
        bench.in_front(START_APP);

        bench.press(Intent::Toggle);
        bench.wait_recording();
        assert_eq!(bench.take_paste_target(), None, "the start chose a target");

        bench.in_front(STOP_APP);
        bench.press(Intent::Toggle);
        bench.wait_settled(10_000);
        assert_eq!(bench.take_paste_target(), Some(app(STOP_APP)));
    }

    /// No window readable at the press (Alt+Tab in the middle of a switch):
    /// the stop reads again after the last word's grace, and takes the app
    /// in front then.
    #[test]
    fn an_unreadable_window_at_the_stop_is_read_again_after_the_grace() {
        let bench = Bench::new();
        bench.microphone(&room_noise(2_000), None);
        bench.in_front(START_APP);
        bench.press(Intent::Toggle);
        bench.wait_recording();

        bench.reads(&[StopTarget::Unknown, app(STOP_APP)]);
        bench.press(Intent::Toggle);
        bench.wait_settled(10_000);
        // Only the second read finds the app.
        assert_eq!(bench.take_paste_target(), Some(app(STOP_APP)));
    }

    /// Still nothing readable after the grace: the stop pins "unknown", which
    /// never pastes (`output::paste_block_reason`), rather than nothing,
    /// which would paste wherever the text lands later.
    #[test]
    fn a_window_still_unreadable_after_the_grace_pins_unknown() {
        let bench = Bench::new();
        bench.microphone(&room_noise(2_000), None);
        bench.in_front(START_APP);
        bench.press(Intent::Toggle);
        bench.wait_recording();

        bench.reads(&[StopTarget::Unknown]);
        bench.press(Intent::Toggle);
        bench.wait_settled(10_000);
        assert_eq!(bench.take_paste_target(), Some(StopTarget::Unknown));
    }

    /// A hold-to-talk release is a stop like the toggle's.
    #[test]
    fn a_hold_to_talk_release_pastes_into_the_app_in_front_at_the_release() {
        let bench = Bench::new();
        bench.microphone(&room_noise(2_000), None);
        bench.in_front(START_APP);

        bench.press(Intent::StartHold);
        bench.wait_recording();
        bench.in_front(STOP_APP);
        bench.press(Intent::Stop);
        bench.wait_settled(10_000);
        assert_eq!(bench.take_paste_target(), Some(app(STOP_APP)));
    }

    /// A stop Scribe makes itself (silence, the length limit) has no press:
    /// the text goes to the app in front when it stops.
    #[test]
    fn a_stop_scribe_makes_itself_pastes_into_the_app_in_front_then() {
        let bench = Bench::new();
        bench.microphone(&room_noise(2_000), None);
        bench.in_front(START_APP);

        bench.press(Intent::Toggle);
        bench.wait_recording();
        let session_id = bench.session_id();
        bench.in_front(STOP_APP);
        bench
            .test
            .core
            .dictation_worker()
            .send(DictationCommand::FinishTimedOut { session_id });
        bench.wait_settled(10_000);
        assert_eq!(bench.take_paste_target(), Some(app(STOP_APP)));
    }
}
