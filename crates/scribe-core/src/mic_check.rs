//! Telling the user their microphone is off, instead of recording silence.
//!
//! Two checks:
//!
//! - **At the key press**, before a recording starts: is the microphone
//!   Scribe is about to record from muted in Windows, does a Windows privacy
//!   switch block it, or is there no microphone at all? If so nothing is
//!   recorded and no start cue plays. The check reads the system through
//!   [`MicStateSource`]; when a read fails it is logged and the recording
//!   starts as it always did, so a broken check can never stop a working
//!   microphone.
//! - **When a recording ends**: many headset mute switches send exact zeros
//!   that Windows doesn't report as a mute. A dictation that was digital
//!   silence from start to stop ([`is_digital_silence`]) is not transcribed,
//!   and the user is told to check the mute switch in place of "Nothing
//!   heard". A real microphone, even in a quiet room, always has a noise
//!   floor well above [`DIGITAL_SILENCE_PEAK`]. Nothing is ever cut short
//!   while it records.
//!
//! Either way the user hears the error cue (if sounds are on), gets a system
//! notification naming the cause (always), and the windows get
//! `scribe:microphone-off`.

use std::time::{Duration, Instant};

use serde::Serialize;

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
    /// switch Windows doesn't know about). Found when a recording ends
    /// (`dictation.rs`), not at the key press.
    /// Code, message and title: the `impl` below. Log line: [`announce`].
    Silent,
}

impl MicOff {
    const ALL: [MicOff; 5] = [
        MicOff::Muted,
        MicOff::AccessOff,
        MicOff::DesktopAppsBlocked,
        MicOff::Missing,
        MicOff::Silent,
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
            MicOff::Silent => "Your microphone is sending no sound. Check its mute switch.",
        }
    }

    fn notification_title(self) -> &'static str {
        match self {
            MicOff::Silent => "Scribe heard nothing",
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
/// key in another app and nothing else would tell them), and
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
    if let Err(error) = parts.host.notify(title, off.message()) {
        log::warn!("Could not show the \"{title}\" notification: {error}");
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
    !samples.is_empty()
        && samples
            .iter()
            .all(|sample| sample.is_finite() && sample.abs() <= DIGITAL_SILENCE_PEAK)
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
                | MicOff::Silent => (off.message(), off.notification_title()),
            };
            assert!(!message.is_empty() && !title.is_empty(), "{off:?}");
            assert!(!message.contains(" mic ") && !message.contains('\u{2014}'));
            assert!(
                docs.contains(&format!("`{}`", off.code())),
                "docs/MICROPHONE-OFF.md does not list {}",
                off.code()
            );
            assert!(
                docs.contains(message),
                "docs/MICROPHONE-OFF.md lacks: {message}"
            );
            seen += 1;
        }
        assert_eq!(seen, 5, "a new reason must be added to ALL");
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
            title: "Scribe heard nothing".into(),
            body: "Your microphone is sending no sound. Check its mute switch.".into(),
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

    #[test]
    fn a_broken_sample_is_not_counted_as_silence() {
        let mut samples = vec![0.0; RATE as usize];
        samples[100] = f32::NAN;
        assert!(!is_digital_silence(&samples));
    }
}
