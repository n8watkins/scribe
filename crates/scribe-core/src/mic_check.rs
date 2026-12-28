//! Telling the user their microphone is off, instead of recording silence.
//!
//! Four checks:
//!
//! - **At the key press**, before a recording starts: is the microphone
//!   Scribe is about to record from muted in Windows, does a Windows privacy
//!   switch block it, or is there no microphone at all? If so nothing is
//!   recorded and no start cue plays. The check reads the system through
//!   [`MicStateSource`]; when a read fails it is logged and the recording
//!   starts as it always did, so a broken check can never stop a working
//!   microphone.
//! - **In the first moments of a recording** ([`LiveWatch`]): many headset
//!   and USB mute switches send exact zeros that Windows doesn't report as a
//!   mute. For a microphone Scribe has learned answers at once
//!   ([`MicMemory`]), the start cue waits for its first sound, and when
//!   [`SILENT_START`] of audio passes with nothing but zeros the recording
//!   ends there: nothing is transcribed and only the error cue plays.
//! - **While it records**: a learned microphone that sent sound and then
//!   exact zeros for [`SILENT_STRETCH`] may have been muted mid-sentence. The
//!   user is told once ([`MicOff::WentSilent`]) and the recording goes on:
//!   some microphones send exact zeros in every pause, so zeros in the middle
//!   of a recording are silence like any other, and the user's own silence
//!   limit or key ends it, not this check. A stream that errors (unplugged,
//!   disabled) or stops delivering audio for [`STALLED_AFTER`] does end it, as
//!   [`MicOff::Lost`] (`audio.rs`).
//! - **When a recording ends**: a dictation that was digital silence from
//!   start to stop ([`is_digital_silence`]) is not transcribed, and the user
//!   is told to check the mute switch in place of "Nothing heard". This
//!   covers microphones Scribe hasn't learned yet, and ones known to send
//!   zeros in normal use (noise gates, Bluetooth headsets switching profiles).
//!
//! A real microphone, even in a quiet room, has a noise floor well above
//! [`DIGITAL_SILENCE_PEAK`], unless something behind it (the driver, a noise
//! gate) turns a pause into zeros. In every case the user hears the error cue
//! (if sounds are on), gets a system notification naming the cause (not
//! repeated for the same cause within [`NOTIFY_AGAIN_AFTER`]), and the
//! windows get `scribe:microphone-off`.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

use crate::{dictation_state::Parts, error::CommandError, events::CoreEvent};

/// Logged (with the reason and message) whenever Scribe tells the user the
/// microphone is off. The Windows end-to-end job looks for it.
pub const MIC_OFF_LOG: &str = "Microphone off";

/// A sample at or under this level is digital silence. 16-bit audio's
/// smallest step is about 3e-5, so only exact zeros (or a float device's
/// rounding dust) pass; any real microphone's noise floor is far above it.
pub const DIGITAL_SILENCE_PEAK: f32 = 1e-6;

/// A press-time check slower than this is logged as a warning.
const SLOW_CHECK: Duration = Duration::from_millis(50);

/// Audio of nothing but zeros after which a recording from a learned
/// microphone ([`MicMemory::watches`]) ends as [`MicOff::Silent`]. Counted
/// in captured audio, not wall time. Three times [`PROMPT_START`], the most
/// a learned microphone ever took to send its first sound.
pub const SILENT_START: Duration = Duration::from_millis(300);

/// A start whose first sound came later than this, or a gap of exact zeros
/// this long between sounds, means the device sends zeros in normal use (a
/// noise gate, a Bluetooth headset switching profiles, a slow driver): it is
/// never cut short for silence.
pub const PROMPT_START: Duration = Duration::from_millis(100);

/// Exact zeros this long after a learned microphone sent sound: its mute
/// switch may have been flipped while recording, so the user is told. It can
/// also be a pause: some microphones send exact zeros in every one, so this
/// never ends the recording, and it is longer than people usually pause.
pub const SILENT_STRETCH: Duration = Duration::from_secs(10);

/// No audio from the capture stream for this long after its first buffer
/// (no error either): the microphone is gone. WASAPI delivers a buffer
/// about every 10 ms.
pub const STALLED_AFTER: Duration = Duration::from_secs(3);

/// No audio at all since the stream started, for this long: the microphone
/// never came up. Longer than [`STALLED_AFTER`], since a Bluetooth headset
/// switching to its hands-free profile can take seconds before its first
/// buffer.
pub const NEVER_STARTED_AFTER: Duration = Duration::from_secs(10);

/// The two no-audio limits a recording runs with: [`STALLED_AFTER`] and
/// [`NEVER_STARTED_AFTER`], except in a test that shortens them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NoAudioLimits {
    pub stalled_after: Duration,
    pub never_started_after: Duration,
}

impl Default for NoAudioLimits {
    fn default() -> Self {
        Self {
            stalled_after: STALLED_AFTER,
            never_started_after: NEVER_STARTED_AFTER,
        }
    }
}

/// Recordings that started at once, with no zeros between sounds, before a
/// device is watched from its first moments.
pub const LEARNED_AFTER: u32 = 3;

/// The notification for one cause is shown once in this long, so pressing
/// the key again (or a repeating key) doesn't stack notifications. The error
/// cue still plays for every press.
pub const NOTIFY_AGAIN_AFTER: Duration = Duration::from_secs(10);

