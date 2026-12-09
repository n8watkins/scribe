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
//!   it is older than the History retention window (checked at startup,
//!   after each saved dictation and when the window is shortened).
//! - **For this run only** (`<cache>/nothing-heard/`, the app's temp area),
//!   when either is off: it is removed when the next dictation ends, when
//!   Scribe exits, and by the startup sweep at once, so it never survives a
//!   restart. "Clear history" clears it too.
//!
//! Every change here runs under one lock, so deciding where to keep a
//! recording and moving it when the settings change can't interleave.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{data_hygiene::DataDirs, settings::AppSettings};

const FOLDER: &str = "nothing-heard";
const AUDIO: &str = "last.wav";
const ABOUT: &str = "last.json";
const ABOUT_PARTIAL: &str = "last.json.partial";

/// Held while the kept recording is decided on, written, moved or removed.
static LOCK: Mutex<()> = Mutex::new(());

fn lock() -> MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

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

/// Keeps `wav` in `keeping`'s place; see [`keep_deciding`].
pub fn keep(dirs: &DataDirs, keeping: Keeping, wav: &Path, about: &KeptRecording) -> bool {
    keep_deciding(dirs, || keeping, wav, about)
}

/// Keeps `wav` (moved, or copied when the move can't cross volumes) as the
/// last "Nothing heard" recording, replacing the one before wherever it was,
/// in the place `decide` names. `decide` (which reads the settings) runs
/// under the same lock as [`follow_settings`]: either it sees the new
/// settings, or the recording is in place before `follow_settings` moves it.
/// Returns whether it was kept; on failure the WAV is left where it was and
/// no earlier recording remains, so "Transcribe anyway" can never pick up
/// other audio than the one just recorded.
pub fn keep_deciding(
    dirs: &DataDirs,
    decide: impl FnOnce() -> Keeping,
    wav: &Path,
    about: &KeptRecording,
) -> bool {
    let _lock = lock();
    let keeping = decide();
    forget_unlocked(dirs);
    let folder = keeping.folder(dirs);
    let target = folder.join(AUDIO);
    let kept = fs::create_dir_all(&folder)
        .and_then(|()| {
            if fs::rename(wav, &target).is_err() {
                fs::copy(wav, &target)?;
                let _ = fs::remove_file(wav);
            }
            write_about(&folder, about)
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

/// Writes the description beside the audio in one step (a partial file,
/// then a rename), so a crash never leaves half a description.
fn write_about(folder: &Path, about: &KeptRecording) -> std::io::Result<()> {
    let text = serde_json::to_string(about).map_err(std::io::Error::other)?;
    let partial = folder.join(ABOUT_PARTIAL);
    fs::write(&partial, text)?;
    fs::rename(&partial, folder.join(ABOUT))
}

/// The kept recording, if there is one.
pub fn last(dirs: &DataDirs) -> Option<(PathBuf, KeptRecording)> {
    let _lock = lock();
    last_unlocked(dirs).map(|(path, about, _)| (path, about))
}

/// Where the kept recording is, if there is one.
pub fn kept_where(dirs: &DataDirs) -> Option<Keeping> {
    let _lock = lock();
    last_unlocked(dirs).map(|(_, _, keeping)| keeping)
}

fn last_unlocked(dirs: &DataDirs) -> Option<(PathBuf, KeptRecording, Keeping)> {
    [Keeping::ThisRunOnly, Keeping::Saved]
        .into_iter()
        .find_map(|keeping| {
            last_in(&keeping.folder(dirs)).map(|(path, about)| (path, about, keeping))
        })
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
    let _lock = lock();
    forget_unlocked(dirs);
}

fn forget_unlocked(dirs: &DataDirs) {
    forget_in(&Keeping::Saved.folder(dirs));
    forget_in(&Keeping::ThisRunOnly.folder(dirs));
}

/// Forgets a recording kept for this run only (the next dictation ended,
/// Scribe exits, or it starts again after a crash).
pub fn forget_this_run(dirs: &DataDirs) {
    let _lock = lock();
    forget_in(&Keeping::ThisRunOnly.folder(dirs));
}

/// Forgets the kept recording when it is a note ("Clear notes"), and any
/// half-kept leftovers.
pub fn forget_note(dirs: &DataDirs) {
    let _lock = lock();
    tidy(dirs);
    if last_unlocked(dirs).is_some_and(|(_, about, _)| about.is_note) {
        forget_unlocked(dirs);
    }
}

/// The startup sweep: a recording kept for the last run only goes at once,
/// a saved one goes when the settings no longer allow saving it or when it
/// is past the History retention window, and half-kept leftovers go.
pub fn sweep(dirs: &DataDirs, settings: &AppSettings) {
    let _lock = lock();
    forget_in(&Keeping::ThisRunOnly.folder(dirs));
    tidy(dirs);
    if Keeping::for_settings(settings) != Keeping::Saved {
        forget_in(&Keeping::Saved.folder(dirs));
    }
    expire_unlocked(dirs, settings.history_retention_days);
}

/// A saved recording past the History retention window (`days`; none keeps
/// it) goes, as History rows do.
pub fn expire(dirs: &DataDirs, days: Option<u16>) {
    let _lock = lock();
    tidy(dirs);
    expire_unlocked(dirs, days);
}

fn expire_unlocked(dirs: &DataDirs, days: Option<u16>) {
    let Some(days) = days else {
        return;
    };
    let cutoff = Utc::now() - chrono::Duration::days(i64::from(days));
    let saved = Keeping::Saved.folder(dirs);
    if last_in(&saved).is_some_and(|(_, about)| about.recorded_at < cutoff) {
        forget_in(&saved);
    }
}

/// Removes a folder's files when they don't make a readable pair (a crash
/// between writing the audio and its description, or a damaged
/// description): nothing could offer or expire such audio.
fn tidy(dirs: &DataDirs) {
    for keeping in [Keeping::Saved, Keeping::ThisRunOnly] {
        let folder = keeping.folder(dirs);
        let _ = fs::remove_file(folder.join(ABOUT_PARTIAL));
        let any = folder.join(AUDIO).exists() || folder.join(ABOUT).exists();
        if any && last_in(&folder).is_none() {
            log::warn!("Removed a half-kept \"Nothing heard\" recording ({keeping:?})");
            forget_in(&folder);
        }
    }
}

/// History or "Save audio clips" was turned off: a saved recording becomes
/// one kept for this run only, so "Transcribe anyway" still works now but
/// nothing survives a restart. Runs under the same lock as the keep, after
/// the new settings are stored.
pub fn follow_settings(dirs: &DataDirs, settings: &AppSettings) {
    if Keeping::for_settings(settings) == Keeping::Saved {
        return;
    }
    let _lock = lock();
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
            write_about(&folder, about)
        })
        .map_err(|_| forget_in(&folder))
        .is_ok()
}

fn forget_in(folder: &Path) {
    let _ = fs::remove_file(folder.join(AUDIO));
    let _ = fs::remove_file(folder.join(ABOUT));
    let _ = fs::remove_file(folder.join(ABOUT_PARTIAL));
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

        sweep(&dirs, &settings(false, false));
        assert!(last(&dirs).is_none());
        assert!(!Keeping::ThisRunOnly.folder(&dirs).join(AUDIO).exists());
    }

    /// Retention: a saved recording older than the History window goes; a
    /// newer one stays.
    #[test]
    fn the_startup_sweep_applies_the_history_retention_window() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = dirs(dir.path());
        let week = AppSettings {
            history_retention_days: Some(7),
            ..settings(true, true)
        };
        let forever = AppSettings {
            history_retention_days: None,
            ..settings(true, true)
        };
        let old = KeptRecording {
            recorded_at: Utc::now() - chrono::Duration::days(8),
            ..about(1)
        };

        assert!(keep(
            &dirs,
            Keeping::Saved,
            &wav(dir.path(), "new.wav", b"RIFF"),
            &about(1)
        ));
        sweep(&dirs, &week);
        assert!(last(&dirs).is_some(), "inside the window");

        assert!(keep(
            &dirs,
            Keeping::Saved,
            &wav(dir.path(), "old.wav", b"RIFF"),
            &old
        ));
        sweep(&dirs, &forever);
        assert!(last(&dirs).is_some(), "no retention window");
        sweep(&dirs, &week);
        assert!(last(&dirs).is_none(), "past the window");
    }

    /// Retention while Scribe runs: `expire` (called where History rows are
    /// trimmed) removes a saved recording past the window, never a newer one
    /// or one kept for this run only.
    #[test]
    fn expire_removes_only_a_saved_recording_past_the_window() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = dirs(dir.path());
        let old = KeptRecording {
            recorded_at: Utc::now() - chrono::Duration::days(8),
            ..about(1)
        };
        assert!(keep(
            &dirs,
            Keeping::Saved,
            &wav(dir.path(), "a.wav", b"RIFF"),
            &old
        ));
        expire(&dirs, None);
        expire(&dirs, Some(30));
        assert!(last(&dirs).is_some());
        expire(&dirs, Some(7));
        assert!(last(&dirs).is_none());

        assert!(keep(
            &dirs,
            Keeping::ThisRunOnly,
            &wav(dir.path(), "b.wav", b"RIFF"),
            &old
        ));
        expire(&dirs, Some(7));
        assert!(last(&dirs).is_some(), "this run's own rules apply");
    }

    /// A crash between the audio and its description, or a damaged
    /// description, leaves files nothing can offer: the sweep removes them.
    #[test]
    fn half_kept_leftovers_are_removed() {
        for (audio, about_text) in [
            (true, None),
            (true, Some("not json")),
            (
                false,
                Some("{\"recordedAt\":\"2026-12-08T00:00:00Z\",\"durationMs\":1}"),
            ),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let dirs = dirs(dir.path());
            let folder = Keeping::Saved.folder(&dirs);
            fs::create_dir_all(&folder).unwrap();
            if audio {
                fs::write(folder.join(AUDIO), b"RIFF").unwrap();
            }
            if let Some(text) = about_text {
                fs::write(folder.join(ABOUT), text).unwrap();
            }
            fs::write(folder.join(ABOUT_PARTIAL), b"{").unwrap();
            assert!(last(&dirs).is_none());

            sweep(&dirs, &settings(true, true));

            for name in [AUDIO, ABOUT, ABOUT_PARTIAL] {
                assert!(
                    !folder.join(name).exists(),
                    "{name} left ({audio}, {about_text:?})"
                );
            }
        }

        // A whole pair is not touched, and the description has no partial file.
        let dir = tempfile::tempdir().unwrap();
        let dirs = dirs(dir.path());
        assert!(keep(
            &dirs,
            Keeping::Saved,
            &wav(dir.path(), "a.wav", b"RIFF"),
            &about(1)
        ));
        assert!(!Keeping::Saved.folder(&dirs).join(ABOUT_PARTIAL).exists());
        sweep(&dirs, &settings(true, true));
        assert!(last(&dirs).is_some());
    }

    /// Deciding where to keep and following a settings change share one
    /// lock: a keep that decided "Saved" before History was turned off is in
    /// place before `follow_settings` runs, so it is moved, never left saved.
    #[test]
    fn a_keep_that_decided_before_history_was_turned_off_is_moved() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = std::sync::Arc::new(dirs(dir.path()));
        let recording = wav(dir.path(), "a.wav", b"RIFF");
        let (decided_tx, decided_rx) = std::sync::mpsc::channel();
        let keeper = {
            let dirs = dirs.clone();
            std::thread::spawn(move || {
                keep_deciding(
                    &dirs,
                    || {
                        // Read the settings (History on), then give the
                        // settings change time to run before the keep goes
                        // on: without the lock it would find nothing to move.
                        decided_tx.send(()).unwrap();
                        std::thread::sleep(std::time::Duration::from_millis(300));
                        Keeping::Saved
                    },
                    &recording,
                    &about(1),
                )
            })
        };
        decided_rx.recv().unwrap();
        let follower = {
            let dirs = dirs.clone();
            std::thread::spawn(move || follow_settings(&dirs, &settings(false, true)))
        };
        assert!(keeper.join().unwrap());
        follower.join().unwrap();

        let (audio, _) = last(&dirs).expect("kept");
        assert!(audio.starts_with(&dirs.cache_dir), "{audio:?}");
        assert!(!Keeping::Saved.folder(&dirs).join(AUDIO).exists());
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

            sweep(&dirs, &off);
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
        sweep(&dirs, &settings(false, true));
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
