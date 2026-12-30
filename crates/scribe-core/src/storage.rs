//! How much space Scribe's files take, for the pages that show it.
//!
//! The database is asked only which recordings there are; its lock is given
//! back before any folder is read. Links are never followed: one counts as
//! nothing, wherever it leads. Nothing here writes to the log, so no name of
//! a recording gets there.

use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

use serde::Serialize;

use crate::{
    backend::BackendState,
    before_native::DATABASE,
    core::Core,
    data_hygiene::{logs_dir, relative_to, DataDirs},
    error::CommandError,
    model_manager::models_dir,
    voice_files::{is_link, unlinked},
};

/// Some files and their sizes together.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FilesSize {
    pub files: u64,
    pub bytes: u64,
}

impl FilesSize {
    fn add(&mut self, bytes: u64) {
        self.files += 1;
        self.bytes += bytes;
    }
}

/// What Scribe keeps on this computer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageSizes {
    /// The recordings of dictations, the last one's too when it is not in
    /// History.
    pub dictation_audio: FilesSize,
    /// The recordings of notes.
    pub note_audio: FilesSize,
    /// Recordings of no entry: clips nothing points at, those set aside, and
    /// a kept "Nothing heard" one. Deleting the audio of all dictations takes
    /// these too.
    pub other_audio: FilesSize,
    /// Recordings that could not be transcribed.
    pub failed_recordings: FilesSize,
    /// Every text, and the settings: the database with its write-ahead log.
    pub text: FilesSize,
    /// The models in Scribe's own models folder.
    pub models: FilesSize,
    pub logs: FilesSize,
    /// What is free for this user on the drive the data is on; None when the
    /// system does not say.
    pub free_bytes: Option<u64>,
}

/// Measures what Scribe keeps. Reads folders, so call it off the main thread.
///
/// Not counted, as they are copies Scribe clears by itself: temporary
/// recordings, voice files and texts opened in an editor.
pub fn storage_sizes(core: &Core) -> Result<StorageSizes, CommandError> {
    let host = core.host();
    let state = core.backend();
    let recordings = recordings(state)?;
    Ok(measure(
        state.dirs(),
        &recordings,
        &models_dir(host.as_ref()),
        &logs_dir(host.as_ref()),
    ))
}

/// Every recording an entry points at, and whether it is a note's.
fn recordings(state: &BackendState) -> Result<Vec<(String, bool)>, CommandError> {
    let mut recordings = state.db()?.recordings()?;
    // One that could not be saved is only in memory.
    let last = state.last_transcript()?;
    recordings.extend(last.and_then(|last| Some((last.audio_path?, last.is_note))));
    Ok(recordings)
}

/// The size of the recording of each of `ids`, in their order: None for an
/// entry without one, and when the file is gone. For the entries of a page:
/// it looks at one file per entry and at no folder.
pub fn recording_sizes(
    state: &BackendState,
    ids: &[String],
) -> Result<Vec<Option<u64>>, CommandError> {
    let paths = state.db()?.recording_paths(ids)?;
    let last = state.last_transcript()?;
    Ok(ids
        .iter()
        .zip(paths)
        .map(|(id, path)| {
            let path = path.or_else(|| {
                let unsaved = last.as_ref().filter(|last| last.id == *id)?;
                unsaved.audio_path.clone()
            })?;
            file_size(Path::new(&path))
        })
        .collect())
}

fn measure(
    dirs: &DataDirs,
    recordings: &[(String, bool)],
    models: &Path,
    logs: &Path,
) -> StorageSizes {
    let mut sizes = StorageSizes {
        failed_recordings: folder_size(&dirs.failed_recordings()),
        models: folder_size(models),
        logs: folder_size(logs),
        other_audio: folder_size(&dirs.clips_set_aside()),
        free_bytes: free_space(&dirs.data_dir),
        ..StorageSizes::default()
    };
    for folder in crate::nothing_heard::folders(dirs) {
        let kept = folder_size(&folder);
        sizes.other_audio.files += kept.files;
        sizes.other_audio.bytes += kept.bytes;
    }
    for name in [DATABASE.to_string(), format!("{DATABASE}-wal")] {
        if let Some(bytes) = file_size(&dirs.data_dir.join(name)) {
            sizes.text.add(bytes);
        }
    }

    // One read of the clips folder instead of a look at each file.
    let clips = dirs.clips();
    let mut in_clips: HashMap<PathBuf, u64> = HashMap::new();
    each_file(&clips, |path, bytes| {
        if let Some(inside) = relative_to(&path, &clips) {
            in_clips.insert(as_named(inside), bytes);
        }
    });
    let mut elsewhere = HashSet::new();
    for (path, is_note) in recordings {
        let path = Path::new(path);
        // Taken out of the map, so a file two entries point at counts once.
        let bytes = match relative_to(path, &clips) {
            Some(inside) => in_clips.remove(&as_named(inside)),
            None if elsewhere.insert(path) => file_size(path),
            None => None,
        };
        if let Some(bytes) = bytes {
            if *is_note {
                sizes.note_audio.add(bytes);
            } else {
                sizes.dictation_audio.add(bytes);
            }
        }
    }
    for bytes in in_clips.into_values() {
        sizes.other_audio.add(bytes);
    }
    sizes
}