/// Why the microphone can't be heard.
///
/// Every variant has an error code ([`MicOff::code`]), a user message
/// (`MicOff::message`) and a notification title (`MicOff::notification_title`),
/// all in the `impl` below, and one log line, written by [`announce`] as
/// `Microphone off (<code>): <message>` ([`MIC_OFF_LOG`]).
/// `docs/MICROPHONE-OFF.md` lists them all, and the frontend's
/// `MICROPHONE_OFF_CODES` (`app/src/backend.ts`) mirrors the codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MicOff {
    /// The capture endpoint is muted in Windows.
    /// Code, message and title: the `impl` below. Log line: [`announce`].
    Muted,
    /// Windows' device-wide "Microphone access" privacy switch is off.
    /// Code, message and title: the `impl` below. Log line: [`announce`].
    AccessOff,
    /// Windows' "Let desktop apps access your microphone" switch is off.
    /// Code, message and title: the `impl` below. Log line: [`announce`].
    DesktopAppsBlocked,
    /// There is no microphone to record from.
    /// Code, message and title: the `impl` below. Log line: [`announce`].
    /// The start path also gets it from the device lookup
    /// (`audio::no_microphone`).
    Missing,
    /// The microphone sent nothing but digital silence (a hardware mute
    /// switch Windows doesn't know about). Found in the first moments of a
    /// recording for a learned microphone ([`LiveWatch`]), otherwise when the
    /// recording ends (`dictation.rs`).
    /// Code, message and title: the `impl` below. Log line: [`announce`].
    Silent,
    /// A learned microphone sent sound and then only digital silence for
    /// [`SILENT_STRETCH`] ([`LiveWatch`]). The only reason that ends nothing:
    /// the recording goes on.
    /// Code, message and title: the `impl` below. Log line: [`announce`].
    WentSilent,
    /// The microphone went away while recording: its stream errored
    /// (unplugged, disabled) or stopped delivering audio (`audio.rs`).
    /// Code, message and title: the `impl` below. Log line: [`announce`].
    Lost,
}

impl MicOff {
    const ALL: [MicOff; 7] = [
        MicOff::Muted,
        MicOff::AccessOff,
        MicOff::DesktopAppsBlocked,
        MicOff::Missing,
        MicOff::Silent,
        MicOff::WentSilent,
        MicOff::Lost,
    ];

    /// The error code a start that was refused for this reason fails with.
    /// `Missing` keeps the code the device lookup always used.
    pub fn code(self) -> &'static str {
        match self {
            MicOff::Muted => "microphone_muted",
            MicOff::AccessOff => "microphone_access_off",
            MicOff::DesktopAppsBlocked => "microphone_blocked",
            MicOff::Missing => "no_microphone_selected",
            MicOff::Silent => "microphone_silent",
            MicOff::WentSilent => "microphone_went_silent",
            MicOff::Lost => "microphone_lost",
        }
    }

    /// The reason behind an error code from [`MicOff::code`].
    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|off| off.code() == code)
    }

    /// One plain sentence naming the cause: the notification's text and the
    /// event's message.
    pub fn message(self) -> &'static str {
        match self {
            MicOff::Muted => "Your microphone is muted in Windows.",
            MicOff::AccessOff => {
                "Microphone access is turned off for this device in Windows privacy settings."
            }
            MicOff::DesktopAppsBlocked => "Windows is blocking microphone access for desktop apps.",
            MicOff::Missing => {
                "No microphone is available. Connect or enable a microphone, then try again."
            }
            // macOS sends silence when the app has no microphone permission,
            // and that is far likelier than a mute switch there.
            #[cfg(target_os = "macos")]
            MicOff::Silent => {
                "Your microphone is sending no sound. Check that Scribe is allowed to use it in System Settings > Privacy & Security > Microphone."
            }
            #[cfg(not(target_os = "macos"))]
            MicOff::Silent => "Your microphone is sending no sound. Check its mute switch.",
            MicOff::WentSilent => {
                "Your microphone went silent. Check its mute switch. Scribe is still recording."
            }
            MicOff::Lost => {
                "Your microphone stopped sending audio. What you said before that is saved in History."
            }
        }
    }

    pub(crate) fn notification_title(self) -> &'static str {
        match self {
            MicOff::Silent | MicOff::WentSilent => "Scribe can't hear your microphone",
            MicOff::Lost => "Scribe lost your microphone",
            _ => "Scribe didn't record",
        }
    }

    /// The error a refused start returns to a caller that waits for it.
    pub fn error(self) -> CommandError {
        CommandError::new(self.code(), self.message())
    }
}

/// The capture device a recording is about to use, as the mute check needs
/// it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureEndpoint<'a> {
    /// The Windows endpoint id of the chosen device.
    Id(&'a str),
    /// The system's default capture device (what cpal records from when no
    /// device id is known and the device is the default).
    Default,
    /// Can't tell: the mute is not checked.
    Unknown,
}

/// Where the press-time check reads the microphone's state. The system in
/// the app; a fake in tests and in the end-to-end build's test audio.
pub(crate) trait MicStateSource {
    /// Which privacy switch, if any, blocks the microphone.
    fn privacy_block(&self) -> Result<Option<MicOff>, String>;
    /// Whether `endpoint` is muted; `None` when not known.
    fn endpoint_muted(&self, endpoint: CaptureEndpoint<'_>) -> Result<Option<bool>, String>;
}

/// The real system, through the platform layer.
pub(crate) struct SystemMicState;

impl MicStateSource for SystemMicState {
    fn privacy_block(&self) -> Result<Option<MicOff>, String> {
        crate::platform::microphone_privacy_block()
    }

