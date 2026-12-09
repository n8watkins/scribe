//! The last recording that ended "Nothing heard", kept so it can be
//! transcribed anyway.
//!
//! Scribe never throws away words someone may have said. When a recording
//! is judged to hold no speech (`voice::Verdict`), or its text was only the
//! speech model's words for silence, its audio is kept here instead of
//! deleted: one recording, replaced by the next. "Transcribe anyway" (on the
//! "Nothing heard" notice and in History) transcribes it. A recording of
//! exact digital silence (a muted microphone) is not kept: nothing could have
//! been said.
//!
//! Where it is kept follows the privacy settings:
//!
//! - **Saved** (`<data>/nothing-heard/`), when History and "Save audio
//!   clips" are both on: it stays until the next "Nothing heard" recording
//!   replaces it, "Transcribe anyway" uses it, "Clear history" clears it, or
//!   it is older than the History retention window (the startup sweep).
//! - **For this run only** (`<cache>/nothing-heard/`, the app's temp area),
//!   when either is off: it is removed when the next dictation ends, when
//!   Scribe exits, and by the startup sweep at once, so it never survives a
//!   restart. "Clear history" clears it too.

use std::{
    fs,
    path::{Path, PathBuf},
};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{data_hygiene::DataDirs, settings::AppSettings};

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

/// Where a "Nothing heard" recording is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keeping {
    /// On disk with the app's data, until replaced, transcribed, cleared or
    /// past the retention window.
    Saved,
    /// In the app's temp area, for this run only.
    ThisRunOnly,
}

impl Keeping {
    /// Saved only when the user keeps both History and audio clips.
    pub fn for_settings(settings: &AppSettings) -> Self {
        if settings.history_enabled && settings.save_audio_clips {
            Keeping::Saved
        } else {
            Keeping::ThisRunOnly
        }
    }

    fn folder(self, dirs: &DataDirs) -> PathBuf {
        match self {
            Keeping::Saved => dirs.data_dir.join(FOLDER),
            Keeping::ThisRunOnly => dirs.cache_dir.join(FOLDER),
        }
    }
}

/// Keeps `wav` (moved, or copied when the move can't cross volumes) as the
/// last "Nothing heard" recording, replacing the one before wherever it was.
/// Returns whether it was kept; on failure the WAV is left where it was and
/// no earlier recording remains, so "Transcribe anyway" can never pick up
/// other audio than the one just recorded.
pub fn keep(dirs: &DataDirs, keeping: Keeping, wav: &Path, about: &KeptRecording) -> bool {
    forget(dirs);
    let folder = keeping.folder(dirs);
    let target = folder.join(AUDIO);
    let kept = fs::create_dir_all(&folder)
        .and_then(|()| {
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
            "Kept the \"Nothing heard\" recording ({} ms, {:?}) so it can be transcribed anyway",
            about.duration_ms,
            keeping
        );
    } else {
        // A half-written pair must not be offered. The WAV is put back for
        // the caller when the move had already happened.
        if !wav.exists() && target.is_file() {
            let _ = fs::rename(&target, wav).or_else(|_| fs::copy(&target, wav).map(|_| ()));
        }
        forget_in(&folder);
    }
    kept
}

/// The kept recording, if there is one.
pub fn last(dirs: &DataDirs) -> Option<(PathBuf, KeptRecording)> {
    [Keeping::ThisRunOnly, Keeping::Saved]
        .into_iter()
        .find_map(|keeping| last_in(&keeping.folder(dirs)))
}

fn last_in(folder: &Path) -> Option<(PathBuf, KeptRecording)> {
    let audio = folder.join(AUDIO);
    if !audio.is_file() {
        return None;
    }
    let about = fs::read_to_string(folder.join(ABOUT))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())?;
    Some((audio, about))
}

/// Forgets the kept recording, wherever it is (after it was transcribed,
/// and on "Clear history").
pub fn forget(dirs: &DataDirs) {
    forget_in(&Keeping::Saved.folder(dirs));
    forget_in(&Keeping::ThisRunOnly.folder(dirs));
}

/// Forgets a recording kept for this run only (the next dictation ended,
/// Scribe exits, or it starts again after a crash).
pub fn forget_this_run(dirs: &DataDirs) {
    forget_in(&Keeping::ThisRunOnly.folder(dirs));
}

/// Forgets the kept recording when it is a note ("Clear notes").
pub fn forget_note(dirs: &DataDirs) {
    if last(dirs).is_some_and(|(_, about)| about.is_note) {
        forget(dirs);
    }
}

