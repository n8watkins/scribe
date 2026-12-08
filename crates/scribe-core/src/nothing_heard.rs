//! The last recording that ended "Nothing heard", kept so it can be
//! transcribed anyway.
//!
//! Scribe never throws away words someone may have said. When a recording
//! is judged to hold no speech (`voice::Verdict`), or its text was only the
//! speech model's words for silence, its audio is kept here instead of
//! deleted: one recording, replaced by the next. "Transcribe anyway" (on the
//! "Nothing heard" notice and in History) transcribes it and saves the text
//! to History. A recording of exact digital silence (a muted microphone) is
//! not kept: nothing could have been said.

use std::{
    fs,
    path::{Path, PathBuf},
};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

const FOLDER: &str = "nothing-heard";
const AUDIO: &str = "last.wav";
const ABOUT: &str = "last.json";

/// What is kept about the last "Nothing heard" recording.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeptRecording {
    pub recorded_at: DateTime<Utc>,
    pub duration_ms: u64,
    #[serde(default)]
    pub is_note: bool,
}

fn folder(data_dir: &Path) -> PathBuf {
    data_dir.join(FOLDER)
}

/// Keeps `wav` (moved, or copied when the move can't cross volumes) as the
/// last "Nothing heard" recording, replacing the one before. Returns whether
/// it was kept; on failure the WAV is left where it was.
pub fn keep(data_dir: &Path, wav: &Path, about: &KeptRecording) -> bool {
    let folder = folder(data_dir);
    let kept = fs::create_dir_all(&folder)
        .and_then(|()| {
            let target = folder.join(AUDIO);
            if fs::rename(wav, &target).is_err() {
                fs::copy(wav, &target)?;
                let _ = fs::remove_file(wav);
            }
            let text = serde_json::to_string(about).map_err(std::io::Error::other)?;
            fs::write(folder.join(ABOUT), text)
        })
        .map_err(|error| {
            log::warn!("Could not keep the \"Nothing heard\" recording: {error}");
        })
        .is_ok();
    if kept {
        log::info!(
            "Kept the \"Nothing heard\" recording ({} ms) so it can be transcribed anyway",
            about.duration_ms
        );
    }
    kept
}

/// The kept recording, if there is one.
pub fn last(data_dir: &Path) -> Option<(PathBuf, KeptRecording)> {
    let folder = folder(data_dir);
    let audio = folder.join(AUDIO);
    if !audio.is_file() {
        return None;
    }
    let about = fs::read_to_string(folder.join(ABOUT))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())?;
    Some((audio, about))
}

/// Forgets the kept recording (after it was transcribed).
pub fn forget(data_dir: &Path) {
    let folder = folder(data_dir);
    let _ = fs::remove_file(folder.join(AUDIO));
    let _ = fs::remove_file(folder.join(ABOUT));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn about(ms: u64) -> KeptRecording {
        KeptRecording {
            recorded_at: Utc::now(),
            duration_ms: ms,
            is_note: false,
        }
    }

    #[test]
    fn keeps_one_recording_replaced_by_the_next() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        assert!(last(&data).is_none());

        let first = dir.path().join("first.wav");
        fs::write(&first, b"RIFF-first").unwrap();
        assert!(keep(&data, &first, &about(1_200)));
        assert!(!first.exists(), "moved, not copied");
        let (audio, kept) = last(&data).unwrap();
        assert_eq!(kept.duration_ms, 1_200);
        assert_eq!(fs::read(&audio).unwrap(), b"RIFF-first");

        let second = dir.path().join("second.wav");
        fs::write(&second, b"RIFF-second").unwrap();
        assert!(keep(&data, &second, &about(800)));
        let (audio, kept) = last(&data).unwrap();
        assert_eq!(kept.duration_ms, 800);
        assert_eq!(fs::read(audio).unwrap(), b"RIFF-second");

        forget(&data);
        assert!(last(&data).is_none());
    }

    #[test]
    fn a_missing_wav_is_not_kept() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!keep(dir.path(), &dir.path().join("gone.wav"), &about(1)));
        assert!(last(dir.path()).is_none());
    }
}
