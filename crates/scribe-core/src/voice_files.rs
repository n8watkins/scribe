//! Voice files: copies of recordings that are put on the clipboard as files.
//!
//! "Copy audio" gives other apps a file, and an app may read it long after
//! the copy. It is never the recording itself: that one has a name nobody
//! would recognize and goes with its entry. It is a copy named after the
//! first words of the text ([`file_name`]), in the app's temp area, which is
//! never backed up.
//!
//! `<cache>/voice-files/dictations/<entry>/Can you check the login flow.wav`
//! `<cache>/voice-files/notes/<entry>/...`
//!
//! Every entry has a folder of its own (named by a hash of its id), so two
//! entries that start with the same words never replace each other's file.
//!
//! How long a voice file stays:
//!
//! - **The user deletes something**: the entry, "Clear history", "Clear
//!   notes", clearing a last transcript that is in no History, a shorter
//!   "Keep" window. Its voice files go at once ([`forget`],
//!   [`forget_kind`], [`forget_all_but`]). One that another app holds open is
//!   marked, and goes at the next [`sweep`] that can delete it.
//! - **The recording goes on its own** (retention, or with History off the
//!   next dictation), or **the user edits the text** the file is named after
//!   ([`text_changed`]), or **a dictation becomes a note** or a note a
//!   dictation ([`kind_changed`]): it goes too, but [`JUST_COPIED`] after the copy at
//!   the earliest, since an app may still be about to read it.
//! - **Neither**: the last [`KEEP_NEWEST`] and everything younger than
//!   [`KEEP_FOR`] stay.
//!
//! [`sweep`] is that clean-up. It runs at startup, after every saved
//! dictation and before each new copy (`data_hygiene::sweep_voice_files`).
//!
//! Only what Scribe made is deleted, in folders named by a hash, and never
//! through a link or a junction ([`is_own_folder`], [`own_files`]). Every name
//! it gives a file is recorded first ([`record`]), and a file without a record
//! is the user's:
//!
//! - One saved beside the copy, or a copy that was renamed, stays, and is
//!   never replaced by a new copy. So does a copy whose record was lost.
//! - A copy that was edited and saved under the name Scribe gave it is still
//!   Scribe's: it goes with its entry, and the next copy replaces it. It holds
//!   the voice the user asked to delete, and an app that only rewrites a file
//!   it opened looks the same.
//! - A crash after the record leaves one without a file, which the next
//!   clean-up drops. There is never a copy without a record.
//!
//! Nothing here logs a file name, a path or a word of the text.
//!
//! Every change runs under one lock, a leaf as `nothing_heard`'s is: while it
//! is held nothing here takes another lock or calls back into the app, and
//! callers let go of the database first.

use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
    time::{Duration, SystemTime},
};

use sha2::{Digest, Sha256};

use crate::{
    data_hygiene::{files_identical, DataDirs},
    db::transcript_audio_missing,
    error::CommandError,
    transcript::Transcript,
};

/// The newest voice files kept, however old they are.
const KEEP_NEWEST: usize = 20;
/// Voice files younger than this are kept, however many there are.
const KEEP_FOR: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// How long a copy may still be waiting to be pasted: only the user deleting
/// its entry takes it sooner.
const JUST_COPIED: Duration = Duration::from_secs(60 * 60);

/// How much of the text the file's name holds.
const NAME_WORDS: usize = 6;
const NAME_CHARS: usize = 40;

const DICTATIONS: &str = "dictations";
const NOTES: &str = "notes";
/// A copy being made. Never handed out.
const PARTIAL: &str = "copying.partial";
/// In the folder of an entry that was deleted while a file of it could not
/// be: the next sweep tries again.
const DELETED: &str = "deleted";
/// In the folder of an entry whose text was edited while a file named after
/// the old text could not go yet: it goes [`JUST_COPIED`] after its copy.
const OUTDATED: &str = "outdated";
/// What the record of a name Scribe gave a file ends with ([`record`]).
const GIVEN: &str = "given";

static LOCK: Mutex<()> = Mutex::new(());

fn lock() -> MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Copies `transcript`'s recording to its voice file and returns that file's
/// path. A second copy of the same recording gives the same file, as fresh as
/// the first time.
pub fn make(dirs: &DataDirs, transcript: &Transcript) -> Result<PathBuf, CommandError> {
    make_at(dirs, transcript, SystemTime::now())
}

/// [`make`] as if it were `now`.
fn make_at(
    dirs: &DataDirs,
    transcript: &Transcript,
    now: SystemTime,
) -> Result<PathBuf, CommandError> {
    let recording = transcript
        .audio_path
        .as_deref()
        .map(Path::new)
        .filter(|path| path.is_file())
        .ok_or_else(transcript_audio_missing)?;

    let _lock = lock();
    let folder = kind_folder(dirs, transcript.is_note).join(key(&transcript.id));
    make_own_folder(dirs, &folder).map_err(copy_failed)?;
    // An entry deleted once and restored from a backup is wanted again. A
    // file with an older text's name goes by its own age (`sweep`).
    for mark in [DELETED, OUTDATED] {
        let _ = fs::remove_file(folder.join(mark));
    }
    drop_records(&folder);

    let names = names(transcript).map(|name| folder.join(name));
    if let Some(same) = names
        .iter()
        .find(|path| is_recording(path) && is_own_file(path) && files_identical(recording, path))
    {
        date(same, now);
        return Ok(same.clone());
    }

    let partial = folder.join(PARTIAL);
    // One left by a crash, or anything in its place, is not written into.
    let _ = fs::remove_file(&partial);
    fs::copy(recording, &partial).map_err(|error| {
        let _ = fs::remove_file(&partial);
        copy_failed(error)
    })?;
    date(&partial, now);
    // Another name when a file that is no longer the recording (an app saved
    // over it) can't be replaced, because it is still open.
    let mut refused = None;
    for path in names {
        // Never over a file of the user's.
        let is_free =
            fs::symlink_metadata(&path).is_err_and(|error| error.kind() == io::ErrorKind::NotFound);
        if !is_free && !is_recording(&path) {
            continue;
        }
        match record(&path).and_then(|()| fs::rename(&partial, &path)) {
            Ok(()) => return Ok(path),
            Err(error) => refused = Some(error),
        }
    }
    let _ = fs::remove_file(&partial);
    drop_records(&folder);
    Err(copy_failed(refused.unwrap_or_else(|| {
        io::Error::from(io::ErrorKind::AlreadyExists)
    })))
}

