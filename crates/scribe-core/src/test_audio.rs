//! Test-only audio input for the Windows end-to-end job
//! (`.github/workflows/e2e-windows.yml`): hosted runners have no microphone, so
//! dictation records a WAV file instead, and everything after capture
//! (hotkeys, the recording pipeline, Whisper, output) runs for real.
//!
//! Three gates keep shipped builds out of reach:
//!   - This module only exists with the `e2e-audio` Cargo feature, which only
//!     the end-to-end job turns on, and in unit tests (which record from a
//!     clip the test names, never from [`ENV_VAR`]). Release builds don't
//!     contain it at all (the release workflow checks the binary for
//!     [`ENV_VAR`]).
//!   - It only switches on in the Scribe Dev flavor.
//!   - It reads [`ENV_VAR`] from its own process environment once, at
//!     startup. Nothing another process sends can turn it on: a second launch
//!     hands over to the running copy through the single-copy guard,
//!     which passes on neither its arguments nor its environment.
//!
//! When it is on, every recording reads the WAV at that path afresh (so a
//! test can swap the clip between dictations) and plays it in real time like
//! a microphone would, then keeps sending silence until the recording stops.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    sync::OnceLock,
    time::{Duration, Instant},
};

use crossbeam_channel::{Receiver, RecvTimeoutError, TryRecvError};

use crate::{
    audio::MicrophoneInfo,
    error::CommandError,
    host::Host,
    mic_check::{CaptureEndpoint, MicOff, MicStateSource},
};

/// The environment variable that names the WAV file to record from.
pub const ENV_VAR: &str = "SCRIBE_E2E_AUDIO_WAV";

/// Logged once per recording when the whole clip has been sent, so a test
/// knows it can stop the dictation without losing the end of the clip.
pub const CLIP_FINISHED_LOG: &str = "E2E test audio: clip finished";

/// How much audio each chunk carries, about what WASAPI delivers per callback.
const CHUNK: Duration = Duration::from_millis(10);

static CLIP_PATH: OnceLock<PathBuf> = OnceLock::new();

/// Switches the test input on when the process was started with [`ENV_VAR`]
/// and this is the Dev flavor. Called once during setup; the host says the
/// flavor.
pub fn activate(host: &dyn Host) {
    let requested = std::env::var_os(ENV_VAR);
    let dev_flavor = host.flavor().is_dev();
    if requested.is_some() && !dev_flavor {
        log::warn!("{} is ignored outside the Scribe Dev flavor", ENV_VAR);
    }
    if let Some(path) = configured_path(requested, dev_flavor) {
        log::warn!(
            "E2E test audio is on: recordings read {} instead of a microphone",
            path.display()
        );
        let _ = CLIP_PATH.set(path);
    }
}

/// The clip path to record from, given the variable's value and the flavor.
fn configured_path(requested: Option<OsString>, dev_flavor: bool) -> Option<PathBuf> {
    requested
        .filter(|value| dev_flavor && !value.is_empty())
        .map(PathBuf::from)
}

/// The clip for a recording that is starting, or `None` when the test input is
/// off and the microphone should be used.
pub fn clip_for_recording() -> Result<Option<Clip>, CommandError> {
    CLIP_PATH.get().map(|path| Clip::load(path)).transpose()
}

/// Logged when a dictation's paste waits at its gate ([`wait_at_paste_gate`]).
pub const PASTE_GATE_LOG: &str = "E2E test audio: the paste waits for its gate";

/// The longest a paste waits at its gate, so a test that never opens it
/// still ends.
const PASTE_GATE_LIMIT: Duration = Duration::from_secs(60);

/// While a file `<clip>.paste-gate` exists, a finished dictation waits
/// before its paste (after the stop has chosen where it goes), so a test can
/// switch apps between the stop and the paste without racing the
/// transcription. The test deletes the file to let the paste go on.
pub fn wait_at_paste_gate() {
    let Some(clip) = CLIP_PATH.get() else {
        return;
    };
    let mut gate = clip.as_os_str().to_owned();
    gate.push(".paste-gate");
    let gate = PathBuf::from(gate);
    if !gate.exists() {
        return;
    }
    log::warn!("{PASTE_GATE_LOG}");
    let deadline = Instant::now() + PASTE_GATE_LIMIT;
    while gate.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    log::warn!("E2E test audio: the paste gate opened");
}