/// The startup sweep: a recording kept for the last run only goes at once,
/// a saved one goes when the settings no longer allow saving it or when it
/// was recorded before `older_than` (the History retention window).
pub fn sweep(dirs: &DataDirs, settings: &AppSettings, older_than: Option<DateTime<Utc>>) {
    forget_this_run(dirs);
    let saved = Keeping::Saved.folder(dirs);
    let expired = || match (older_than, last_in(&saved)) {
        (Some(cutoff), Some((_, about))) => about.recorded_at < cutoff,
        _ => false,
    };
    if Keeping::for_settings(settings) != Keeping::Saved || expired() {
        forget_in(&saved);
    }
}

/// History or "Save audio clips" was turned off: a saved recording becomes
/// one kept for this run only, so "Transcribe anyway" still works now but
/// nothing survives a restart.
pub fn follow_settings(dirs: &DataDirs, settings: &AppSettings) {
    if Keeping::for_settings(settings) == Keeping::Saved {
        return;
    }
    let saved = Keeping::Saved.folder(dirs);
    let Some((audio, about)) = last_in(&saved) else {
        forget_in(&saved);
        return;
    };
    let moved = keep_copy(dirs, &audio, &about);
    forget_in(&saved);
    if !moved {
        log::warn!("Could not move the \"Nothing heard\" recording to the temp area; forgot it");
    }
}

fn keep_copy(dirs: &DataDirs, audio: &Path, about: &KeptRecording) -> bool {
    let folder = Keeping::ThisRunOnly.folder(dirs);
    fs::create_dir_all(&folder)
        .and_then(|()| {
            fs::copy(audio, folder.join(AUDIO))?;
            let text = serde_json::to_string(about).map_err(std::io::Error::other)?;
            fs::write(folder.join(ABOUT), text)
        })
        .map_err(|_| forget_in(&folder))
        .is_ok()
}

