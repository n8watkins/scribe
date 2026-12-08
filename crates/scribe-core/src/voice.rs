//! Whether a recording holds speech, and what to do when that is unsure.
//!
//! Speech models write text for audio with no speech in it ("Thank you.",
//! "Thanks for watching!"), so a recording with no voice must not be typed.
//! But Scribe must never throw away words someone said, so no check here
//! deletes anything: a recording judged empty is kept as the last "Nothing
//! heard" recording (see [`crate::nothing_heard`]) and can be transcribed
//! anyway.
//!
//! Two independent signals, decided over the whole recording once it ended:
//!
//! - **The voice detector**: Silero VAD (MIT), run by whisper.cpp's own
//!   `whisper-vad-speech-segments` tool shipped next to whisper-server, on
//!   the 16 kHz WAV the speech model would read ([`SileroVad`]).
//! - **The loudness gate** Scribe always had: some 30 ms at speech level
//!   (`audio::wav_has_speech`).
//!
//! They decide ([`Verdict::from_signals`]):
//!
//! - both find speech: transcribe and type it, as always;
//! - neither does: don't transcribe; "Nothing heard", the audio kept;
//! - they disagree, or the detector can't run: transcribe, then type the
//!   text unless it is only the speech model's known words for silence
//!   ([`is_silence_phrase`]); if it is, "Nothing heard" and the audio kept.
//!
//! So nothing the old gate let through is skipped untranscribed, quiet
//! speech the old gate missed is now transcribed, and a key click alone
//! (loud enough for the gate, no voice for the detector) never types the
//! model's "Thank you.". Measured on LibriSpeech and Speech Commands in
//! `docs/VOICE-CHECK.md`.

use std::{
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

use crate::{error::CommandError, host::Host};

/// What the two signals together say about a recording.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Both find speech: transcribe and type it.
    Speech,
    /// Neither does: don't transcribe; keep the audio for "Transcribe
    /// anyway".
    NoSpeech,
    /// They disagree, or the detector couldn't run: transcribe, but don't
    /// type text that is only the model's words for silence.
    Unsure,
}

impl Verdict {
    /// `detector`: whether the voice detector found speech, `None` when it
    /// couldn't run. `gate`: whether the loudness gate passed.
    pub fn from_signals(detector: Option<bool>, gate: bool) -> Self {
        match (detector, gate) {
            (Some(true), true) => Verdict::Speech,
            (Some(false), false) => Verdict::NoSpeech,
            // Without the detector, the old gate alone decides what to skip,
            // as before; what it passes is checked for silence words.
            (None, false) => Verdict::NoSpeech,
            _ => Verdict::Unsure,
        }
    }
}

/// Finds speech in a 16 kHz mono WAV.
pub trait VoiceDetector {
    /// How much speech the detector found, or why it couldn't run.
    fn speech(&self, wav: &Path) -> Result<Duration, String>;
}

/// The whisper.cpp tool that runs Silero VAD, next to whisper-server.
pub const VAD_EXECUTABLE: &str = "whisper-vad-speech-segments.exe";

/// The Silero VAD model in ggml form (MIT, from ggml-org/whisper-vad),
/// under the app's resources.
pub const VAD_MODEL: &str = "ggml-silero-v5.1.2.bin";

/// Shortest speech the detector reports. whisper.cpp's default is 250 ms,
/// which drops about one single word in ten ("up", "off", "stop"); 60 ms
/// misses under 1% (`docs/VOICE-CHECK.md`).
const MIN_SPEECH_MS: u32 = 60;

/// Longest the detector may take before the recording is treated as
/// unsure. It runs at about a hundred times real time.
const DETECTOR_TIMEOUT: Duration = Duration::from_secs(20);

/// Silero VAD through the bundled tool.
pub struct SileroVad {
    executable: PathBuf,
    model: PathBuf,
}

impl SileroVad {
    /// The bundled tool and model, or why they aren't there.
    pub fn bundled(host: &dyn Host) -> Result<Self, CommandError> {
        let executable = crate::whisper::resolve_bundled_executable(host, VAD_EXECUTABLE)?;
        let model = host
            .paths()
            .resource_dir()
            .map(|dir| dir.join("models").join(VAD_MODEL))
            .filter(|path| path.is_file())
            .ok_or_else(|| {
                CommandError::new(
                    "missing_vad_model",
                    format!(
                        "The voice detector model {VAD_MODEL} is missing from the app's resources."
                    ),
                )
            })?;
        Ok(Self { executable, model })
    }

    pub fn new(executable: PathBuf, model: PathBuf) -> Self {
        Self { executable, model }
    }
}