/// A mono clip at its own sample rate, as the recording worker expects it.
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    pub samples: Vec<f32>,
    pub sample_rate: u32,
    name: String,
    /// The microphone state the clip stands in for (see [`SimulatedMic`]).
    pub simulated: SimulatedMic,
    /// The microphone the clip stands in for, from the first line of
    /// `<clip>.device`. With one, Scribe watches and learns about it like a
    /// real microphone (`mic_check::MicMemory`); without, it never does, so
    /// clips of any shape can't change how other dictations are checked.
    pub device: Option<String>,
    /// The microphone goes away once the clip has played (`<clip>.unplug`).
    pub unplug: Option<Unplug>,
}

/// Logged when the stand-in microphone goes away ([`Unplug`]).
pub const UNPLUGGED_LOG: &str = "E2E test audio: the microphone went away";

/// The microphone state a test clip stands in for. Hosted runners have no
/// capture device to mute, so the end-to-end job writes one word next to the
/// clip, in `<clip>.mic`, read afresh with the clip for every recording:
///
/// - `muted`, `access-off`, `desktop-apps-blocked`: the press-time check
///   reports that (see `crate::mic_check`);
/// - `missing`: there is no microphone at all;
/// - `fallback`: the selected microphone is not connected, so the clip
///   stands in for the one Scribe records with instead.
///
/// No file (or anything else in it) is a working microphone. A microphone
/// that sends only silence needs no word: a clip of exact zeros is one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SimulatedMic {
    #[default]
    Working,
    Off(MicOff),
    Fallback,
}

impl SimulatedMic {
    /// Reads the word next to the clip at `clip_path`.
    fn for_clip(clip_path: &Path) -> Self {
        let mut path = clip_path.as_os_str().to_owned();
        path.push(".mic");
        let word = std::fs::read_to_string(PathBuf::from(path)).unwrap_or_default();
        let simulated = Self::parse(word.trim());
        if simulated != Self::Working {
            log::warn!(
                "E2E test audio stands in for a microphone that is {:?}",
                simulated
            );
        }
        simulated
    }

    fn parse(word: &str) -> Self {
        match word {
            "muted" => Self::Off(MicOff::Muted),
            "access-off" => Self::Off(MicOff::AccessOff),
            "desktop-apps-blocked" => Self::Off(MicOff::DesktopAppsBlocked),
            "missing" => Self::Off(MicOff::Missing),
            "fallback" => Self::Fallback,
            _ => Self::Working,
        }
    }

    pub fn is_missing(self) -> bool {
        self == Self::Off(MicOff::Missing)
    }

    /// The selected microphone is not connected and another one records.
    pub fn is_fallback(self) -> bool {
        self == Self::Fallback
    }
}

impl MicStateSource for SimulatedMic {
    fn privacy_block(&self) -> Result<Option<MicOff>, String> {
        Ok(match self {
            Self::Off(off @ (MicOff::AccessOff | MicOff::DesktopAppsBlocked)) => Some(*off),
            _ => None,
        })
    }

    fn endpoint_muted(&self, _endpoint: CaptureEndpoint<'_>) -> Result<Option<bool>, String> {
        Ok(Some(*self == Self::Off(MicOff::Muted)))
    }
}

impl Clip {
    pub fn load(path: &Path) -> Result<Self, CommandError> {
        let failed = |error: hound::Error| {
            CommandError::new(
                "recording_failed",
                format!("Could not read test audio {}. {}", path.display(), error),
            )
        };
        let mut reader = hound::WavReader::open(path).map_err(failed)?;
        let spec = reader.spec();
        let interleaved: Vec<f32> = match spec.sample_format {
            hound::SampleFormat::Float => reader.samples::<f32>().collect::<Result<_, _>>(),
            hound::SampleFormat::Int => {
                let scale = (1_i64 << (spec.bits_per_sample.max(1) - 1)) as f32;
                reader
                    .samples::<i32>()
                    .map(|sample| sample.map(|value| value as f32 / scale))
                    .collect::<Result<_, _>>()
            }
        }
        .map_err(failed)?;
        let channels = usize::from(spec.channels.max(1));
        let samples = interleaved
            .chunks(channels)
            .map(|frame| frame.iter().sum::<f32>() / frame.len() as f32)
            .collect();
        Ok(Self {
            samples,
            sample_rate: spec.sample_rate,
            name: path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            simulated: SimulatedMic::for_clip(path),
            device: word_next_to(path, "device"),
            unplug: word_next_to(path, "unplug").and_then(|word| Unplug::parse(&word)),
        })
    }