    fn endpoint_muted(&self, endpoint: CaptureEndpoint<'_>) -> Result<Option<bool>, String> {
        crate::platform::capture_endpoint_muted(endpoint)
    }
}

/// The press-time check: why the microphone can't be heard, or `None` to
/// record as usual. A read that fails counts as "not off": it is logged and
/// never blocks a recording.
pub(crate) fn check_before_recording(
    source: &dyn MicStateSource,
    endpoint: CaptureEndpoint<'_>,
) -> Option<MicOff> {
    let started = Instant::now();
    let off = match source.privacy_block() {
        Ok(block) => block,
        Err(error) => {
            log::warn!("Could not read the microphone privacy settings, recording anyway: {error}");
            None
        }
    }
    .or_else(|| match source.endpoint_muted(endpoint) {
        Ok(Some(true)) => Some(MicOff::Muted),
        Ok(_) => None,
        Err(error) => {
            log::warn!("Could not read whether the microphone is muted, recording anyway: {error}");
            None
        }
    });
    let elapsed = started.elapsed();
    if elapsed > SLOW_CHECK {
        log::warn!("The microphone check took {elapsed:?} ({endpoint:?})");
    } else {
        log::debug!("Microphone check: {off:?} in {elapsed:?} ({endpoint:?})");
    }
    off
}

/// The `scribe:microphone-off` payload.
#[derive(Debug, Clone, Serialize)]
pub struct MicrophoneOffPayload {
    pub reason: MicOff,
    pub message: String,
}

/// Tells the user the microphone is off: the error cue (it follows the
/// Sounds setting), a system notification (always, since the user pressed a
/// key in another app and nothing else would tell them; once per cause in
/// [`NOTIFY_AGAIN_AFTER`], so repeated presses don't stack them), and
/// `scribe:microphone-off` for the windows.
pub(crate) fn announce(parts: Parts, off: MicOff) {
    log::warn!("{MIC_OFF_LOG} ({}): {}", off.code(), off.message());
    crate::sounds::play(parts.backend, crate::sounds::Cue::Error);
    parts
        .host
        .emit(CoreEvent::MicrophoneOff(MicrophoneOffPayload {
            reason: off,
            message: off.message().to_string(),
        }));
    let title = off.notification_title();
    if !parts
        .backend
        .mic_off_notifications()
        .should_notify(off.code(), Instant::now())
    {
        log::info!("Not showing the \"{title}\" notification again so soon");
        return;
    }
    if let Err(error) = parts.host.notify(title, off.message()) {
        log::warn!("Could not show the \"{title}\" notification: {error}");
    }
}

/// When each notification of a refused or ended recording was last shown (a
/// microphone that is off, a speech model that is not there), so one cause
/// is shown once in [`NOTIFY_AGAIN_AFTER`]. Held by the backend.
#[derive(Debug, Default)]
pub struct MicOffNotifications(Mutex<HashMap<String, Instant>>);

impl MicOffNotifications {
    /// Whether to show the notification of the cause with this error code
    /// `now`; remembers it when so.
    pub(crate) fn should_notify(&self, code: &str, now: Instant) -> bool {
        let mut shown = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if shown
            .get(code)
            .is_some_and(|last| now.saturating_duration_since(*last) < NOTIFY_AGAIN_AFTER)
        {
            return false;
        }
        shown.insert(code.to_string(), now);
        true
    }
}

// --- The live check ---------------------------------------------------------

/// What [`LiveWatch`] noticed in a chunk of captured audio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LiveSignal {
    /// The first sound of the recording: the microphone works. The deferred
    /// start cue plays now.
    Alive,
    /// A watched microphone sent [`SILENT_START`] of nothing but zeros.
    SilentFromStart,
    /// A watched microphone sent sound, then [`SILENT_STRETCH`] of zeros.
    /// Once per recording, which goes on.
    WentSilent,
}

/// How a recording's device behaved, for [`MicMemory::learn`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Observation {
    /// It sent some sound.
    pub heard_sound: bool,
    /// Its first sound came within [`PROMPT_START`].
    pub prompt: bool,
    /// Gaps of exact zeros between sounds that lasted [`PROMPT_START`] to
    /// [`SHORT_GAP`]: what a noise gate makes in every pause.
    pub short_gaps: u32,
    /// Longer gaps of zeros between sounds: a mute switch flipped off and on.
    pub long_gaps: u32,
}

impl Observation {
    /// It sent exact zeros after its first sound, for [`PROMPT_START`] or
    /// longer.
    fn sent_zeros_after_sound(&self) -> bool {
        self.short_gaps + self.long_gaps > 0
    }
}

/// The longest gap of zeros between sounds that counts as a noise gate's
/// pause rather than a mute switch flipped off and on: every pause too short
/// to be told as a mute.
pub const SHORT_GAP: Duration = SILENT_STRETCH;

/// What one recording says about its device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// Answered at once, no zero gaps between sounds.
    Clean,
    /// Two or more short zero gaps between sounds: a noise gate's pattern.
    GateLike,
    /// Nothing to learn either way: a late first sound (Bluetooth profile
    /// switch, or a press while muted, then unmuted), one gap (a mute switch
    /// flipped off and on), or no sound at all.
    Neutral,
}

impl Observation {
    pub(crate) fn verdict(&self) -> Verdict {
        if !self.heard_sound {
            Verdict::Neutral
        } else if self.short_gaps >= 2 {
            Verdict::GateLike
        } else if self.prompt && self.short_gaps == 0 && self.long_gaps == 0 {
            Verdict::Clean
        } else {
            Verdict::Neutral
        }
    }
}

/// Watches one recording's audio as it arrives. Pure, so its rules are unit
/// tested; the recording worker acts on its signals.
#[derive(Debug)]
pub(crate) struct LiveWatch {
    /// The device is learned ([`MicMemory::watches`]): the silence signals
    /// may fire. [`LiveSignal::Alive`] fires either way.
    watched: bool,
    silent_start: u64,
    prompt_start: u64,
    silent_stretch: u64,
    short_gap: u64,
    seen: u64,
    first_sound: Option<u64>,
    zero_run: u64,
    short_gaps: u32,
    long_gaps: u32,
    fired: bool,
}

impl LiveWatch {
    pub(crate) fn new(watched: bool, sample_rate: u32) -> Self {
        let samples =
            |duration: Duration| (sample_rate as u128 * duration.as_millis() / 1_000).max(1) as u64;
        Self {
            watched,
            silent_start: samples(SILENT_START),
            prompt_start: samples(PROMPT_START),
            silent_stretch: samples(SILENT_STRETCH),
            short_gap: samples(SHORT_GAP),
            seen: 0,
            first_sound: None,
            zero_run: 0,
            short_gaps: 0,
            long_gaps: 0,
            fired: false,
        }
    }