/// Deletes the voice files of one entry.
pub fn forget(dirs: &DataDirs, transcript_id: &str) {
    let _lock = lock();
    for folder in folders_of(dirs, transcript_id) {
        remove_entry(&folder);
    }
}

/// After an edit of `transcript`'s text: deletes its voice files named after
/// the old one. One just copied stays until it is no longer that.
pub fn text_changed(dirs: &DataDirs, transcript: &Transcript) {
    let _lock = lock();
    let now = SystemTime::now();
    let names = names(transcript);
    for folder in folders_of(dirs, &transcript.id) {
        for (path, made) in recordings_in(&folder) {
            let current = names
                .iter()
                .any(|name| path.file_name() == Some(name.as_ref()));
            if !current && (is_just_copied(made, now) || !delete_file(&path)) {
                mark(&folder, OUTDATED);
            }
        }
        drop_records(&folder);
        // Only an empty folder goes.
        let _ = fs::remove_dir(&folder);
    }
}

/// After the entry `transcript_id` became a note, or a dictation when it
/// `was_note`: deletes its voice files among those of the kind it was. One
/// just copied stays until it is no longer that.
pub fn kind_changed(dirs: &DataDirs, transcript_id: &str, was_note: bool) {
    let _lock = lock();
    let now = SystemTime::now();
    let Some(kind) = own_kind_folder(dirs, was_note) else {
        return;
    };
    let folder = kind.join(key(transcript_id));
    if !is_own_folder(&folder) {
        return;
    }
    for (path, made) in recordings_in(&folder) {
        if is_just_copied(made, now) || !delete_file(&path) {
            mark(&folder, OUTDATED);
        }
    }
    drop_records(&folder);
    // Only an empty folder goes.
    let _ = fs::remove_dir(&folder);
}

/// Deletes the voice files of the dictations ("Clear history") or the notes
/// ("Clear notes"), but those of the entries that `stay`: a clear that had to
/// wait leaves what was made meanwhile. `cleared` is when the others were
/// gone: an entry copied since was saved after `stay` was read. A date still
/// to come (the clock was set back) is no such copy's.
pub fn forget_kind(dirs: &DataDirs, is_note: bool, stay: &[String], cleared: SystemTime) {
    let stay = Entries::of(stay);
    let _lock = lock();
    let now = SystemTime::now();
    for folder in entries(dirs, is_note) {
        let copied_since = || {
            recordings_in(&folder)
                .iter()
                .any(|(_, made)| *made > cleared && *made <= now)
        };
        if !stay.have(&folder) && !copied_since() {
            remove_entry(&folder);
        }
    }
}

/// Deletes the voice files of every entry but these: for a "Keep" window the
/// user made shorter, which deletes the recordings past it.
pub fn forget_all_but(dirs: &DataDirs, transcript_ids: &[String]) {
    let kept = Entries::of(transcript_ids);
    let _lock = lock();
    for folder in all_entries(dirs) {
        if !kept.have(&folder) {
            remove_entry(&folder);
        }
    }
}

/// Whether there is anything a [`sweep`] could look at.
pub fn any(dirs: &DataDirs) -> bool {
    root(dirs).exists()
}

/// The clean-up (see the top of this file): voice files whose recording is
/// gone, old ones, those marked as deleted or outdated, and what a crash left
/// half-copied. Returns how many entries' files it removed.
///
/// `with_recordings` is the entries that still have a recording, read before
/// this is called (never under the lock); an entry saved and copied since has
/// just been copied. `None` when it could not be read: then no file goes for
/// having lost its recording.
pub fn sweep(dirs: &DataDirs, with_recordings: Option<&[String]>) -> usize {
    let with_recordings = with_recordings.map(Entries::of);
    let _lock = lock();
    let now = SystemTime::now();
    let mut removed = 0;
    let mut kept = Vec::new();
    for folder in all_entries(dirs) {
        let files = recordings_in(&folder);
        let newest = files.iter().map(|(_, made)| *made).max();
        let unwanted = || {
            folder.join(OUTDATED).exists()
                || with_recordings
                    .as_ref()
                    .is_some_and(|entries| !entries.have(&folder))
        };
        match newest.filter(|made| {
            !folder.join(DELETED).exists() && (is_just_copied(*made, now) || !unwanted())
        }) {
            Some(newest) => {
                // Earlier copies of the entry, under an older text's name or
                // changed by an app.
                for (path, made) in files {
                    if made != newest && !is_just_copied(made, now) {
                        delete_file(&path);
                    }
                }
                drop_records(&folder);
                kept.push((newest, folder));
            }
            None => removed += usize::from(remove_entry(&folder)),
        }
    }
    kept.sort_by_key(|(made, _)| std::cmp::Reverse(*made));
    for (made, folder) in kept.into_iter().skip(KEEP_NEWEST) {
        // A time in the future (the clock was set back) counts as new.
        if now.duration_since(made).is_ok_and(|age| age >= KEEP_FOR) {
            removed += usize::from(remove_entry(&folder));
        }
    }
    removed
}

fn root(dirs: &DataDirs) -> PathBuf {
    dirs.cache_dir.join("voice-files")
}

fn kind_folder(dirs: &DataDirs, is_note: bool) -> PathBuf {
    root(dirs).join(if is_note { NOTES } else { DICTATIONS })
}