fn forget_in(folder: &Path) {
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

    fn dirs(root: &Path) -> DataDirs {
        DataDirs {
            data_dir: root.join("data"),
            cache_dir: root.join("cache"),
        }
    }

    fn wav(root: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let path = root.join(name);
        fs::write(&path, bytes).unwrap();
        path
    }

    fn settings(history: bool, clips: bool) -> AppSettings {
        AppSettings {
            history_enabled: history,
            save_audio_clips: clips,
            ..AppSettings::default()
        }
    }

    #[test]
    fn keeps_one_recording_replaced_by_the_next() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = dirs(dir.path());
        assert!(last(&dirs).is_none());

        let first = wav(dir.path(), "first.wav", b"RIFF-first");
        assert!(keep(&dirs, Keeping::Saved, &first, &about(1_200)));
        assert!(!first.exists(), "moved, not copied");
        let (audio, kept) = last(&dirs).unwrap();
        assert!(audio.starts_with(&dirs.data_dir));
        assert_eq!(kept.duration_ms, 1_200);
        assert_eq!(fs::read(&audio).unwrap(), b"RIFF-first");

        // The next one replaces it, even when kept elsewhere.
        let second = wav(dir.path(), "second.wav", b"RIFF-second");
        assert!(keep(&dirs, Keeping::ThisRunOnly, &second, &about(800)));
        let (audio, kept) = last(&dirs).unwrap();
        assert!(audio.starts_with(&dirs.cache_dir));
        assert_eq!(kept.duration_ms, 800);
        assert_eq!(fs::read(audio).unwrap(), b"RIFF-second");
        assert!(!Keeping::Saved.folder(&dirs).join(AUDIO).exists());

        forget(&dirs);
        assert!(last(&dirs).is_none());
    }

    /// A failed keep leaves no recording behind, not even the one before:
    /// "Transcribe anyway" must never transcribe other audio.
    #[test]
    fn a_failed_keep_leaves_the_wav_and_no_earlier_recording() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = dirs(dir.path());
        let first = wav(dir.path(), "first.wav", b"RIFF-first");
        assert!(keep(&dirs, Keeping::Saved, &first, &about(1)));

        assert!(!keep(
            &dirs,
            Keeping::Saved,
            &dir.path().join("gone.wav"),
            &about(1)
        ));
        assert!(last(&dirs).is_none());

        // A folder that can't be made: the WAV stays where it was.
        let second = wav(dir.path(), "second.wav", b"RIFF-second");
        fs::create_dir_all(&dirs.cache_dir).unwrap();
        fs::write(dirs.cache_dir.join(FOLDER), b"a file where the folder goes").unwrap();
        assert!(!keep(&dirs, Keeping::ThisRunOnly, &second, &about(1)));
        assert_eq!(fs::read(&second).unwrap(), b"RIFF-second");
        assert!(last(&dirs).is_none());
    }

    #[test]
    fn saved_only_with_history_and_audio_clips_on() {
        assert_eq!(Keeping::for_settings(&settings(true, true)), Keeping::Saved);
        for (history, clips) in [(true, false), (false, true), (false, false)] {
            assert_eq!(
                Keeping::for_settings(&settings(history, clips)),
                Keeping::ThisRunOnly,
                "history {history}, clips {clips}"
            );
        }
    }

    /// Restart: a recording kept for the last run only is gone at once,
    /// however new.
    #[test]
    fn the_startup_sweep_removes_a_recording_kept_for_the_last_run_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = dirs(dir.path());
        let recording = wav(dir.path(), "a.wav", b"RIFF");
        assert!(keep(&dirs, Keeping::ThisRunOnly, &recording, &about(1)));

        sweep(&dirs, &settings(false, false), None);
        assert!(last(&dirs).is_none());
        assert!(!Keeping::ThisRunOnly.folder(&dirs).join(AUDIO).exists());
    }

    /// Retention: a saved recording older than the History window goes; a
    /// newer one stays.
    #[test]
    fn the_startup_sweep_applies_the_history_retention_window() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = dirs(dir.path());
        let on = settings(true, true);
        let old = KeptRecording {
            recorded_at: Utc::now() - chrono::Duration::days(8),
            ..about(1)
        };
        let cutoff = Some(Utc::now() - chrono::Duration::days(7));

        assert!(keep(
            &dirs,
            Keeping::Saved,
            &wav(dir.path(), "new.wav", b"RIFF"),
            &about(1)
        ));
        sweep(&dirs, &on, cutoff);
        assert!(last(&dirs).is_some(), "inside the window");
        sweep(&dirs, &on, None);
        assert!(last(&dirs).is_some(), "no retention window");

        assert!(keep(
            &dirs,
            Keeping::Saved,
            &wav(dir.path(), "old.wav", b"RIFF"),
            &old
        ));
        sweep(&dirs, &on, cutoff);
        assert!(last(&dirs).is_none(), "past the window");
    }

    /// Setting off: a saved recording does not survive a restart once History
    /// or audio saving is off, and turning either off moves it to this run.
    #[test]
    fn turning_history_or_audio_saving_off_keeps_it_for_this_run_only() {
        for off in [settings(false, true), settings(true, false)] {
            let dir = tempfile::tempdir().unwrap();
            let dirs = dirs(dir.path());
            assert!(keep(
                &dirs,
                Keeping::Saved,
                &wav(dir.path(), "a.wav", b"RIFF-a"),
                &about(5)
            ));

            follow_settings(&dirs, &off);
            let (audio, kept) = last(&dirs).expect("still there for this run");
            assert!(audio.starts_with(&dirs.cache_dir));
            assert_eq!(kept.duration_ms, 5);
            assert_eq!(fs::read(&audio).unwrap(), b"RIFF-a");
            assert!(!Keeping::Saved.folder(&dirs).join(AUDIO).exists());

            sweep(&dirs, &off, None);
            assert!(last(&dirs).is_none());
        }

        // A saved recording found at startup with the setting off goes too.
        let dir = tempfile::tempdir().unwrap();
        let dirs = dirs(dir.path());
        assert!(keep(
            &dirs,
            Keeping::Saved,
            &wav(dir.path(), "b.wav", b"RIFF"),
            &about(1)
        ));
        sweep(&dirs, &settings(false, true), None);
        assert!(last(&dirs).is_none());

        // With both on, nothing moves.
        assert!(keep(
            &dirs,
            Keeping::Saved,
            &wav(dir.path(), "c.wav", b"RIFF"),
            &about(1)
        ));
        follow_settings(&dirs, &settings(true, true));
        assert!(last(&dirs).unwrap().0.starts_with(&dirs.data_dir));
    }

    #[test]
    fn this_run_and_note_forgetting_leave_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = dirs(dir.path());
        assert!(keep(
            &dirs,
            Keeping::Saved,
            &wav(dir.path(), "a.wav", b"RIFF"),
            &about(1)
        ));
        forget_this_run(&dirs);
        assert!(last(&dirs).is_some(), "a saved recording outlives the run");
        forget_note(&dirs);
        assert!(last(&dirs).is_some(), "not a note");

        let note = KeptRecording {
            is_note: true,
            ..about(1)
        };
        assert!(keep(
            &dirs,
            Keeping::ThisRunOnly,
            &wav(dir.path(), "n.wav", b"RIFF"),
            &note
        ));
        forget_note(&dirs);
        assert!(last(&dirs).is_none());
    }
}