    /// Takes the next chunk of mono samples; at most one signal per chunk.
    pub(crate) fn observe(&mut self, samples: &[f32]) -> Option<LiveSignal> {
        let mut alive = false;
        for sample in samples {
            if is_sound(*sample) {
                if self.first_sound.is_none() {
                    self.first_sound = Some(self.seen);
                    alive = true;
                } else if self.zero_run > self.short_gap {
                    self.long_gaps += 1;
                } else if self.zero_run >= self.prompt_start {
                    self.short_gaps += 1;
                }
                self.zero_run = 0;
            } else {
                self.zero_run += 1;
            }
            self.seen += 1;
        }
        if alive {
            return Some(LiveSignal::Alive);
        }
        if !self.watched || self.fired {
            return None;
        }
        let signal = match self.first_sound {
            None if self.seen >= self.silent_start => Some(LiveSignal::SilentFromStart),
            Some(_) if self.zero_run >= self.silent_stretch => Some(LiveSignal::WentSilent),
            _ => None,
        };
        self.fired = signal.is_some();
        signal
    }

    /// How the device behaved over the whole recording.
    pub(crate) fn observation(&self) -> Observation {
        // A run of zeros still open at the end counts as a gap too: a
        // recording stopped while muted must not look like a clean one, or a
        // muted device would learn to be watched.
        let open = if self.first_sound.is_some() && self.zero_run >= self.prompt_start {
            Some(self.zero_run > self.short_gap)
        } else {
            None
        };
        Observation {
            heard_sound: self.first_sound.is_some(),
            prompt: self
                .first_sound
                .is_some_and(|first| first < self.prompt_start),
            short_gaps: self.short_gaps + u32::from(open == Some(false)),
            long_gaps: self.long_gaps + u32::from(open == Some(true)),
        }
    }
}

fn is_sound(sample: f32) -> bool {
    !sample.is_finite() || sample.abs() > DIGITAL_SILENCE_PEAK
}

/// What Scribe has learned about one capture device.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct DeviceRecord {
    /// Clean recordings ([`Verdict::Clean`]) in a row, up to
    /// [`RELEARN_AFTER`].
    prompt_starts: u32,
    /// Gate-like recordings ([`Verdict::GateLike`]) since the device was
    /// last marked or cleared.
    gate_like: u32,
    /// Marked as sending zeros in normal use (a noise gate): watched again
    /// only after [`RELEARN_AFTER`] clean recordings in a row, which also
    /// clears this.
    sends_zeros: bool,
}

/// Which capture devices answer at once and never send zeros while working,
/// so silence from them can be called a mute within [`SILENT_START`]. A
/// device is watched after [`LEARNED_AFTER`] clean recordings in a row.
///
/// A noise gate and a mute switch both send zeros between sounds, but not
/// the same way: a gate makes short gaps in every pause, recording after
/// recording; a mute switch makes one long gap, or a late first sound. So a
/// device is marked as sending zeros only after [`GATE_LIKE_RECORDINGS`]
/// recordings that each had two or more short gaps ([`Verdict::GateLike`]),
/// and a mute flip or a muted press teaches nothing ([`Verdict::Neutral`]).
/// A marked device keeps the end-of-recording check only until
/// [`RELEARN_AFTER`] clean recordings in a row, and there any zeros after its
/// first sound start the row over: it is known to send them in pauses, so
/// they are more of the same, not a mute flip. Kept in
/// `microphones.json` in the app data folder; a file that can't be read or
/// written only means relearning.
#[derive(Debug, Default)]
pub struct MicMemory {
    path: Option<PathBuf>,
    devices: Mutex<HashMap<String, DeviceRecord>>,
}

impl MicMemory {
    /// The file name in the app data folder.
    pub const FILE_NAME: &'static str = "microphones.json";

    /// Reads what was learned from `path`.
    pub fn open(path: PathBuf) -> Self {
        let devices = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        Self {
            path: Some(path),
            devices: Mutex::new(devices),
        }
    }

    fn devices(&self) -> std::sync::MutexGuard<'_, HashMap<String, DeviceRecord>> {
        self.devices
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Whether recordings from `device_id` are watched from the start.
    pub(crate) fn watches(&self, device_id: &str) -> bool {
        self.devices()
            .get(device_id)
            .is_some_and(DeviceRecord::watched)
    }

    /// Learns from a finished recording. One with no sound at all teaches
    /// nothing (it was muted, or ended before the first buffer).
    pub(crate) fn learn(&self, device_id: &str, observation: Observation) {
        let verdict = observation.verdict();
        if verdict == Verdict::Neutral && !observation.sent_zeros_after_sound() {
            return;
        }
        let snapshot = {
            let mut devices = self.devices();
            let record = devices.entry(device_id.to_string()).or_default();
            let before = *record;
            if record.sends_zeros && observation.sent_zeros_after_sound() {
                record.prompt_starts = 0;
            }
            match verdict {
                Verdict::Clean => {
                    record.prompt_starts =
                        record.prompt_starts.saturating_add(1).min(RELEARN_AFTER);
                    if record.prompt_starts >= RELEARN_AFTER {
                        record.sends_zeros = false;
                        record.gate_like = 0;
                    }
                }
                Verdict::GateLike => {
                    record.gate_like = record.gate_like.saturating_add(1);
                    if record.gate_like >= GATE_LIKE_RECORDINGS {
                        record.sends_zeros = true;
                        record.gate_like = 0;
                        record.prompt_starts = 0;
                    }
                }
                Verdict::Neutral => {}
            }
            match (before.watched(), record.watched()) {
                (true, false) => log::info!(
                    "Microphone {device_id} sent zeros in normal use; no longer watched for a mute switch"
                ),
                (false, true) => log::info!("Microphone {device_id} is now watched for a mute switch"),
                _ => {}
            }
            (before != *record).then(|| devices.clone())
        };
        if let (Some(devices), Some(path)) = (snapshot, &self.path) {
            save_devices(path, &devices);
        }
    }
}

/// Gate-like recordings before a device is marked as sending zeros.
pub const GATE_LIKE_RECORDINGS: u32 = 2;

/// Clean recordings in a row before a marked device is watched again. A
/// device with a noise gate rarely manages this many with no pause in any of
/// them; a mic marked by mistake is back in a day's normal use.
pub const RELEARN_AFTER: u32 = 8;

impl DeviceRecord {
    fn watched(&self) -> bool {
        let needed = if self.sends_zeros {
            RELEARN_AFTER
        } else {
            LEARNED_AFTER
        };
        self.prompt_starts >= needed
    }
}

