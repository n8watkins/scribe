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
//!   When the detector heard a voice the gate missed (quiet speech), or
//!   couldn't run, only the classic silence phrases ("you", "Thank you.",
//!   "Thanks for watching!") are held back; when the gate passed and the
//!   detector heard no voice (a click, noise), hesitation sounds the model
//!   writes for noise ("Oh.", "Uh.", "Okay.") are held back too.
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
    /// The detector heard a voice the loudness gate missed (quiet speech):
    /// transcribe, but don't type the classic silence phrases.
    QuietVoice,
    /// The gate passed but the detector heard no voice (a click, noise):
    /// transcribe, but don't type the model's words for silence or noise.
    NoVoiceHeard,
    /// The gate passed and the detector couldn't run (not bundled, failed,
    /// too slow): transcribe, and hold back only the classic silence
    /// phrases. Short words like "Okay." or "So" are typed, as they were
    /// before the detector existed: without it nothing says they were noise.
    Unchecked,
}

impl Verdict {
    /// `detector`: whether the voice detector found speech, `None` when it
    /// couldn't run. `gate`: whether the loudness gate passed.
    pub fn from_signals(detector: Option<bool>, gate: bool) -> Self {
        match (detector, gate) {
            (Some(true), true) => Verdict::Speech,
            (Some(false), false) => Verdict::NoSpeech,
            // Without the detector, the old gate alone decides what to skip,
            // as before; what it passes is checked for the classic silence
            // phrases only.
            (None, false) => Verdict::NoSpeech,
            (None, true) => Verdict::Unchecked,
            (Some(true), false) => Verdict::QuietVoice,
            (Some(false), true) => Verdict::NoVoiceHeard,
        }
    }

    /// Whether `text` from the model is held back (not typed or saved) for
    /// this verdict: only the model's words for silence, when unsure.
    pub fn holds_back(self, text: &str) -> bool {
        match self {
            Verdict::Speech | Verdict::NoSpeech => false,
            Verdict::QuietVoice | Verdict::Unchecked => is_silence_phrase(text, false),
            Verdict::NoVoiceHeard => is_silence_phrase(text, true),
        }
    }

    /// Whether any verdict the detector could still give, with the loudness
    /// gate at `gate`, would hold `text` back ([`Verdict::holds_back`]).
    /// When it is false, the detector's answer cannot change what happens to
    /// `text`, so nothing needs to wait for it.
    pub fn may_hold_back(gate: bool, text: &str) -> bool {
        [Some(true), Some(false), None]
            .into_iter()
            .any(|detector| Verdict::from_signals(detector, gate).holds_back(text))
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

/// Longest the detector may take; after that it counts as not run. It
/// usually runs at hundreds of times real time, but a busy Windows runner
/// took up to 8 s for a 12 s dictation (`docs/VOICE-CHECK.md`, "Cost").
pub(crate) const DETECTOR_TIMEOUT: Duration = Duration::from_secs(10);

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

/// Runs `command` to the end, or kills it after `timeout`. Its output is read
/// on its own threads while it runs: a pipe holds only a few KB (about 4 KB on
/// Windows), so a tool that prints more than that before exiting (a long
/// dictation's segment lines) would otherwise block on a full pipe until the
/// time limit killed it.
fn run_with_timeout(
    mut command: Command,
    timeout: Duration,
) -> Result<std::process::Output, String> {
    use std::{io::Read, process::Stdio};
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("could not start the voice detector: {error}"))?;
    fn drain(pipe: Option<impl Read + Send + 'static>) -> Option<std::thread::JoinHandle<Vec<u8>>> {
        let mut pipe = pipe?;
        std::thread::Builder::new()
            .name("scribe-vad-output".to_string())
            .spawn(move || {
                let mut bytes = Vec::new();
                let _ = pipe.read_to_end(&mut bytes);
                bytes
            })
            .ok()
    }
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
    let collect = |reader: Option<std::thread::JoinHandle<Vec<u8>>>| {
        reader
            .and_then(|reader| reader.join().ok())
            .unwrap_or_default()
    };
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                // The readers are not waited for: a process the tool started
                // could still hold the pipes open. They end when it does.
                drop((stdout, stderr));
                return Err(format!("the voice detector took longer than {timeout:?}"));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                drop((stdout, stderr));
                return Err(format!("the voice detector: {error}"));
            }
        }
    };
    Ok(std::process::Output {
        status,
        stdout: collect(stdout),
        stderr: collect(stderr),
    })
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