/// A path as the file system tells names apart: Windows ignores case.
fn as_named(path: PathBuf) -> PathBuf {
    if cfg!(windows) {
        path.to_string_lossy().to_lowercase().into()
    } else {
        path
    }
}

fn file_size(path: &Path) -> Option<u64> {
    unlinked(path)
        .filter(|about| about.is_file())
        .map(|about| about.len())
}

fn folder_size(folder: &Path) -> FilesSize {
    let mut size = FilesSize::default();
    each_file(folder, |_, bytes| size.add(bytes));
    size
}

/// Calls `found` with every file in `folder` and the folders in it, and its
/// size. Links are left out, `folder` itself included; what cannot be read
/// is skipped.
fn each_file(folder: &Path, mut found: impl FnMut(PathBuf, u64)) {
    if !unlinked(folder).is_some_and(|about| about.is_dir()) {
        return;
    }
    let mut folders = vec![folder.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            // About the entry itself, not where a link leads. On Windows it
            // comes with the listing, so this opens no file.
            let Ok(about) = entry.metadata() else {
                continue;
            };
            if is_link(&about) {
                continue;
            }
            if about.is_dir() {
                folders.push(entry.path());
            } else if about.is_file() {
                found(entry.path(), about.len());
            }
        }
    }
}

/// What this user may still write on the drive `folder` is on.
#[cfg(windows)]
pub(crate) fn free_space(folder: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows::{core::PCWSTR, Win32::Storage::FileSystem::GetDiskFreeSpaceExW};

    let wide: Vec<u16> = folder.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut free = 0u64;
    // SAFETY: `wide` ends in a null and, like `free`, outlives the call.
    unsafe { GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&mut free), None, None) }.ok()?;
    Some(free)
}