fn save_devices(path: &Path, devices: &HashMap<String, DeviceRecord>) {
    let saved = serde_json::to_string_pretty(devices)
        .map_err(|error| error.to_string())
        .and_then(|text| {
            if let Some(folder) = path.parent() {
                std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
            }
            // Unique per write: Scribe and Scribe Beta can share the folder.
            let unique = format!(
                "json.{}-{}.tmp",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|elapsed| elapsed.as_nanos())
                    .unwrap_or_default()
            );
            let temporary = path.with_extension(unique);
            std::fs::write(&temporary, text).map_err(|error| error.to_string())?;
            std::fs::rename(&temporary, path).map_err(|error| error.to_string())
        });
    if let Err(error) = saved {
        log::warn!("Could not save {}: {error}", path.display());
    }
}

/// Whether a whole recording, start to stop, was digital silence: some audio,
/// and every sample at or under [`DIGITAL_SILENCE_PEAK`]. Decided once the
/// recording has ended, never while it runs: microphones legitimately send
/// exact zeros for a while (a Bluetooth headset switching profiles, a noise
/// gate such as NVIDIA Broadcast, Krisp or Voicemeeter, WASAPI buffers
/// flagged silent, a person who pauses before speaking), so a recording is
/// only called silent when nothing at all came through.
pub fn is_digital_silence(samples: &[f32]) -> bool {
    let mut silence = DigitalSilence::default();
    silence.observe(samples);
    silence.whole_recording()
}

fn is_silent_sample(sample: &f32) -> bool {
    sample.is_finite() && sample.abs() <= DIGITAL_SILENCE_PEAK
}

/// [`is_digital_silence`] over a recording that arrives in buffers, so it
/// need not be kept whole.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DigitalSilence {
    heard_any: bool,
    all_silent: bool,
}

impl Default for DigitalSilence {
    fn default() -> Self {
        Self {
            heard_any: false,
            all_silent: true,
        }
    }
}

impl DigitalSilence {
    pub(crate) fn observe(&mut self, samples: &[f32]) {
        self.heard_any |= !samples.is_empty();
        self.all_silent = self.all_silent && samples.iter().all(is_silent_sample);
    }