    /// How the clip shows up where a microphone would.
    pub fn microphone_info(&self) -> MicrophoneInfo {
        MicrophoneInfo {
            id: match &self.device {
                Some(device) => format!("e2e-test-audio:{device}"),
                None => "e2e-test-audio".to_string(),
            },
            name: format!("E2E test audio ({})", self.name),
            endpoint_id: None,
            is_default: true,
            is_selected: true,
            is_available: true,
        }
    }

    fn chunk_len(&self) -> usize {
        ((self.sample_rate as u128 * CHUNK.as_millis()) / 1000).max(1) as usize
    }

    /// What the stand-in microphone sends once the clip is over: a working
    /// microphone's faint noise floor (about -80 dBFS, far below anything
    /// counted as sound for speech) when the clip had any sound, exact zeros
    /// when the clip was all zeros (a muted microphone stays muted).
    fn after_clip(muted: bool, chunk_len: usize, chunk_index: u32) -> Vec<f32> {
        if muted {
            return vec![0.0; chunk_len];
        }
        let mut state = chunk_index.wrapping_mul(2_654_435_761).max(1);
        (0..chunk_len)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                (state as f32 / u32::MAX as f32 * 2.0 - 1.0) * 1e-4
            })
            .collect()
    }
}

/// How the stand-in microphone goes away once the clip has played, from
/// `<clip>.unplug`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unplug {
    /// `error`: the stream reports an error, as WASAPI does when a
    /// microphone is unplugged or disabled.
    Error,
    /// `stall`: the stream just stops delivering audio, with no error.
    Stall,
}

impl Unplug {
    fn parse(word: &str) -> Option<Self> {
        match word {
            "error" => Some(Self::Error),
            "stall" => Some(Self::Stall),
            _ => None,
        }
    }
}

/// The first line of `<clip>.<extension>`, if there is one.
fn word_next_to(clip_path: &Path, extension: &str) -> Option<String> {
    let mut path = clip_path.as_os_str().to_owned();
    path.push(".");
    path.push(extension);
    std::fs::read_to_string(PathBuf::from(path))
        .ok()
        .and_then(|text| text.lines().next().map(|line| line.trim().to_string()))
        .filter(|word| !word.is_empty())
}

/// Plays `clip` into `send` in real time from `started` (when the stream
/// started), then a working or muted microphone's quiet
/// ([`Clip::after_clip`]), until `stop` fires or closes, or `send` reports
/// the receiver is gone. A clip with [`Clip::unplug`] instead goes away once
/// it has played: `stream_error` is called for [`Unplug::Error`], and either
/// way nothing more is sent until the stop. Runs on the capture thread.
///
/// Like a microphone, whose hardware keeps time whatever the threads do, it
/// delivers all the audio due before the stop: a capture thread that a busy
/// machine left waiting sends what it owes when the stop comes, so a
/// recording always holds as much audio as the time it was open. A thread a
/// busy machine slowed while recording catches up at once, too, so the clip
/// never drifts behind real time.
pub fn play(
    clip: &Clip,
    started: Instant,
    stop: &Receiver<()>,
    mut send: impl FnMut(Vec<f32>) -> bool,
    stream_error: impl FnOnce(),
) {
    let chunk_len = clip.chunk_len();
    let mut chunks = clip.samples.chunks(chunk_len);
    let mut finished = false;
    let muted = clip.samples.is_empty() || crate::mic_check::is_digital_silence(&clip.samples);
    // When the stop was seen, if it came while chunks were still owed.
    let mut stopped_at = None;
    for index in 1_u32.. {
        // Each chunk goes out once the audio it holds would have been heard,
        // paced from the start so the clip never drifts.
        let due = started + CHUNK * index;
        match stopped_at {
            Some(stopped) if due > stopped => return,
            Some(_) => {}
            None => {
                if stop_came(stop, due) {
                    let now = Instant::now();
                    if due > now {
                        return;
                    }
                    stopped_at = Some(now);
                }
            }
        }
        let samples = match chunks.next() {
            Some(chunk) => chunk.to_vec(),
            None => {
                if !finished {
                    finished = true;
                    log::info!("{} ({})", CLIP_FINISHED_LOG, clip.name);
                }
                if let Some(unplug) = clip.unplug {
                    log::warn!("{UNPLUGGED_LOG} ({unplug:?})");
                    if unplug == Unplug::Error {
                        stream_error();
                    }
                    // Hold the stream open, silent, until the recording stops.
                    if stopped_at.is_none() {
                        let _ = stop.recv();
                    }
                    return;
                }
                Clip::after_clip(muted, chunk_len, index)
            }
        };
        if !send(samples) {
            return;
        }
    }
}