/// The classic phrases speech models write for silence, lowercased, without
/// punctuation (music notes and other symbols count as nothing). Measured on
/// Scribe's noise set with whisper base.en and small.en
/// (`docs/VOICE-CHECK.md`) and the well-known training-data outros.
const SILENCE_PHRASES: &[&str] = &[
    "you",
    "thank you",
    "thank you so much",
    "thank you very much",
    "thanks for watching",
    "thank you for watching",
    "thank you for watching and ill see you next time",
    "please subscribe",
    "subtitles by the amaraorg community",
];

/// What the models write for a click or noise, measured the same way. Held
/// back only when the detector heard no voice ([`Verdict::NoVoiceHeard`]):
/// for quiet speech they are often the model's guess at a real short word.
const NOISE_PHRASES: &[&str] = &[
    "oh", "uh", "um", "ugh", "hmm", "okay", "so", "bye", "bye bye", "the end", "thanks",
];

/// Whether `text` is only the model's words for silence: empty, or every
/// sentence one of [`SILENCE_PHRASES`] (or, with `with_noise_words`, of
/// [`NOISE_PHRASES`]).
pub fn is_silence_phrase(text: &str, with_noise_words: bool) -> bool {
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
        .all(|sentence| {
            SILENCE_PHRASES.contains(&sentence.as_str())
                || (with_noise_words && NOISE_PHRASES.contains(&sentence.as_str()))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_signals_decide_and_a_disagreement_is_unsure() {
        assert_eq!(Verdict::from_signals(Some(true), true), Verdict::Speech);
        assert_eq!(Verdict::from_signals(Some(false), false), Verdict::NoSpeech);
        // A key click: loud enough for the gate, no voice for the detector.
        assert_eq!(
            Verdict::from_signals(Some(false), true),
            Verdict::NoVoiceHeard
        );
        // Quiet speech under the gate that the detector finds.
        assert_eq!(
            Verdict::from_signals(Some(true), false),
            Verdict::QuietVoice
        );
        // No detector: the gate decides what to skip, as before.
        assert_eq!(Verdict::from_signals(None, true), Verdict::Unchecked);
        assert_eq!(Verdict::from_signals(None, false), Verdict::NoSpeech);
    }

    /// Without the detector nothing says a short word was noise, so only
    /// the classic silence phrases are held back; "Okay." and "So" are typed.
    #[test]
    fn without_the_detector_only_classic_silence_phrases_are_held_back() {
        let verdict = Verdict::from_signals(None, true);
        for text in ["you", "Thank you.", "Thanks for watching!", "♪♪"] {
            assert!(verdict.holds_back(text), "{text:?}");
        }
        for text in [
            "Okay.",
            "So",
            "Thanks.",
            "Bye.",
            "Oh.",
            "Um.",
            "Hello there.",
        ] {
            assert!(!verdict.holds_back(text), "{text:?}");
        }
    }

    /// A stand-in tool that prints `bytes` of output and exits.
    fn printing_tool(dir: &Path, bytes: usize) -> Command {
        let line = "Speech segment 0: start = 1.00, end = 2.00\n";
        let mut text = String::from("Detected many speech segments:\n");
        while text.len() < bytes {
            text.push_str(line);
        }
        let file = dir.join("output.txt");
        std::fs::write(&file, &text).unwrap();
        if cfg!(windows) {
            let mut command = Command::new("cmd");
            command.arg("/C").arg("type").arg(&file);
            command
        } else {
            let mut command = Command::new("cat");
            command.arg(&file);
            command
        }
    }

    /// A long dictation prints a line per speech segment: far more than a
    /// pipe holds. The output is read while the tool runs, so it finishes.
    #[test]
    fn a_tool_that_prints_far_more_than_a_pipe_holds_finishes_in_time() {
        let dir = tempfile::tempdir().unwrap();
        let started = Instant::now();
        let output = run_with_timeout(
            printing_tool(dir.path(), 512 * 1024),
            Duration::from_secs(10),
        )
        .unwrap();
        assert!(output.status.success());
        assert!(output.stdout.len() >= 512 * 1024);
        assert!(started.elapsed() < Duration::from_secs(10));
        let speech = parse_segments(&String::from_utf8_lossy(&output.stdout)).unwrap();
        // Over 12,000 segments of 10 ms each: every line was read.
        assert!(speech > Duration::from_secs(120), "{speech:?}");
    }

    /// A tool that runs past the limit is killed and counts as not run: it
    /// never gets to finish its work.
    #[test]
    fn a_tool_that_runs_too_long_is_killed() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("finished");
        let mut command = if cfg!(windows) {
            let mut command = Command::new("cmd");
            command.arg("/C").arg(format!(
                "ping -n 4 127.0.0.1 >nul & echo done> \"{}\"",
                marker.display()
            ));
            command
        } else {
            let mut command = Command::new("sh");
            command
                .arg("-c")
                .arg(format!("sleep 3; echo done > '{}'", marker.display()));
            command
        };
        command.current_dir(dir.path());
        let started = Instant::now();
        let error = run_with_timeout(command, Duration::from_millis(300)).unwrap_err();
        assert!(error.contains("took longer than"), "{error}");
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "returned at the limit, not when the tool ended ({:?})",
            started.elapsed()
        );
        std::thread::sleep(Duration::from_secs(4));
        assert!(!marker.exists(), "the tool was killed before it finished");
    }

    #[test]
    fn a_tool_that_cannot_start_or_fails_is_an_error() {
        let error = run_with_timeout(
            Command::new("scribe-no-such-voice-tool"),
            Duration::from_secs(1),
        )
        .unwrap_err();
        assert!(error.contains("could not start"), "{error}");

        let dir = tempfile::tempdir().unwrap();
        let vad = SileroVad::new(
            if cfg!(windows) {
                PathBuf::from("cmd")
            } else {
                PathBuf::from("false")
            },
            dir.path().join("model.bin"),
        );
        assert!(vad.speech(&dir.path().join("a.wav")).is_err());
    }

    #[test]
    fn only_unsure_recordings_hold_text_back_and_quiet_voices_keep_short_words() {
        assert!(!Verdict::Speech.holds_back("Thank you."));
        assert!(Verdict::QuietVoice.holds_back("you"));
        assert!(
            !Verdict::QuietVoice.holds_back("Okay."),
            "a real quiet 'okay'"
        );
        assert!(
            Verdict::NoVoiceHeard.holds_back("Okay."),
            "the model's guess at a click"
        );
        assert!(Verdict::NoVoiceHeard.holds_back("♪♪"));
        assert!(!Verdict::NoVoiceHeard.holds_back("Turn left at the light."));
    }

    /// Text no verdict holds back needs no detector answer; text some verdict
    /// holds back does. The rule is `holds_back` itself, neither wider nor
    /// narrower.
    #[test]
    fn only_text_some_verdict_holds_back_waits_for_the_detector() {
        for text in [
            "Turn left at the light.",
            "Thank you for the update.",
            "Yes.",
            "Hello there.",
        ] {
            assert!(!Verdict::may_hold_back(true, text), "{text:?}");
            assert!(!Verdict::may_hold_back(false, text), "{text:?}");
        }
        // Classic silence phrases: held back whatever the detector says,
        // unless it hears a voice, so the answer is needed.
        for text in ["", "you", "Thank you.", "Thanks for watching!", "♪♪"] {
            assert!(Verdict::may_hold_back(true, text), "{text:?}");
        }
        // Noise words: held back only when the detector hears no voice.
        for text in ["Okay.", "So", "Oh.", "Bye."] {
            assert!(Verdict::may_hold_back(true, text), "{text:?}");
            assert!(!Verdict::Speech.holds_back(text));
            assert!(!Verdict::Unchecked.holds_back(text));
        }
    }

    /// The measured model (`docs/VOICE-CHECK.md`) and no other is bundled.
    #[test]
    fn the_bundled_model_is_the_measured_one() {
        use sha2::{Digest, Sha256};
        let model = std::fs::read(format!(
            "{}/../../app/src-tauri/resources/models/{VAD_MODEL}",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        assert_eq!(model.len(), 885_098);
        let digest: String = Sha256::digest(&model)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(
            digest,
            "29940d98d42b91fbd05ce489f3ecf7c72f0a42f027e4875919a28fb4c04ea2cf"
        );
        // Its license and source are written down beside it.
        let note = std::fs::read_to_string(format!(
            "{}/../../app/src-tauri/resources/models/README.md",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        for needed in [VAD_MODEL, "License: MIT", "885,098 bytes", &digest] {
            assert!(
                note.contains(needed),
                "resources/models/README.md lacks {needed:?}"
            );
        }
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
            "Thank you for watching!",
            "♪♪♪",
        ] {
            assert!(is_silence_phrase(text, false), "{text:?}");
        }
        for text in [" Bye. ", "Oh.", "Uh.", "Okay."] {
            assert!(!is_silence_phrase(text, false), "{text:?}");
            assert!(is_silence_phrase(text, true), "{text:?}");
        }
        for text in [
            "Thank you for the update.",
            "Yes.",
            "Stop.",
            "Thank you, Sarah.",
            "Thank you. See you tomorrow.",
            "you know what I mean",
        ] {
            assert!(!is_silence_phrase(text, true), "{text:?}");
        }
    }
}