impl VoiceDetector for SileroVad {
    fn speech(&self, wav: &Path) -> Result<Duration, String> {
        let started = Instant::now();
        let mut command = Command::new(&self.executable);
        command
            .arg("--vad-model")
            .arg(&self.model)
            .arg("--file")
            .arg(wav)
            .args(["--threads", "2", "--no-prints"])
            .args(["--vad-min-speech-duration-ms", &MIN_SPEECH_MS.to_string()]);
        crate::whisper::suppress_console_window(&mut command);
        let output = run_with_timeout(command, DETECTOR_TIMEOUT)?;
        if !output.status.success() {
            return Err(format!(
                "the voice detector failed ({}): {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        let speech = parse_segments(&String::from_utf8_lossy(&output.stdout))?;
        log::debug!(
            "Voice detector: {:?} of speech in {:?}",
            speech,
            started.elapsed()
        );
        Ok(speech)
    }
}

fn run_with_timeout(
    mut command: Command,
    timeout: Duration,
) -> Result<std::process::Output, String> {
    use std::process::Stdio;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("could not start the voice detector: {error}"))?;
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("the voice detector took longer than {timeout:?}"));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            Err(error) => return Err(format!("the voice detector: {error}")),
        }
    }
    child
        .wait_with_output()
        .map_err(|error| format!("the voice detector's output: {error}"))
}

/// The total length of the speech segments the tool printed, as
/// `Speech segment N: start = A, end = B` in hundredths of a second, after
/// a `Detected N speech segments:` line.
pub fn parse_segments(output: &str) -> Result<Duration, String> {
    if !output.contains("Detected") {
        return Err(format!(
            "unexpected voice detector output: {}",
            output.trim()
        ));
    }
    let mut total = 0.0_f64;
    for line in output.lines() {
        let Some(rest) = line.trim().strip_prefix("Speech segment ") else {
            continue;
        };
        let value = |name: &str| -> Option<f64> {
            let start = rest.find(name)? + name.len();
            rest[start..]
                .trim_start()
                .split(|c: char| c == ',' || c.is_whitespace())
                .next()?
                .parse()
                .ok()
        };
        match (value("start ="), value("end =")) {
            (Some(start), Some(end)) if end >= start => total += end - start,
            _ => return Err(format!("unexpected voice detector line: {line}")),
        }
    }
    Ok(Duration::from_millis((total * 10.0).round() as u64))
}

/// The phrases speech models write for silence, room noise or a click,
/// measured on Scribe's noise set with whisper base.en and small.en
/// (`docs/VOICE-CHECK.md`), lowercased, without punctuation. Text made only
/// of these is not typed when the recording is [`Verdict::Unsure`].
const SILENCE_PHRASES: &[&str] = &[
    "you",
    "thank you",
    "thank you so much",
    "thank you very much",
    "thanks",
    "thanks for watching",
    "thank you for watching",
    "thank you for watching and ill see you next time",
    "please subscribe",
    "bye",
    "bye bye",
    "okay",
    "oh",
    "uh",
    "um",
    "hmm",
    "the end",
    "so",
];

/// Whether `text` is only the model's words for silence: empty, or every
/// sentence one of [`SILENCE_PHRASES`].
pub fn is_silence_phrase(text: &str) -> bool {
    let normalized: String = text
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c.is_whitespace() || c == '.' || c == '!' || c == '?' {
                c.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect();
    normalized
        .split(['.', '!', '?'])
        .map(|sentence| sentence.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|sentence| !sentence.is_empty())
        .all(|sentence| SILENCE_PHRASES.contains(&sentence.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_signals_decide_and_a_disagreement_is_unsure() {
        assert_eq!(Verdict::from_signals(Some(true), true), Verdict::Speech);
        assert_eq!(Verdict::from_signals(Some(false), false), Verdict::NoSpeech);
        // A key click: loud enough for the gate, no voice for the detector.
        assert_eq!(Verdict::from_signals(Some(false), true), Verdict::Unsure);
        // Quiet speech under the gate that the detector finds.
        assert_eq!(Verdict::from_signals(Some(true), false), Verdict::Unsure);
        // No detector: the gate decides what to skip, as before.
        assert_eq!(Verdict::from_signals(None, true), Verdict::Unsure);
        assert_eq!(Verdict::from_signals(None, false), Verdict::NoSpeech);
    }

    #[test]
    fn reads_the_tools_segments_in_hundredths_of_a_second() {
        let output = "\nDetected 2 speech segments:\nSpeech segment 0: start = 29.00, end = 221.00\nSpeech segment 1: start = 330.00, end = 377.00\n\n";
        assert_eq!(
            parse_segments(output).unwrap(),
            Duration::from_millis(2_390)
        );
        assert_eq!(
            parse_segments("Detected 0 speech segments:\n").unwrap(),
            Duration::ZERO
        );
        assert!(parse_segments("error: failed to open").is_err());
        assert!(
            parse_segments("Detected 1 speech segments:\nSpeech segment 0: start = x").is_err()
        );
    }

    #[test]
    fn the_models_words_for_silence_are_recognized_and_real_text_is_not() {
        for text in [
            "",
            " ",
            "Thank you.",
            "you",
            "Thanks for watching!",
            "Thank you. Thank you.",
            " Bye. ",
            "Thank you for watching!",
        ] {
            assert!(is_silence_phrase(text), "{text:?}");
        }
        for text in [
            "Thank you for the update.",
            "Yes.",
            "Stop.",
            "Thank you, Sarah.",
            "Thank you. See you tomorrow.",
            "you know what I mean",
        ] {
            assert!(!is_silence_phrase(text), "{text:?}");
        }
    }
}