/// Whether the stop came (or its sender is gone) before `due`. A chunk that
/// is already due is checked without waiting: `recv_timeout` backs off with
/// `yield_now` before it looks at its deadline, even a deadline already
/// past, and on a busy machine each yield can hand a whole time slice to
/// another thread. Paying that for every late chunk made the clip play
/// slower than real time (a 0.5 s clip took up to 1.1 s with twice as many
/// busy threads as cores) instead of catching up.
fn stop_came(stop: &Receiver<()>, due: Instant) -> bool {
    let wait = due.saturating_duration_since(Instant::now());
    if wait.is_zero() {
        return !matches!(stop.try_recv(), Err(TryRecvError::Empty));
    }
    !matches!(stop.recv_timeout(wait), Err(RecvTimeoutError::Timeout))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossbeam_channel::bounded;

    fn write_wav(path: &Path, spec: hound::WavSpec, samples: &[i16]) {
        let mut writer = hound::WavWriter::create(path, spec).unwrap();
        for sample in samples {
            writer.write_sample(*sample).unwrap();
        }
        writer.finalize().unwrap();
    }

    fn spec(channels: u16, sample_rate: u32) -> hound::WavSpec {
        hound::WavSpec {
            channels,
            sample_rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        }
    }

    #[test]
    fn only_the_dev_flavor_with_a_path_turns_it_on() {
        let path = || Some(OsString::from("C:\\clips\\hello.wav"));
        assert_eq!(
            configured_path(path(), true),
            Some(PathBuf::from("C:\\clips\\hello.wav"))
        );
        assert_eq!(configured_path(path(), false), None);
        assert_eq!(configured_path(None, true), None);
        assert_eq!(configured_path(Some(OsString::new()), true), None);
    }

    #[test]
    fn loads_mono_samples_at_the_file_rate() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mono.wav");
        write_wav(&path, spec(1, 16_000), &[0, i16::MAX, i16::MIN]);

        let clip = Clip::load(&path).unwrap();

        assert_eq!(clip.sample_rate, 16_000);
        assert_eq!(clip.samples.len(), 3);
        assert_eq!(clip.samples[0], 0.0);
        assert!((clip.samples[1] - 1.0).abs() < 0.001);
        assert_eq!(clip.samples[2], -1.0);
        assert_eq!(clip.microphone_info().name, "E2E test audio (mono.wav)");
    }

    #[test]
    fn mixes_stereo_down_to_mono() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stereo.wav");
        write_wav(&path, spec(2, 48_000), &[16_384, 0, -16_384, -16_384]);

        let clip = Clip::load(&path).unwrap();

        assert_eq!(clip.sample_rate, 48_000);
        assert_eq!(clip.samples, vec![0.25, -0.5]);
    }

    #[test]
    fn the_word_next_to_the_clip_sets_the_simulated_microphone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("current.wav");
        write_wav(&path, spec(1, 16_000), &[0, 0]);
        assert_eq!(Clip::load(&path).unwrap().simulated, SimulatedMic::Working);

        let word = dir.path().join("current.wav.mic");
        for (text, expected) in [
            ("muted\n", SimulatedMic::Off(MicOff::Muted)),
            (
                "desktop-apps-blocked",
                SimulatedMic::Off(MicOff::DesktopAppsBlocked),
            ),
            ("access-off", SimulatedMic::Off(MicOff::AccessOff)),
            ("missing", SimulatedMic::Off(MicOff::Missing)),
            ("fallback", SimulatedMic::Fallback),
            ("", SimulatedMic::Working),
            ("something else", SimulatedMic::Working),
        ] {
            std::fs::write(&word, text).unwrap();
            assert_eq!(Clip::load(&path).unwrap().simulated, expected, "{text:?}");
        }
    }

    #[test]
    fn the_simulated_microphone_answers_the_press_time_check() {
        use crate::mic_check::check_before_recording;
        let check =
            |simulated: SimulatedMic| check_before_recording(&simulated, CaptureEndpoint::Unknown);
        assert_eq!(check(SimulatedMic::Working), None);
        assert_eq!(check(SimulatedMic::Off(MicOff::Muted)), Some(MicOff::Muted));
        assert_eq!(
            check(SimulatedMic::Off(MicOff::DesktopAppsBlocked)),
            Some(MicOff::DesktopAppsBlocked)
        );
        assert!(SimulatedMic::Off(MicOff::Missing).is_missing());
        assert!(!SimulatedMic::Working.is_missing());
    }

    #[test]
    fn a_missing_file_is_a_recording_error() {
        let error = Clip::load(Path::new("does-not-exist.wav")).unwrap_err();
        assert_eq!(error.code, "recording_failed");
        assert!(error.message.contains("does-not-exist.wav"));
    }

    /// What the stand-in sends when the stop comes with its fifth chunk: those
    /// five, and on a busy machine any further chunk already due by then.
    fn played_until_five_chunks(clip: &Clip) -> Vec<Vec<f32>> {
        let (stop_tx, stop_rx) = bounded::<()>(1);
        let mut received = Vec::new();
        play(
            clip,
            Instant::now(),
            &stop_rx,
            |samples| {
                received.push(samples);
                if received.len() == 5 {
                    let _ = stop_tx.try_send(());
                }
                true
            },
            || panic!("no stream error"),
        );
        received
    }

    fn clip(samples: Vec<f32>, name: &str) -> Clip {
        Clip {
            samples,
            sample_rate: 1_000,
            name: name.to_string(),
            simulated: SimulatedMic::Working,
            device: None,
            unplug: None,
        }
    }

    #[test]
    fn an_unplugged_microphone_errors_or_stalls_after_the_clip() {
        for (unplug, errors) in [(Unplug::Error, 1), (Unplug::Stall, 0)] {
            let mut clip = clip(vec![0.5; 25], "unplugged.wav");
            clip.unplug = Some(unplug);
            let (stop_tx, stop_rx) = bounded::<()>(1);
            let (quiet_tx, quiet_rx) = bounded::<()>(2);
            let last_chunk = quiet_tx.clone();
            let mut sent = 0;
            let mut reported = 0;
            // The stop arrives once the stand-in has gone quiet: after the
            // stream error, or after the clip's last chunk when it stalls
            // (a stall reports nothing). Never after a fixed time from the
            // start: a busy machine can take longer than that to play the
            // clip. The wait after it leaves room for a chunk that must not
            // come.
            let stopper = std::thread::spawn(move || {
                let _ = quiet_rx.recv();
                std::thread::sleep(CHUNK * 5);
                let _ = stop_tx.send(());
            });
            play(
                &clip,
                Instant::now(),
                &stop_rx,
                |_| {
                    sent += 1;
                    if sent == 3 && unplug == Unplug::Stall {
                        let _ = last_chunk.try_send(());
                    }
                    true
                },
                || {
                    reported += 1;
                    let _ = quiet_tx.try_send(());
                },
            );
            stopper.join().unwrap();
            assert_eq!(sent, 3, "{unplug:?}: the clip, then nothing");
            assert_eq!(reported, errors, "{unplug:?}");
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("current.wav");
        write_wav(&path, spec(1, 16_000), &[0, 0]);
        assert_eq!(Clip::load(&path).unwrap().unplug, None);
        for (word, expected) in [
            ("error", Some(Unplug::Error)),
            ("stall\n", Some(Unplug::Stall)),
            ("x", None),
        ] {
            std::fs::write(dir.path().join("current.wav.unplug"), word).unwrap();
            assert_eq!(Clip::load(&path).unwrap().unplug, expected, "{word:?}");
        }
    }

    #[test]
    fn plays_the_clip_then_a_working_microphones_noise_floor_until_stopped() {
        // 25 ms at 1 kHz: chunks of 10, 10 and 5 samples, then the quiet of
        // a working microphone: faint, but never exact zeros.
        let clip = clip((1..=25).map(|value| value as f32).collect(), "count.wav");
        let received = played_until_five_chunks(&clip);

        assert!(received.len() >= 5, "{} chunks", received.len());
        let played: Vec<f32> = received[..3].concat();
        assert_eq!(played, clip.samples);
        for quiet in &received[3..5] {
            assert_eq!(quiet.len(), 10);
            assert!(quiet.iter().all(|sample| sample.abs() <= 1e-4));
            assert!(!crate::mic_check::is_digital_silence(quiet));
        }
        assert_ne!(received[3], received[4]);
    }

    #[test]
    fn a_clip_of_zeros_stays_zeros_after_it_ends() {
        let clip = clip(vec![0.0; 25], "muted.wav");
        let received = played_until_five_chunks(&clip);
        assert!(received.iter().all(|chunk| chunk.iter().all(|s| *s == 0.0)));
    }

    #[test]
    fn the_device_file_names_the_microphone_the_clip_stands_in_for() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("current.wav");
        write_wav(&path, spec(1, 16_000), &[0, 0]);
        let clip = Clip::load(&path).unwrap();
        assert_eq!(clip.device, None);
        assert_eq!(clip.microphone_info().id, "e2e-test-audio");

        std::fs::write(dir.path().join("current.wav.device"), "fifine\n").unwrap();
        let clip = Clip::load(&path).unwrap();
        assert_eq!(clip.device.as_deref(), Some("fifine"));
        assert_eq!(clip.microphone_info().id, "e2e-test-audio:fifine");
    }

    #[test]
    fn stops_when_the_receiver_is_gone() {
        let clip = clip(vec![0.5; 100], "gone.wav");
        let (_stop_tx, stop_rx) = bounded::<()>(1);
        let mut sends = 0;
        play(
            &clip,
            Instant::now(),
            &stop_rx,
            |_| {
                sends += 1;
                false
            },
            || {},
        );
        assert_eq!(sends, 1);
    }

    /// A busy machine runs the capture thread late, here only once the stop
    /// has come, 95 ms after the stream started: the audio due before the
    /// stop still goes out, in order, as a microphone's would. (It used to
    /// send nothing, so a quick double press recorded under the 300 ms
    /// minimum and a muted microphone went unannounced.)
    #[test]
    fn a_capture_thread_run_late_still_sends_the_audio_due_before_the_stop() {
        let clip = clip((1..=200).map(|value| value as f32).collect(), "late.wav");
        let (stop_tx, stop_rx) = bounded::<()>(1);
        stop_tx.send(()).unwrap();
        let mut received = Vec::new();
        play(
            &clip,
            Instant::now() - Duration::from_millis(95),
            &stop_rx,
            |samples| {
                received.push(samples);
                true
            },
            || panic!("no stream error"),
        );
        assert!(received.len() >= 9, "{} chunks", received.len());
        let played = received.concat();
        assert_eq!(played, clip.samples[..played.len()]);
    }

    /// A stop that comes before any audio is due sends nothing.
    #[test]
    fn a_stop_before_the_first_chunk_sends_nothing() {
        let clip = clip(vec![0.5; 100], "early.wav");
        let (stop_tx, stop_rx) = bounded::<()>(1);
        stop_tx.send(()).unwrap();
        let mut sends = 0;
        play(
            &clip,
            Instant::now() + Duration::from_secs(1),
            &stop_rx,
            |_| {
                sends += 1;
                true
            },
            || {},
        );
        assert_eq!(sends, 0);
    }
}