/// An entry's folder name: any id (a restored backup can hold any text) as a
/// safe and short name.
fn key(transcript_id: &str) -> String {
    Sha256::digest(transcript_id.as_bytes())
        .iter()
        .take(16)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Whether a name is one [`key`] gives.
fn is_key(name: &str) -> bool {
    name.len() == 32 && name.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Entries, by the names of their folders.
struct Entries(HashSet<String>);

impl Entries {
    fn of(transcript_ids: &[String]) -> Self {
        Self(transcript_ids.iter().map(|id| key(id)).collect())
    }

    fn have(&self, folder: &Path) -> bool {
        folder
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| self.0.contains(name))
    }
}

/// What is at `path` itself, unless it is a link of any kind.
pub(crate) fn unlinked(path: &Path) -> Option<fs::Metadata> {
    fs::symlink_metadata(path)
        .ok()
        .filter(|about| !is_link(about))
}

/// A symbolic link, and on Windows any reparse point, which a junction is.
/// `about` is what is known of the thing itself, not of where it leads.
pub(crate) fn is_link(about: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if about.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    about.is_symlink()
}

fn is_own_folder(path: &Path) -> bool {
    unlinked(path).is_some_and(|about| about.is_dir())
}

fn is_own_file(path: &Path) -> bool {
    unlinked(path).is_some_and(|about| about.is_file())
}

/// Makes an entry's folder, one level at a time: a link in the way is an
/// error, not a place to put a recording.
fn make_own_folder(dirs: &DataDirs, folder: &Path) -> io::Result<()> {
    fs::create_dir_all(&dirs.cache_dir)?;
    let kind = folder.parent().unwrap_or(folder);
    for level in [root(dirs).as_path(), kind, folder] {
        match fs::create_dir(level) {
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error),
            _ if !is_own_folder(level) => return Err(io::ErrorKind::NotADirectory.into()),
            _ => {}
        }
    }
    Ok(())
}

/// The folder of one kind, when it and the one above it are Scribe's own.
fn own_kind_folder(dirs: &DataDirs, is_note: bool) -> Option<PathBuf> {
    let folder = kind_folder(dirs, is_note);
    (is_own_folder(&root(dirs)) && is_own_folder(&folder)).then_some(folder)
}

/// The folders one entry has: as a dictation, as a note.
fn folders_of(dirs: &DataDirs, transcript_id: &str) -> Vec<PathBuf> {
    let key = key(transcript_id);
    [false, true]
        .into_iter()
        .filter_map(|is_note| own_kind_folder(dirs, is_note))
        .map(|kind| kind.join(&key))
        .filter(|folder| is_own_folder(folder))
        .collect()
}

/// Every entry's folder of one kind; anything else there is not Scribe's.
fn entries(dirs: &DataDirs, is_note: bool) -> Vec<PathBuf> {
    let found = own_kind_folder(dirs, is_note).and_then(|folder| fs::read_dir(folder).ok());
    found
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_name().to_str().is_some_and(is_key))
        .map(|entry| entry.path())
        .filter(|path| is_own_folder(path))
        .collect()
}

fn all_entries(dirs: &DataDirs) -> Vec<PathBuf> {
    [false, true]
        .into_iter()
        .flat_map(|is_note| entries(dirs, is_note))
        .collect()
}

/// Where it is recorded that Scribe gave a file the name of `path`: an empty
/// file beside it, named by a hash, since a deleted entry's words may not stay
/// behind. Windows sees no upper and lower case in names, so neither does it.
fn record_of(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_str()?;
    Some(path.with_file_name(format!("{}.{GIVEN}", key(&name.to_lowercase()))))
}

/// Records that the name of `path` is Scribe's, before there is a file.
fn record(path: &Path) -> io::Result<()> {
    let record = record_of(path).ok_or(io::ErrorKind::InvalidInput)?;
    match fs::File::create_new(&record) {
        Err(_) if is_own_file(&record) => Ok(()),
        made => made.map(drop),
    }
}

/// Drops the records of names no file in the folder has any more, so that a
/// file the user gives such a name later is theirs. None when the folder
/// can't be read.
fn drop_records(folder: &Path) {
    let Ok(found) = fs::read_dir(folder).and_then(|entries| {
        entries
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<io::Result<Vec<_>>>()
    }) else {
        return;
    };
    let in_use: HashSet<PathBuf> = found.iter().filter_map(|path| record_of(path)).collect();
    for path in &found {
        let is_record = path
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_suffix(GIVEN)?.strip_suffix('.'))
            .is_some_and(is_key);
        if is_record && !in_use.contains(path) && is_own_file(path) {
            delete_file(path);
        }
    }
}

/// The files Scribe makes in an entry's folder, but for the records: voice
/// files, a copy that was not finished, and the marks.
fn own_files(folder: &Path) -> Vec<PathBuf> {
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            let mark = [PARTIAL, DELETED, OUTDATED]
                .iter()
                .any(|name| path.file_name() == Some(name.as_ref()));
            (mark || is_recording(path)) && is_own_file(path)
        })
        .collect()
}

/// Whether the name of `path` is one Scribe gave a voice file here. Not when
/// that can't be read: then the file counts as the user's.
fn is_recording(path: &Path) -> bool {
    record_of(path).is_some_and(|record| is_own_file(&record))
}

/// The finished voice files in an entry's folder, with when each was last
/// copied.
fn recordings_in(folder: &Path) -> Vec<(PathBuf, SystemTime)> {
    own_files(folder)
        .into_iter()
        .filter(|path| is_recording(path))
        .filter_map(|path| {
            let made = unlinked(&path)?.modified().ok()?;
            Some((path, made))
        })
        .collect()
}

/// Whether a file copied at `made` may still be waiting to be pasted. A time
/// far in the future (the clock was set back) says nothing, so it is not.
fn is_just_copied(made: SystemTime, now: SystemTime) -> bool {
    let apart = now
        .duration_since(made)
        .unwrap_or_else(|ahead| ahead.duration());
    apart < JUST_COPIED
}

/// Deletes one file; false when it is still there (open in another app).
fn delete_file(path: &Path) -> bool {
    #[cfg(all(test, not(windows)))]
    if tests::is_held_open(path) {
        return false;
    }
    match fs::remove_file(path) {
        Ok(()) => true,
        Err(error) => error.kind() == io::ErrorKind::NotFound,
    }
}