    /// Whether everything observed, start to stop, was digital silence.
    pub(crate) fn whole_recording(self) -> bool {
        self.heard_any && self.all_silent
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dictation_state::test_parts::Fixture;
    use crate::host::HostCall;
    use serde_json::json;
    use std::cell::Cell;

    /// A fake system: what each read returns, and how often it was asked.
    struct Fake {
        block: Result<Option<MicOff>, String>,
        muted: Result<Option<bool>, String>,
        mute_reads: Cell<usize>,
    }

    impl Fake {
        fn new(block: Result<Option<MicOff>, String>, muted: Result<Option<bool>, String>) -> Self {
            Self {
                block,
                muted,
                mute_reads: Cell::new(0),
            }
        }
    }

    impl MicStateSource for Fake {
        fn privacy_block(&self) -> Result<Option<MicOff>, String> {
            self.block.clone()
        }

        fn endpoint_muted(&self, _endpoint: CaptureEndpoint<'_>) -> Result<Option<bool>, String> {
            self.mute_reads.set(self.mute_reads.get() + 1);
            self.muted.clone()
        }
    }

    const MIC: CaptureEndpoint<'static> = CaptureEndpoint::Id("{0.0.1.00000000}.{mic}");

    #[test]
    fn a_working_microphone_records() {
        assert_eq!(
            check_before_recording(&Fake::new(Ok(None), Ok(Some(false))), MIC),
            None
        );
    }

    #[test]
    fn a_muted_microphone_does_not_record() {
        assert_eq!(
            check_before_recording(&Fake::new(Ok(None), Ok(Some(true))), MIC),
            Some(MicOff::Muted)
        );
    }

    #[test]
    fn a_blocked_microphone_does_not_record_and_says_which_switch() {
        for block in [MicOff::AccessOff, MicOff::DesktopAppsBlocked] {
            let fake = Fake::new(Ok(Some(block)), Ok(Some(false)));
            assert_eq!(check_before_recording(&fake, MIC), Some(block));
            assert_eq!(fake.mute_reads.get(), 0, "the block is enough");
        }
    }

    #[test]
    fn an_unknown_state_records() {
        for endpoint in [MIC, CaptureEndpoint::Default, CaptureEndpoint::Unknown] {
            assert_eq!(
                check_before_recording(&Fake::new(Ok(None), Ok(None)), endpoint),
                None
            );
        }
    }

    #[test]
    fn a_failed_check_records() {
        fn failed<T>() -> Result<T, String> {
            Err("COM is having a bad day".to_string())
        }
        assert_eq!(
            check_before_recording(&Fake::new(failed(), failed()), MIC),
            None
        );
        assert_eq!(
            check_before_recording(&Fake::new(failed(), Ok(Some(false))), MIC),
            None
        );
        // A failed privacy read doesn't hide a mute it can still see.
        assert_eq!(
            check_before_recording(&Fake::new(failed(), Ok(Some(true))), MIC),
            Some(MicOff::Muted)
        );
        assert_eq!(
            check_before_recording(&Fake::new(Ok(None), failed()), MIC),
            None
        );
    }

    #[test]
    fn a_missing_microphone_is_the_device_lookups_error() {
        // `audio::select_input_device` fails with this code when there is
        // no device at all; the start path maps it back.
        assert_eq!(
            MicOff::from_code("no_microphone_selected"),
            Some(MicOff::Missing)
        );
        assert_eq!(MicOff::from_code("recording_failed"), None);
        for off in MicOff::ALL {
            assert_eq!(MicOff::from_code(off.code()), Some(off));
            assert_eq!(off.error().code, off.code());
            assert!(off.message().ends_with('.'));
        }
    }

    /// Adding a variant fails to compile here until it is given a message,
    /// and fails the test until it is listed in `ALL` and in the docs page.
    #[test]
    fn every_reason_has_a_code_a_message_a_title_and_a_docs_entry() {
        let docs = include_str!("../../../docs/MICROPHONE-OFF.md");
        let mut seen = 0;
        for off in MicOff::ALL {
            let (message, title) = match off {
                MicOff::Muted
                | MicOff::AccessOff
                | MicOff::DesktopAppsBlocked
                | MicOff::Missing
                | MicOff::Silent
                | MicOff::WentSilent
                | MicOff::Lost => (off.message(), off.notification_title()),
            };
            assert!(!message.is_empty() && !title.is_empty(), "{off:?}");
            // The code, not the exact words, is what the docs are held to.
            assert!(
                docs.contains(&format!("`{}`", off.code())),
                "docs/MICROPHONE-OFF.md does not list {}",
                off.code()
            );
            seen += 1;
        }
        assert_eq!(seen, 7, "a new reason must be added to ALL");
    }

    #[test]
    fn announcing_plays_the_error_cue_notifies_and_tells_the_windows() {
        let fixture = Fixture::new();
        crate::sounds::tests::take_played();
        announce(fixture.parts(), MicOff::Muted);
        assert_eq!(
            crate::sounds::tests::take_played(),
            [crate::sounds::Cue::Error]
        );
        assert_eq!(
            fixture.sent(),
            [(
                "scribe:microphone-off",
                json!({"reason": "muted", "message": "Your microphone is muted in Windows."})
            )]
        );
        assert!(fixture.recorder.calls().contains(&HostCall::Notify {
            title: "Scribe didn't record".into(),
            body: "Your microphone is muted in Windows.".into(),
        }));
    }

    #[test]
    fn the_notification_shows_even_with_sounds_off() {
        let fixture = Fixture::new();
        let db = fixture.backend.db().unwrap();
        let mut settings = db.get_settings().unwrap();
        settings.sounds_enabled = false;
        db.save_settings(&settings).unwrap();
        drop(db);
        announce(fixture.parts(), MicOff::Silent);
        assert!(fixture.recorder.calls().contains(&HostCall::Notify {
            title: "Scribe can't hear your microphone".into(),
            body: MicOff::Silent.message().into(),
        }));
    }

    // --- Digital silence ---------------------------------------------------

    const RATE: u32 = 48_000;

    /// Deterministic white noise at `rms`.
    fn noise(rms: f32, ms: usize, seed: u32) -> Vec<f32> {
        let mut state = seed.max(1);
        (0..RATE as usize * ms / 1_000)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                // Uniform in [-1, 1] has an RMS of 1/sqrt(3).
                (state as f32 / u32::MAX as f32 * 2.0 - 1.0) * rms * 3f32.sqrt()
            })
            .collect()
    }

    /// A soft voice-like tone, about -43 dBFS.
    fn quiet_speech(ms: usize) -> Vec<f32> {
        (0..RATE as usize * ms / 1_000)
            .map(|index| 0.01 * (std::f32::consts::TAU * 180.0 * index as f32 / RATE as f32).sin())
            .collect()
    }

    #[test]
    fn exact_zeros_from_start_to_stop_are_digital_silence() {
        assert!(is_digital_silence(&vec![0.0; RATE as usize * 3]));
        // Negative zero is zero.
        assert!(is_digital_silence(&vec![-0.0; RATE as usize]));
        // Float rounding dust from a device that converts zeros.
        assert!(is_digital_silence(&vec![5e-7; RATE as usize]));
    }

    #[test]
    fn nothing_recorded_is_not_digital_silence() {
        assert!(!is_digital_silence(&[]));
    }

    #[test]
    fn a_quiet_rooms_noise_floor_is_not_digital_silence() {
        // About -90 dBFS: quieter than any real microphone's self-noise.
        for seed in 1..20 {
            assert!(
                !is_digital_silence(&noise(3e-5, 1_000, seed)),
                "seed {seed}"
            );
        }
        // A typical quiet room through a headset, about -70 dBFS.
        assert!(!is_digital_silence(&noise(3e-4, 1_000, 7)));
    }

    #[test]
    fn a_single_16_bit_step_of_dither_is_not_digital_silence() {
        let mut samples = vec![0.0; RATE as usize];
        samples[RATE as usize / 4] = 1.0 / i16::MAX as f32;
        assert!(!is_digital_silence(&samples));
    }

    #[test]
    fn leading_zeros_then_speech_are_transcribed_as_usual() {
        // A Bluetooth headset switching profiles, a noise gate (NVIDIA
        // Broadcast, Krisp, Voicemeeter) or a person who pauses first: a
        // long run of exact zeros, then a soft voice. Never dropped.
        for leading_ms in [200, 400, 2_000, 8_000] {
            let mut samples = vec![0.0; RATE as usize * leading_ms / 1_000];
            samples.extend(quiet_speech(1_000));
            assert!(
                !is_digital_silence(&samples),
                "{leading_ms} ms of zeros first"
            );
        }
    }

    #[test]
    fn speech_then_a_gated_tail_is_not_digital_silence() {
        let mut samples = quiet_speech(300);
        samples.extend(vec![0.0; RATE as usize * 5]);
        assert!(!is_digital_silence(&samples));
    }

    // --- The live check ----------------------------------------------------

    /// Feeds `samples` in 10 ms chunks, like WASAPI; the signals in order,
    /// with the audio time (ms) at the end of the chunk that raised each.
    fn watch(watched: bool, samples: &[f32]) -> (Vec<(LiveSignal, usize)>, Observation) {
        let mut live = LiveWatch::new(watched, RATE);
        let mut signals = Vec::new();
        let chunk = RATE as usize / 100;
        for (index, part) in samples.chunks(chunk).enumerate() {
            if let Some(signal) = live.observe(part) {
                signals.push((signal, (index + 1) * 10));
            }
        }
        (signals, live.observation())
    }

    fn zeros(ms: usize) -> Vec<f32> {
        vec![0.0; RATE as usize * ms / 1_000]
    }

    fn then(mut first: Vec<f32>, next: Vec<f32>) -> Vec<f32> {
        first.extend(next);
        first
    }

    #[test]
    fn a_watched_microphone_sending_only_zeros_ends_after_the_start_window() {
        let (signals, observation) = watch(true, &zeros(2_000));
        assert_eq!(signals, [(LiveSignal::SilentFromStart, 300)]);
        assert!(!observation.heard_sound, "a muted start teaches nothing");
    }

    #[test]
    fn a_working_microphone_is_alive_in_its_first_buffer_and_never_ends() {
        // Room noise far below speech, about -70 dBFS, for 5 s.
        let (signals, observation) = watch(true, &noise(3e-4, 5_000, 3));
        assert_eq!(signals, [(LiveSignal::Alive, 10)]);
        assert_eq!(observation.verdict(), Verdict::Clean);
    }

    #[test]
    fn a_few_zero_frames_at_the_start_are_not_a_mute() {
        // The JFK fixture itself starts with 44 ms of exact zeros.
        for leading in [10, 44, 90] {
            let (signals, observation) = watch(true, &then(zeros(leading), noise(3e-4, 1_000, 5)));
            assert_eq!(signals.len(), 1, "{leading} ms: {signals:?}");
            assert_eq!(signals[0].0, LiveSignal::Alive);
            assert_eq!(observation.verdict(), Verdict::Clean, "{leading} ms");
        }
    }

    #[test]
    fn an_unwatched_microphone_is_never_cut_short() {
        // A noise gate: 8 s of zeros, then a soft voice.
        let (signals, observation) = watch(false, &then(zeros(8_000), quiet_speech(1_000)));
        assert_eq!(signals, [(LiveSignal::Alive, 8_010)]);
        assert!(observation.heard_sound && !observation.prompt);
        let (signals, _) = watch(false, &zeros(5_000));
        assert!(signals.is_empty());
    }

    /// Once per recording, however often it goes silent, and only for a
    /// watched microphone.
    #[test]
    fn a_watched_microphone_that_goes_to_zeros_is_told_once_after_ten_seconds() {
        let muted_twice = [
            quiet_speech(500),
            zeros(12_000),
            quiet_speech(500),
            zeros(12_000),
        ]
        .concat();
        let (signals, _) = watch(true, &muted_twice);
        assert_eq!(
            signals,
            [(LiveSignal::Alive, 10), (LiveSignal::WentSilent, 10_500)]
        );
        let (signals, _) = watch(false, &muted_twice);
        assert_eq!(signals, [(LiveSignal::Alive, 10)]);
        // The longest pause that is not told.
        let paused = [quiet_speech(500), zeros(9_990), quiet_speech(500)].concat();
        let (signals, _) = watch(true, &paused);
        assert_eq!(signals, [(LiveSignal::Alive, 10)]);
    }

    /// A recording stopped while muted ends in an open run of zeros: it
    /// teaches nothing, never counts as a clean start for watching.
    #[test]
    fn a_recording_stopped_while_muted_teaches_nothing() {
        let (signals, observation) = watch(true, &then(quiet_speech(500), zeros(12_000)));
        assert!(signals.contains(&(LiveSignal::WentSilent, 10_500)));
        assert_eq!(observation.short_gaps + observation.long_gaps, 1);
        assert_eq!(observation.verdict(), Verdict::Neutral);
        let memory = MicMemory::default();
        for _ in 0..LEARNED_AFTER {
            memory.learn("muted", observation);
        }
        assert!(!memory.watches("muted"));
        // Stopped by the user while muted after a short stretch: neutral too.
        let (_, observation) = watch(false, &then(quiet_speech(500), zeros(400)));
        assert_eq!(observation.verdict(), Verdict::Neutral);
    }

    #[test]
    fn a_pause_on_a_working_microphone_is_its_noise_floor_and_never_ends_it() {
        let audio = then(
            then(quiet_speech(500), noise(3e-5, 10_000, 9)),
            quiet_speech(500),
        );
        let (signals, observation) = watch(true, &audio);
        assert_eq!(signals, [(LiveSignal::Alive, 10)]);
        assert_eq!(observation.verdict(), Verdict::Clean);
    }

    /// A noise gate closes in every pause: phrases with short gaps of
    /// zeros between them.
    fn gated_dictation(phrases: usize) -> Vec<f32> {
        let mut audio = quiet_speech(400);
        for index in 1..phrases {
            audio.extend(zeros(150 + 250 * (index % 4)));
            audio.extend(quiet_speech(400));
        }
        audio
    }

    #[test]
    fn a_noise_gate_is_told_from_a_mute_switch() {
        // A real gate's pattern: several short gaps, lined up with pauses.
        let (_, observation) = watch(false, &gated_dictation(5));
        assert_eq!(observation.short_gaps, 4);
        assert_eq!(observation.verdict(), Verdict::GateLike);
        // Pauses of any length below the one that is told as a mute.
        for pause in [100, 1_600, 4_000, 9_990] {
            let audio = [
                quiet_speech(500),
                zeros(pause),
                quiet_speech(500),
                zeros(pause),
                quiet_speech(500),
            ]
            .concat();
            let (_, observation) = watch(false, &audio);
            assert_eq!(observation.verdict(), Verdict::GateLike, "{pause} ms");
        }
        // A mute flipped off and on mid-dictation: one gap, short or long.
        for gap in [800, 6_000, 20_000] {
            let audio = then(then(quiet_speech(500), zeros(gap)), quiet_speech(500));
            let (_, observation) = watch(false, &audio);
            assert_eq!(observation.verdict(), Verdict::Neutral, "{gap} ms");
        }
        // A press while muted, then unmuted (or a Bluetooth profile switch):
        // a late first sound.
        let (_, observation) = watch(false, &then(zeros(2_000), quiet_speech(500)));
        assert_eq!(observation.verdict(), Verdict::Neutral);
        // A single pause where a gate closed once: not enough to say.
        let (_, observation) = watch(false, &gated_dictation(2));
        assert_eq!(observation.verdict(), Verdict::Neutral);
    }

    const CLEAN: Observation = Observation {
        heard_sound: true,
        prompt: true,
        short_gaps: 0,
        long_gaps: 0,
    };
    const GATED: Observation = Observation {
        heard_sound: true,
        prompt: true,
        short_gaps: 4,
        long_gaps: 0,
    };
    const MUTE_FLIP: Observation = Observation {
        heard_sound: true,
        prompt: true,
        short_gaps: 1,
        long_gaps: 0,
    };
    const MUTED_PRESS_THEN_UNMUTED: Observation = Observation {
        heard_sound: true,
        prompt: false,
        short_gaps: 0,
        long_gaps: 0,
    };

    fn learned(memory: &MicMemory, device: &str) {
        for _ in 0..LEARNED_AFTER {
            memory.learn(device, CLEAN);
        }
        assert!(memory.watches(device));
    }

    #[test]
    fn a_mute_flip_mid_dictation_keeps_the_microphone_watched() {
        let memory = MicMemory::default();
        learned(&memory, "fifine");
        for _ in 0..5 {
            memory.learn("fifine", MUTE_FLIP);
            memory.learn(
                "fifine",
                Observation {
                    long_gaps: 1,
                    short_gaps: 0,
                    ..CLEAN
                },
            );
        }
        assert!(memory.watches("fifine"));
    }

    #[test]
    fn a_muted_press_then_unmuting_keeps_the_microphone_watched() {
        let memory = MicMemory::default();
        learned(&memory, "fifine");
        for _ in 0..5 {
            // The muted press itself, ended at once: no sound at all.
            memory.learn("fifine", Observation::default());
            memory.learn("fifine", MUTED_PRESS_THEN_UNMUTED);
        }
        assert!(memory.watches("fifine"));
    }

    #[test]
    fn a_real_noise_gate_is_marked_after_two_gated_recordings_and_relearned_in_a_day() {
        let memory = MicMemory::default();
        learned(&memory, "gate");
        memory.learn("gate", GATED);
        assert!(memory.watches("gate"), "one gated recording is not enough");
        memory.learn("gate", GATED);
        assert!(!memory.watches("gate"));
        for _ in 0..RELEARN_AFTER - 1 {
            memory.learn("gate", CLEAN);
        }
        assert!(!memory.watches("gate"));
        memory.learn("gate", CLEAN);
        assert!(memory.watches("gate"));
        // Cleared: one gated recording afterwards doesn't mark it again.
        memory.learn("gate", GATED);
        assert!(memory.watches("gate"));
    }

    /// A microphone that sends zeros in pauses was watched again after eight
    /// short dictations without one, however many with one came in between,
    /// and so marked and cleared over and over.
    #[test]
    fn a_marked_microphone_that_still_sends_zeros_in_pauses_stays_unwatched() {
        let one_long_pause = Observation {
            long_gaps: 1,
            ..CLEAN
        };
        for paused in [GATED, MUTE_FLIP, one_long_pause] {
            let memory = MicMemory::default();
            learned(&memory, "gate");
            memory.learn("gate", GATED);
            memory.learn("gate", GATED);
            for _ in 0..5 {
                for _ in 0..RELEARN_AFTER - 1 {
                    memory.learn("gate", CLEAN);
                }
                memory.learn("gate", paused);
                assert!(!memory.watches("gate"), "{paused:?}");
            }
            // A press while muted says nothing about its pauses.
            for _ in 0..RELEARN_AFTER {
                memory.learn("gate", CLEAN);
                memory.learn("gate", MUTED_PRESS_THEN_UNMUTED);
                memory.learn("gate", Observation::default());
            }
            assert!(memory.watches("gate"), "{paused:?}");
        }
    }

    #[test]
    fn a_microphone_is_watched_after_three_prompt_recordings_and_remembered() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(MicMemory::FILE_NAME);
        let memory = MicMemory::open(path.clone());
        for _ in 0..LEARNED_AFTER - 1 {
            memory.learn("fifine", CLEAN);
            assert!(!memory.watches("fifine"));
        }
        // A muted recording teaches nothing either way.
        memory.learn("fifine", Observation::default());
        memory.learn("fifine", CLEAN);
        assert!(memory.watches("fifine"));
        assert!(!memory.watches("headset"));
        // After a restart.
        assert!(MicMemory::open(path).watches("fifine"));
    }

    #[test]
    fn an_unreadable_memory_file_means_relearning() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(MicMemory::FILE_NAME);
        std::fs::write(&path, "not json").unwrap();
        let memory = MicMemory::open(path.clone());
        assert!(!memory.watches("fifine"));
        for _ in 0..LEARNED_AFTER {
            memory.learn("fifine", CLEAN);
        }
        assert!(MicMemory::open(path.clone()).watches("fifine"));
        // Saved through a temporary file of its own, none left behind.
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn one_cause_is_notified_once_in_ten_seconds() {
        let shown = MicOffNotifications::default();
        let start = Instant::now();
        let (silent, lost) = (MicOff::Silent.code(), MicOff::Lost.code());
        assert!(shown.should_notify(silent, start));
        assert!(!shown.should_notify(silent, start + Duration::from_secs(2)));
        assert!(shown.should_notify(lost, start + Duration::from_secs(2)));
        assert!(shown.should_notify(silent, start + NOTIFY_AGAIN_AFTER));
    }

    #[test]
    fn announcing_again_soon_plays_the_cue_but_does_not_stack_notifications() {
        let fixture = Fixture::new();
        crate::sounds::tests::take_played();
        announce(fixture.parts(), MicOff::Silent);
        announce(fixture.parts(), MicOff::Silent);
        assert_eq!(
            crate::sounds::tests::take_played(),
            [crate::sounds::Cue::Error, crate::sounds::Cue::Error]
        );
        let notifications = fixture
            .recorder
            .calls()
            .into_iter()
            .filter(|call| matches!(call, HostCall::Notify { .. }))
            .count();
        assert_eq!(notifications, 1);
    }

    #[test]
    fn a_broken_sample_is_not_counted_as_silence() {
        let mut samples = vec![0.0; RATE as usize];
        samples[100] = f32::NAN;
        assert!(!is_digital_silence(&samples));
    }
}