/// What this user may still write on the drive `folder` is on.
#[cfg(unix)]
#[allow(clippy::unnecessary_cast, clippy::useless_conversion)] // Their widths differ between systems.
pub(crate) fn free_space(folder: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;

    let folder = std::ffi::CString::new(folder.as_os_str().as_bytes()).ok()?;
    // SAFETY: a statvfs of zeros is a valid value, `folder` ends in a null,
    // and both outlive the call.
    let about = unsafe {
        let mut about: libc::statvfs = std::mem::zeroed();
        (libc::statvfs(folder.as_ptr(), &mut about) == 0).then_some(about)?
    };
    (about.f_bavail as u64).checked_mul(about.f_frsize as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{core::test_core::TestCore, transcript::Transcript};

    fn write(path: &Path, bytes: usize) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, vec![0; bytes]).unwrap();
    }

    fn size(files: u64, bytes: u64) -> FilesSize {
        FilesSize { files, bytes }
    }

    fn entry(state: &BackendState, clip: Option<&Path>, is_note: bool) -> Transcript {
        let mut entry = Transcript::new_last_buffer("words", None, None, None).unwrap();
        entry.is_note = is_note;
        entry.audio_path = clip.map(|clip| clip.to_string_lossy().into_owned());
        state.db().unwrap().save_note_transcript(&entry).unwrap();
        entry
    }

    /// Every kind is counted once and in its own place, wherever its files
    /// are, and what is missing counts as nothing.
    #[test]
    fn each_kind_is_counted_once_and_apart() {
        let test = TestCore::new();
        let state = test.core.backend();
        let dirs = state.dirs().clone();
        let outside = tempfile::tempdir().unwrap();
        let before = storage_sizes(&test.core).unwrap();
        assert_eq!(before.dictation_audio, size(0, 0));
        assert_eq!(before.other_audio, size(0, 0));

        let clip = |name: &str, bytes| {
            let path = dirs.clips().join(name);
            write(&path, bytes);
            path
        };
        let mut last = entry(state, Some(&clip("a.wav", 10)), false);
        entry(state, Some(&clip("b.wav", 200)), true);
        // One a user's older data folder still holds.
        let elsewhere = outside.path().join("c.wav");
        write(&elsewhere, 3000);
        entry(state, Some(&elsewhere), false);
        // Two that point at one file, one without audio, one whose file went.
        entry(state, Some(&elsewhere), false);
        entry(state, None, false);
        entry(state, Some(&dirs.clips().join("gone.wav")), false);
        // The last transcript is one of History's again.
        state.db().unwrap().save_last_transcript(&last).unwrap();
        // One only memory knows.
        last.id = "unsaved".into();
        last.audio_path = Some(clip("d.wav", 40_000).to_string_lossy().into_owned());
        state.set_unsaved_last_transcript(Some(last));

        clip("nobody.wav", 5);
        write(&dirs.clips_set_aside().join("2026-12-01/x.wav"), 60);
        write(&crate::nothing_heard::folders(&dirs)[0].join("y.wav"), 700);
        write(&dirs.failed_recordings().join("f.wav"), 8000);
        let models = models_dir(test.core.host().as_ref());
        write(&models.join("one.bin"), 11);
        write(&models.join("deeper/two.bin"), 22);
        write(&logs_dir(test.core.host().as_ref()).join("scribe.log"), 33);
        write(&dirs.data_dir.join(DATABASE), 44);
        write(&dirs.data_dir.join(format!("{DATABASE}-wal")), 55);

        let sizes = storage_sizes(&test.core).unwrap();
        assert_eq!(sizes.dictation_audio, size(3, 43_010));
        assert_eq!(sizes.note_audio, size(1, 200));
        assert_eq!(sizes.other_audio, size(3, 765));
        assert_eq!(sizes.failed_recordings, size(1, 8000));
        assert_eq!(sizes.models, size(2, 33));
        assert_eq!(sizes.logs, size(1, 33));
        assert_eq!(sizes.text, size(2, 99));
        assert!(sizes.free_bytes.is_some_and(|free| free > 0));
        test.core.shutdown();
    }

    /// A link counts as nothing: not its target's size, and not the files
    /// behind a linked folder, even one that leads back to itself.
    #[cfg(unix)]
    #[test]
    fn links_are_not_followed() {
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir().unwrap();
        let elsewhere = root.path().join("elsewhere");
        write(&elsewhere.join("big.wav"), 5000);
        let dirs = DataDirs {
            data_dir: root.path().join("data"),
            cache_dir: root.path().join("cache"),
        };
        write(&dirs.clips().join("own.wav"), 7);
        symlink(elsewhere.join("big.wav"), dirs.clips().join("linked.wav")).unwrap();
        symlink(&elsewhere, dirs.clips().join("folder")).unwrap();
        symlink(dirs.clips(), dirs.clips().join("loop")).unwrap();
        symlink(&elsewhere, dirs.failed_recordings()).unwrap();
        let outside = root.path().join("outside.wav");
        symlink(elsewhere.join("big.wav"), &outside).unwrap();

        let recordings = [
            dirs.clips().join("own.wav"),
            dirs.clips().join("linked.wav"),
            outside,
        ]
        .map(|path| (path.to_string_lossy().into_owned(), false));
        let none = root.path().join("none");
        let sizes = measure(&dirs, &recordings, &none, &none);
        assert_eq!(sizes.dictation_audio, size(1, 7));
        assert_eq!(sizes.other_audio, size(0, 0));
        assert_eq!(sizes.failed_recordings, size(0, 0));
        assert_eq!(sizes.models, size(0, 0));
    }

    /// The sizes of a page come in its order, with None where there is no
    /// recording to show, and for a dictation that is only the last one too.
    #[test]
    fn a_page_gets_the_size_of_each_recording_in_order() {
        let test = TestCore::new();
        let state = test.core.backend();
        let clip = |name: &str, bytes| {
            let path = state.dirs().clips().join(name);
            write(&path, bytes);
            path
        };
        let one = entry(state, Some(&clip("one.wav", 100)), false);
        let note = entry(state, Some(&clip("note.wav", 20)), true);
        let text_only = entry(state, None, false);
        let gone = entry(state, Some(&state.dirs().clips().join("gone.wav")), false);
        let last_only = |path: PathBuf| {
            let mut last = Transcript::new_last_buffer("last", None, None, None).unwrap();
            last.audio_path = Some(path.to_string_lossy().into_owned());
            last
        };
        let buffered = last_only(clip("buffered.wav", 3));
        let db = state.db().unwrap();
        db.save_last_transcript_with_history(&buffered, false)
            .unwrap();
        drop(db);
        let unsaved = last_only(clip("unsaved.wav", 4));
        state.set_unsaved_last_transcript(Some(unsaved.clone()));

        let ids = [&note, &text_only, &one, &gone, &buffered, &unsaved]
            .map(|entry| entry.id.clone())
            .into_iter()
            .chain(["unknown".to_string()])
            .collect::<Vec<_>>();
        assert_eq!(
            recording_sizes(state, &ids).unwrap(),
            [Some(20), None, Some(100), None, Some(3), Some(4), None]
        );
        test.core.shutdown();
    }

    /// Ten thousand clips take one read of their folder. The limit is far
    /// above what it takes (some tens of milliseconds), and far below what
    /// comparing every entry with every file would.
    #[test]
    fn ten_thousand_clips_are_quick() {
        let root = tempfile::tempdir().unwrap();
        let dirs = DataDirs {
            data_dir: root.path().join("data"),
            cache_dir: root.path().join("cache"),
        };
        fs::create_dir_all(dirs.clips()).unwrap();
        let recordings: Vec<_> = (0..10_000)
            .map(|i| {
                let path = dirs.clips().join(format!("tx_{i}.wav"));
                fs::write(&path, b"RIFF").unwrap();
                (path.to_string_lossy().into_owned(), i % 10 == 0)
            })
            .collect();
        let none = root.path().join("none");
        let started = std::time::Instant::now();
        let sizes = measure(&dirs, &recordings, &none, &none);
        let took = started.elapsed();
        println!("10,000 clips took {took:?}");
        assert_eq!(sizes.dictation_audio, size(9000, 36_000));
        assert_eq!(sizes.note_audio, size(1000, 4000));
        assert!(took < std::time::Duration::from_secs(5), "{took:?}");
    }
}