/// Leaves a mark in an entry's folder. Returns whether it is new.
fn mark(folder: &Path, name: &str) -> bool {
    // Never into something that is already there.
    fs::File::create_new(folder.join(name)).is_ok()
}

/// Deletes an entry's files, and its folder when nothing else is in it.
/// Marks it when a file is still open in another app. Returns whether
/// anything was there and all of it is gone.
fn remove_entry(folder: &Path) -> bool {
    let files = own_files(folder);
    let mut open = false;
    for path in &files {
        if path.file_name() != Some(DELETED.as_ref()) {
            open |= !delete_file(path);
        }
    }
    if open {
        // Once, not at every try. Nothing that could name the file.
        if mark(folder, DELETED) {
            log::warn!("A copied recording could not be deleted yet; Scribe tries again later");
        }
        return false;
    }
    delete_file(&folder.join(DELETED));
    drop_records(folder);
    fs::remove_dir(folder).is_ok() || !files.is_empty()
}

/// Dates a file: a copy keeps the recording's own time on Windows, and the
/// clean-up goes by when it was last put on the clipboard. Best effort.
fn date(path: &Path, now: SystemTime) {
    let _ = fs::File::options()
        .write(true)
        .open(path)
        .and_then(|file| file.set_modified(now));
}

fn copy_failed(error: io::Error) -> CommandError {
    CommandError::new(
        "audio_copy_failed",
        format!("Could not copy the recording. {error}"),
    )
}

/// The name a voice file gets: the first words of the text, or what the entry
/// is when the text gives no name.
pub fn file_name(text: &str, is_note: bool) -> String {
    format!("{}.wav", stem(text, is_note))
}

/// The names an entry's voice file can have, the first that is free.
fn names(transcript: &Transcript) -> [String; 9] {
    let stem = stem(&transcript.text, transcript.is_note);
    std::array::from_fn(|n| match n {
        0 => format!("{stem}.wav"),
        n => format!("{stem} ({}).wav", n + 1),
    })
}

fn stem(text: &str, is_note: bool) -> String {
    let kind = if is_note { "Note" } else { "Dictation" };
    let safe: String = text
        .chars()
        .filter(|c| !is_invisible(*c))
        .map(|c| {
            let forbidden = c.is_control() || r#"<>:"/\|?*"#.contains(c);
            if forbidden {
                ' '
            } else {
                c
            }
        })
        .collect();

    let mut name = String::new();
    for word in safe.split_whitespace().take(NAME_WORDS) {
        let length = name.chars().count();
        if length == 0 {
            // A language without spaces is one long "word".
            name.extend(word.chars().take(NAME_CHARS));
        } else if length + 1 + word.chars().count() <= NAME_CHARS {
            name.push(' ');
            name.push_str(word);
        } else {
            break;
        }
    }
    let name = name.trim_matches(is_edge);
    if name.is_empty() {
        kind.to_string()
    } else if is_reserved(name) {
        format!("{kind} {name}")
    } else {
        name.to_string()
    }
}

/// Characters nobody sees that could make a name read as another: direction
/// marks and overrides, zero-width spaces. The joiners stay: Persian, Hindi
/// and emoji are written with them.
fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{061C}'
            | '\u{180E}'
            | '\u{200B}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{FEFF}'
    )
}

/// What a name neither starts nor ends with: spaces, dots (Windows drops
/// them) and the punctuation of a sentence.
fn is_edge(c: char) -> bool {
    c.is_whitespace()
        || ".,;!'-_~`".contains(c)
        || matches!(
            c,
            '\u{200C}' | '\u{200D}' | '\u{2010}'
                ..='\u{2027}'
                    | '\u{3001}'
                    | '\u{3002}'
                    | '\u{FF01}'
                    | '\u{FF0C}'
                    | '\u{FF1F}'
                    | '¿'
                    | '¡'
        )
}

/// The names Windows keeps for devices, alone or before a dot.
fn is_reserved(name: &str) -> bool {
    let base = name.split('.').next().unwrap_or_default().trim_end();
    let base = base.to_uppercase();
    if ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&base.as_str()) {
        return true;
    }
    let port = base
        .strip_prefix("COM")
        .or_else(|| base.strip_prefix("LPT"))
        .unwrap_or_default();
    let mut port = port.chars();
    matches!(
        (port.next(), port.next()),
        (Some('0'..='9' | '¹' | '²' | '³'), None)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: Duration = Duration::from_secs(24 * 60 * 60);

    struct Folder {
        root: tempfile::TempDir,
        dirs: DataDirs,
    }

    impl Folder {
        fn new() -> Self {
            let root = tempfile::tempdir().unwrap();
            let dirs = DataDirs {
                data_dir: root.path().join("data"),
                cache_dir: root.path().join("cache"),
            };
            fs::create_dir_all(dirs.clips()).unwrap();
            Self { root, dirs }
        }

        /// An entry with a recording of its own.
        fn entry(&self, id: &str, text: &str, is_note: bool) -> Transcript {
            let clip = self.dirs.clips().join(format!("{id}.wav"));
            fs::write(&clip, format!("RIFF {id}")).unwrap();
            let mut entry = Transcript::new_last_buffer(text, None, None, None).unwrap();
            entry.id = id.into();
            entry.is_note = is_note;
            entry.audio_path = Some(clip.to_string_lossy().into_owned());
            entry
        }

        /// A voice file last copied `age` ago.
        fn aged(&self, id: &str, age: Duration) -> PathBuf {
            let entry = self.entry(id, "words", false);
            make_at(&self.dirs, &entry, SystemTime::now() - age).unwrap()
        }
    }

    /// A clear that leaves no entry of the kind.
    fn clear_kind(dirs: &DataDirs, is_note: bool) {
        forget_kind(dirs, is_note, &[], SystemTime::now());
    }

    /// The clean-up when no entry has a recording left.
    fn sweep_all(dirs: &DataDirs) -> usize {
        sweep(dirs, Some(&[]))
    }

    /// A file held open by another app, so that it can't be deleted: really
    /// on Windows, where an open file is; elsewhere [`delete_file`] is told.
    struct HeldOpen {
        #[cfg(windows)]
        _file: fs::File,
    }

    impl HeldOpen {
        #[cfg(windows)]
        fn new(path: &Path) -> Self {
            use std::os::windows::fs::OpenOptionsExt;
            const FILE_SHARE_READ: u32 = 1;
            let mut open = fs::File::options();
            let _file = open
                .read(true)
                .share_mode(FILE_SHARE_READ)
                .open(path)
                .unwrap();
            Self { _file }
        }

        #[cfg(not(windows))]
        fn new(path: &Path) -> Self {
            HELD_OPEN.set(Some(path.to_path_buf()));
            Self {}
        }
    }

    #[cfg(not(windows))]
    impl Drop for HeldOpen {
        fn drop(&mut self) {
            HELD_OPEN.set(None);
        }
    }

    #[cfg(not(windows))]
    thread_local! {
        static HELD_OPEN: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
    }

    #[cfg(not(windows))]
    pub(super) fn is_held_open(path: &Path) -> bool {
        HELD_OPEN.with_borrow(|held| held.as_deref() == Some(path))
    }

    #[test]
    fn a_file_is_named_after_the_first_words() {
        for (text, name) in [
            (
                "Can you check the login flow? It broke.",
                "Can you check the login flow.wav",
            ),
            ("Hello.", "Hello.wav"),
            ("Don't stop, please...", "Don't stop, please.wav"),
            ("  Fix\r\n\tthis  now ", "Fix this now.wav"),
            (
                "and/or a:b \"quoted\" <tag> x|y*",
                "and or a b quoted tag.wav",
            ),
            (r"C:\Users\me", "C Users me.wav"),
            ("... ???", "Dictation.wav"),
            ("", "Dictation.wav"),
            // Never a device, whatever follows the dot.
            ("Con", "Dictation Con.wav"),
            ("nul.", "Dictation nul.wav"),
            ("aux.txt is broken", "Dictation aux.txt is broken.wav"),
            ("COM1", "Dictation COM1.wav"),
            ("lpt²", "Dictation lpt².wav"),
            ("COM10", "COM10.wav"),
            ("Console", "Console.wav"),
            ("Con artists", "Con artists.wav"),
            // Other alphabets are fine in a name.
            ("Проверь вход, пожалуйста", "Проверь вход, пожалуйста.wav"),
            ("ログインを確認して。", "ログインを確認して.wav"),
            ("¿Qué tal?", "Qué tal.wav"),
            // A name that would read backwards does not.
            ("invoice\u{202E}gpj.exe", "invoicegpj.exe.wav"),
            (
                "a\u{061C}b\u{180E}c\u{200E}d\u{200F}e\u{202A}f\u{2066}g\u{2069}h",
                "abcdefgh.wav",
            ),
        ] {
            assert_eq!(file_name(text, false), name, "{text:?}");
        }
        assert_eq!(file_name("?!", true), "Note.wav");
        assert_eq!(file_name("prn", true), "Note prn.wav");
    }

    #[test]
    fn a_long_name_ends_between_words_or_is_cut() {
        assert_eq!(
            file_name("internationalization considerations everywhere", false),
            "internationalization considerations.wav"
        );
        let one_word = "あ".repeat(300);
        assert_eq!(file_name(&one_word, false).chars().count(), 40 + 4);
        let emoji = "👩‍👩‍👧".repeat(50);
        assert!(file_name(&emoji, false).encode_utf16().count() < 100);
    }

    #[test]
    fn a_voice_file_is_the_recording_under_a_name_of_its_own() {
        let folder = Folder::new();
        let entry = folder.entry("a", "Check the login flow", false);
        let made = make(&folder.dirs, &entry).unwrap();
        assert_eq!(made.file_name().unwrap(), "Check the login flow.wav");
        assert!(made.starts_with(&folder.dirs.cache_dir));
        assert_eq!(fs::read(&made).unwrap(), b"RIFF a");

        // Another entry with the same words has a file of its own.
        let other = folder.entry("b", "Check the login flow", false);
        let second = make(&folder.dirs, &other).unwrap();
        assert_ne!(made, second);
        assert_eq!(second.file_name(), made.file_name());
        assert_eq!(fs::read(&made).unwrap(), b"RIFF a");
        assert_eq!(fs::read(&second).unwrap(), b"RIFF b");
    }

    #[test]
    fn a_second_copy_gives_the_same_file_made_new() {
        let folder = Folder::new();
        let old = folder.aged("a", DAY * 30);
        let again = make(&folder.dirs, &folder.entry("a", "words", false)).unwrap();
        assert_eq!(again, old);
        let age = fs::metadata(&again).unwrap().modified().unwrap().elapsed();
        assert!(age.unwrap_or_default() < DAY);

        // An app saved over it: the next copy is the recording again.
        fs::write(&again, b"edited").unwrap();
        let fresh = make(&folder.dirs, &folder.entry("a", "words", false)).unwrap();
        assert_eq!(fs::read(fresh).unwrap(), b"RIFF a");
    }

    /// Something in the way that can't be replaced (here a folder; on Windows
    /// a changed file still open in an app): the copy takes the next name.
    #[test]
    fn a_name_that_is_taken_gets_a_number() {
        let folder = Folder::new();
        let entry = folder.entry("a", "words", false);
        let taken = make(&folder.dirs, &entry).unwrap();
        fs::remove_file(&taken).unwrap();
        fs::create_dir_all(taken.join("in the way")).unwrap();
        let made = make(&folder.dirs, &entry).unwrap();
        assert_eq!(made.file_name().unwrap(), "words (2).wav");
        assert_eq!(make(&folder.dirs, &entry).unwrap(), made);
    }

    #[test]
    fn a_missing_recording_leaves_nothing_behind() {
        let folder = Folder::new();
        let mut entry = folder.entry("a", "words", false);
        fs::remove_file(entry.audio_path.as_ref().unwrap()).unwrap();
        let error = make(&folder.dirs, &entry).unwrap_err();
        assert_eq!(error.code, "transcript_audio_missing");
        entry.audio_path = None;
        assert!(make(&folder.dirs, &entry).is_err());
        assert!(!root(&folder.dirs).exists());
    }

    #[test]
    fn deleting_reaches_one_entry_or_one_kind() {
        let folder = Folder::new();
        let dirs = &folder.dirs;
        let files = || {
            [("a", false), ("b", false), ("n", true)]
                .map(|(id, note)| make(dirs, &folder.entry(id, "words", note)).unwrap())
        };
        let left = |files: &[PathBuf; 3]| files.each_ref().map(|file| file.exists());

        let made = files();
        forget(dirs, "a");
        assert_eq!(left(&made), [false, true, true]);
        forget(dirs, "n");
        forget(dirs, "nobody");
        assert_eq!(left(&made), [false, true, false]);

        let made = files();
        clear_kind(dirs, false);
        assert_eq!(left(&made), [false, false, true]);

        let made = files();
        clear_kind(dirs, true);
        assert_eq!(left(&made), [true, true, false]);

        // An entry that stays keeps its file, and so does one copied after
        // the others were gone; a date still to come saves none.
        let made = files();
        forget_kind(dirs, false, &["b".into()], SystemTime::now());
        assert_eq!(left(&made), [false, true, true]);
        let made = files();
        let cleared = SystemTime::now() - DAY;
        date(&made[0], cleared - DAY);
        forget_kind(dirs, false, &[], cleared);
        assert_eq!(left(&made), [false, true, true]);
        date(&made[1], SystemTime::now() + DAY);
        forget_kind(dirs, false, &[], cleared);
        assert_eq!(left(&made), [false, false, true]);

        let made = files();
        forget_all_but(dirs, &["b".into()]);
        assert_eq!(left(&made), [false, true, false]);
        assert!(folder.root.path().join("data/clips/a.wav").exists());
    }

    /// The last 20 stay whatever their age; past those, a week.
    #[test]
    fn the_clean_up_keeps_the_newest_and_the_last_week() {
        let folder = Folder::new();
        let old: Vec<PathBuf> = (0..22_u32)
            .map(|n| folder.aged(&format!("old{n}"), DAY * (10 + n)))
            .collect();
        let exist = |files: &[PathBuf]| files.iter().filter(|file| file.exists()).count();
        sweep(&folder.dirs, None);
        assert_eq!(exist(&old), 20);
        assert!(!old[20].exists() && !old[21].exists(), "the oldest go");

        // 25 from this week: all stay, and push the old ones out.
        let new: Vec<PathBuf> = (0..25_u32)
            .map(|n| folder.aged(&format!("new{n}"), DAY * (n % 7)))
            .collect();
        sweep(&folder.dirs, None);
        assert_eq!((exist(&new), exist(&old)), (25, 0));
    }

    /// Without its recording a file has an hour from its copy, however few
    /// there are; not when what has a recording could not be read.
    #[test]
    fn the_clean_up_takes_what_has_no_recording_an_hour_after_the_copy() {
        let folder = Folder::new();
        let dirs = &folder.dirs;
        let minutes = |n: u64| Duration::from_secs(n * 60);
        let has = folder.aged("has", DAY * 400);
        let fresh = folder.aged("fresh", minutes(55));
        let late = folder.aged("late", minutes(65));
        let ahead = make_at(
            dirs,
            &folder.entry("ahead", "words", false),
            SystemTime::now() + DAY,
        )
        .unwrap();

        assert_eq!(sweep(dirs, None), 0);
        assert_eq!(sweep(dirs, Some(&["has".into()])), 2);
        assert!(has.exists() && fresh.exists());
        assert!(!late.exists() && !ahead.exists());
    }

    /// A copy is dated when it is made, not when the recording was: the
    /// clean-up goes by it.
    #[test]
    fn a_new_copy_is_dated_when_it_is_made() {
        let folder = Folder::new();
        let entry = folder.entry("a", "words", false);
        let then = SystemTime::UNIX_EPOCH + DAY * 9000;
        let dated = |path: &Path| fs::metadata(path).unwrap().modified().unwrap();
        let made = make_at(&folder.dirs, &entry, then).unwrap();
        assert_eq!(dated(&made), then);
        make_at(&folder.dirs, &entry, then + DAY).unwrap();
        assert_eq!(dated(&made), then + DAY);
    }

    /// A file another app holds open when its entry is deleted is marked, and
    /// goes at the first clean-up after the app let go, though it was just
    /// copied and (restored from a backup) has a recording.
    #[test]
    fn a_file_held_open_goes_once_it_is_let_go() {
        let folder = Folder::new();
        let dirs = &folder.dirs;
        let made = make(dirs, &folder.entry("a", "words", false)).unwrap();
        let has_recording = ["a".to_string()];

        let held = HeldOpen::new(&made);
        forget(dirs, "a");
        assert!(made.exists() && made.with_file_name(DELETED).exists());
        assert_eq!(sweep(dirs, Some(&has_recording)), 0);
        assert!(made.exists());
        drop(held);
        assert_eq!(sweep(dirs, Some(&has_recording)), 1);
        assert!(!made.parent().unwrap().exists());
    }

    /// The old words go with an edit; a file just copied, or held open, goes
    /// later, also when the entry has been copied under its new name since.
    #[test]
    fn an_edited_text_takes_the_file_with_the_old_words() {
        let folder = Folder::new();
        let dirs = &folder.dirs;
        let ids = ["a".to_string()];
        let edited = folder.entry("a", "better words", false);
        let is_old = |file: &Path| file_age(file) >= JUST_COPIED;
        let age_it = |file: &Path| date(file, SystemTime::now() - JUST_COPIED);

        let old = folder.aged("a", DAY);
        // The same first words: nothing to do.
        text_changed(dirs, &folder.entry("a", "words!", false));
        assert!(old.exists() && is_old(&old));
        text_changed(dirs, &edited);
        assert!(!old.parent().unwrap().exists());

        let fresh = folder.aged("a", Duration::ZERO);
        text_changed(dirs, &edited);
        sweep(dirs, Some(&ids));
        assert!(fresh.exists());
        age_it(&fresh);
        sweep(dirs, Some(&ids));
        assert!(!fresh.exists());

        let open = folder.aged("a", DAY);
        let held = HeldOpen::new(&open);
        text_changed(dirs, &edited);
        assert!(open.exists());
        drop(held);
        sweep(dirs, Some(&ids));
        assert!(!open.exists());

        let fresh = folder.aged("a", Duration::ZERO);
        text_changed(dirs, &edited);
        let renamed = make(dirs, &edited).unwrap();
        assert_eq!(renamed.file_name().unwrap(), "better words.wav");
        sweep(dirs, Some(&ids));
        assert!(fresh.exists() && renamed.exists());
        age_it(&fresh);
        sweep(dirs, Some(&ids));
        assert!(!fresh.exists() && renamed.exists());
    }

    /// The file among the other kind's goes; one just copied goes later.
    #[test]
    fn a_changed_kind_takes_the_file_among_the_other_kinds() {
        let folder = Folder::new();
        let dirs = &folder.dirs;
        let ids = ["a".to_string()];
        let other = folder.aged("b", DAY);

        let old = folder.aged("a", DAY);
        kind_changed(dirs, "a", false);
        assert!(!old.parent().unwrap().exists());

        let fresh = folder.aged("a", Duration::ZERO);
        kind_changed(dirs, "a", false);
        let note = make(dirs, &folder.entry("a", "words", true)).unwrap();
        assert_ne!(note, fresh);
        sweep(dirs, Some(&["a".to_string(), "b".to_string()]));
        assert!(fresh.exists() && note.exists());
        date(&fresh, SystemTime::now() - JUST_COPIED);
        sweep(dirs, Some(&["a".to_string(), "b".to_string()]));
        assert!(!fresh.exists() && note.exists() && other.exists());

        // Nothing was copied.
        kind_changed(dirs, "c", true);
        sweep(dirs, Some(&ids));
        assert!(note.exists());
    }

    fn file_age(file: &Path) -> Duration {
        let made = fs::metadata(file).unwrap().modified().unwrap();
        made.elapsed().unwrap_or_default()
    }

    #[test]
    fn the_clean_up_takes_leftovers_and_what_was_marked_as_deleted() {
        let folder = Folder::new();
        let dirs = &folder.dirs;
        let kept = make(dirs, &folder.entry("a", "words", false)).unwrap();
        let marked = make(dirs, &folder.entry("b", "words", false)).unwrap();
        fs::write(marked.with_file_name(DELETED), b"").unwrap();
        let half = kind_folder(dirs, true).join(key("c"));
        fs::create_dir_all(&half).unwrap();
        fs::write(half.join(PARTIAL), b"RI").unwrap();

        assert_eq!(sweep(dirs, None), 2);
        assert!(kept.exists() && !marked.exists() && !half.exists());
    }

    /// Makes `link` a link to the folder `target`: on Windows a junction,
    /// which needs no rights (and is what a moved Documents folder can be).
    fn link_folder(link: &Path, target: &Path) {
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).unwrap();
        #[cfg(windows)]
        {
            // In Windows' own separators: a "/" is a switch to mklink.
            let own = |path: &Path| path.components().collect::<PathBuf>();
            let made = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .args([own(link), own(target)])
                .output()
                .unwrap();
            assert!(made.status.success(), "{made:?}");
            assert!(link.is_dir() && !is_own_folder(link));
        }
    }

    fn put(path: PathBuf) -> PathBuf {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"mine").unwrap();
        path
    }

    /// Every way voice files are deleted, for entry "a" and all others.
    fn delete_everything(dirs: &DataDirs) {
        forget(dirs, "a");
        clear_kind(dirs, false);
        clear_kind(dirs, true);
        forget_all_but(dirs, &[]);
        sweep_all(dirs);
    }

    /// With a link where one of Scribe's folders should be, nothing behind
    /// it is deleted or written, even when it is laid out as Scribe's own.
    #[test]
    fn a_link_is_never_followed() {
        let key = key("a");
        for (at, under) in [
            (String::new(), format!("dictations/{key}")),
            ("dictations".into(), key.clone()),
            (format!("dictations/{key}"), String::new()),
        ] {
            let folder = Folder::new();
            let documents = folder.root.path().join("Documents");
            let mine = [
                put(documents.join(&under).join("words.wav")),
                put(documents.join(&under).join(DELETED)),
                put(documents.join("Taxes").join("2026.pdf")),
            ];
            // (Joining "" would end the path in a separator.)
            let link = match at.as_str() {
                "" => root(&folder.dirs),
                at => root(&folder.dirs).join(at),
            };
            link_folder(&link, &documents);

            delete_everything(&folder.dirs);
            assert!(make(&folder.dirs, &folder.entry("a", "words", false)).is_err());
            for file in &mine {
                assert_eq!(fs::read(file).unwrap(), b"mine", "{at:?} {file:?}");
            }
            let left = fs::read_dir(documents.join(&under)).unwrap().count();
            assert_eq!(left, if under.is_empty() { 3 } else { 2 }, "{at:?}");
        }
    }

    /// A file that is a link is neither deleted, dated nor handed out.
    #[cfg(unix)]
    #[test]
    fn a_linked_file_is_left_alone() {
        let folder = Folder::new();
        let entry = folder.entry("a", "words", false);
        let mine = folder.root.path().join("mine.wav");
        fs::copy(entry.audio_path.as_ref().unwrap(), &mine).unwrap();
        let link = kind_folder(&folder.dirs, false)
            .join(key("a"))
            .join("words.wav");
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&mine, &link).unwrap();

        delete_everything(&folder.dirs);
        assert!(link.is_symlink() && mine.exists());
        let made = make(&folder.dirs, &entry).unwrap();
        assert!(!made.is_symlink() && mine.exists());
    }

    /// What Scribe did not put there stays: a folder of another name, and
    /// other files in an entry's own folder.
    #[test]
    fn what_scribe_did_not_make_stays() {
        let folder = Folder::new();
        let dirs = &folder.dirs;
        let made = make(dirs, &folder.entry("a", "words", false)).unwrap();
        let dictations = kind_folder(dirs, false);
        let mine = [
            put(dictations.join("Taxes").join("2026.pdf")),
            put(dictations.join("Taxes").join("song.wav")),
            put(dictations.join(key("b").to_uppercase()).join("song.wav")),
            put(made.with_file_name("2026.pdf")),
            put(made.with_file_name("Taxes").join("2025.pdf")),
        ];
        delete_everything(dirs);
        assert!(!made.exists());
        for file in &mine {
            assert!(file.exists(), "{file:?}");
        }
    }

    fn left_in(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(folder)
            .into_iter()
            .flatten()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    /// Saved beside the copy, as an audio editor does: it stays through the
    /// clean-up and every delete, and keeps no copy of Scribe's with it.
    #[test]
    fn a_recording_the_user_saved_beside_a_copy_stays() {
        let folder = Folder::new();
        let dirs = &folder.dirs;
        let made = folder.aged("a", DAY);
        let mine = put(made.with_file_name("My mixed take.wav"));
        date(&mine, SystemTime::now() - DAY * 2);

        sweep(dirs, Some(&["a".into()]));
        assert!(mine.exists() && made.exists());
        delete_everything(dirs);
        assert_eq!(left_in(made.parent().unwrap()), ["My mixed take.wav"]);
    }

    /// A copy the user renamed is theirs, also when a later copy or another
    /// file of theirs would have its name.
    #[test]
    fn a_renamed_copy_is_the_users() {
        let folder = Folder::new();
        let dirs = &folder.dirs;
        let entry = folder.entry("a", "words", false);
        let made = make(dirs, &entry).unwrap();
        let mine = made.with_file_name("better words.wav");
        fs::rename(&made, &mine).unwrap();

        // The next copy would be named as theirs is: it takes another name.
        let edited = folder.entry("a", "better words", false);
        let next = make(dirs, &edited).unwrap();
        assert_eq!(next.file_name().unwrap(), "better words (2).wav");
        // The first name is nobody's by now, so a file with it is theirs too.
        put(made.clone());
        delete_everything(dirs);
        assert_eq!(
            left_in(made.parent().unwrap()),
            ["better words.wav", "words.wav"]
        );

        // Only upper and lower case changed: on Windows that is one name.
        let made = make(dirs, &folder.entry("b", "words", false)).unwrap();
        let same = made.with_file_name("Words.wav");
        fs::rename(&made, &same).unwrap();
        forget(dirs, "b");
        assert!(!same.exists());
    }

    /// Edited and saved under the name Scribe gave it, the copy goes with its
    /// entry: it may be no more than an app rewriting what it opened.
    #[test]
    fn an_edited_copy_under_its_own_name_goes_with_the_entry() {
        let folder = Folder::new();
        let made = make(&folder.dirs, &folder.entry("a", "words", false)).unwrap();
        fs::write(&made, b"edited").unwrap();
        sweep_all(&folder.dirs);
        assert!(made.exists(), "just saved");
        forget(&folder.dirs, "a");
        assert!(!made.parent().unwrap().exists());
    }

    #[test]
    fn two_copies_of_an_entry_go_and_leave_the_users_file() {
        let folder = Folder::new();
        let dirs = &folder.dirs;
        let first = make(dirs, &folder.entry("a", "words", false)).unwrap();
        let second = make(dirs, &folder.entry("a", "better words", false)).unwrap();
        assert!(first.exists() && second.exists());
        put(first.with_file_name("mine.wav"));
        forget(dirs, "a");
        assert_eq!(left_in(first.parent().unwrap()), ["mine.wav"]);
    }

    /// A crash between the record and the file, and between the file's end
    /// and its record's.
    #[test]
    fn a_record_without_a_file_goes() {
        let folder = Folder::new();
        let dirs = &folder.dirs;
        let made = make(dirs, &folder.entry("a", "words", false)).unwrap();
        fs::rename(&made, made.with_file_name(PARTIAL)).unwrap();
        assert_eq!(left_in(made.parent().unwrap()).len(), 2);
        sweep(dirs, Some(&["a".into()]));
        assert!(!made.parent().unwrap().exists());
    }

    /// Without a record that can be read no file is surely Scribe's: none is
    /// deleted or written over.
    #[test]
    fn a_file_without_a_readable_record_stays() {
        let folder = Folder::new();
        let dirs = &folder.dirs;
        let entry = folder.entry("a", "words", false);
        for unreadable in [false, true] {
            let made = put(kind_folder(dirs, false).join(key("a")).join("words.wav"));
            if unreadable {
                fs::create_dir(record_of(&made).unwrap()).unwrap();
            }
            delete_everything(dirs);
            assert_eq!(fs::read(&made).unwrap(), b"mine");
            let next = make(dirs, &entry).unwrap();
            assert_eq!(next.file_name().unwrap(), "words (2).wav");
            forget(dirs, "a");
            assert!(made.exists() && !next.exists());
        }
    }

    /// Restored from a backup after a delete that could not finish: a new
    /// copy is not taken away by the old mark.
    #[test]
    fn a_new_copy_clears_an_old_mark() {
        let folder = Folder::new();
        let dirs = &folder.dirs;
        let entry = folder.entry("a", "words", false);
        let made = make(dirs, &entry).unwrap();
        fs::write(made.with_file_name(DELETED), b"").unwrap();
        let again = make(dirs, &entry).unwrap();
        sweep(dirs, None);
        assert!(again.exists());
    }
}
