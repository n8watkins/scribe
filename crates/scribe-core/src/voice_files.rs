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
//!   [`forget_dictations`], [`forget_notes`], [`forget_all_but`]). One that
//!   another app holds open is marked, and goes at the next [`sweep`].
//! - **Retention deletes the recording on its own** (a dictation ends, or
//!   Scribe starts): the voice file stays, since an app may still be about
//!   to read it. [`sweep`] keeps the last [`KEEP_NEWEST`] and everything
//!   younger than [`KEEP_FOR`], at startup and before each new copy.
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

static LOCK: Mutex<()> = Mutex::new(());

fn lock() -> MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Copies `transcript`'s recording to its voice file and returns that file's
/// path. A second copy of the same recording gives the same file, as fresh as
/// the first time.
pub fn make(dirs: &DataDirs, transcript: &Transcript) -> Result<PathBuf, CommandError> {
    let recording = transcript
        .audio_path
        .as_deref()
        .map(Path::new)
        .filter(|path| path.is_file())
        .ok_or_else(transcript_audio_missing)?;

    let _lock = lock();
    // Before the copy, so the clean-up can never take the new file.
    sweep_at(dirs, SystemTime::now());

    let folder = kind_folder(dirs, transcript.is_note).join(key(&transcript.id));
    fs::create_dir_all(&folder).map_err(copy_failed)?;
    // An entry deleted once and restored from a backup is wanted again.
    let _ = fs::remove_file(folder.join(DELETED));

    let stem = stem(&transcript.text, transcript.is_note);
    let names = |n: usize| match n {
        1 => folder.join(format!("{stem}.wav")),
        n => folder.join(format!("{stem} ({n}).wav")),
    };
    if let Some(same) = (1..10)
        .map(names)
        .find(|path| files_identical(recording, path))
    {
        touch(&same);
        return Ok(same);
    }

    let partial = folder.join(PARTIAL);
    fs::copy(recording, &partial).map_err(|error| {
        let _ = fs::remove_file(&partial);
        copy_failed(error)
    })?;
    touch(&partial);
    // Another name when a file that is no longer the recording (an app saved
    // over it) can't be replaced, because it is still open.
    let mut refused = None;
    for path in (1..10).map(names) {
        match fs::rename(&partial, &path) {
            Ok(()) => return Ok(path),
            Err(error) => refused = Some(error),
        }
    }
    let _ = fs::remove_file(&partial);
    Err(copy_failed(refused.unwrap_or_else(|| {
        io::Error::from(io::ErrorKind::AlreadyExists)
    })))
}

/// Deletes the voice files of one entry.
pub fn forget(dirs: &DataDirs, transcript_id: &str) {
    let _lock = lock();
    let key = key(transcript_id);
    for is_note in [false, true] {
        remove_entry(&kind_folder(dirs, is_note).join(&key));
    }
}

/// Deletes the voice files of every dictation ("Clear history").
pub fn forget_dictations(dirs: &DataDirs) {
    forget_kind(dirs, false);
}

/// Deletes the voice files of every note ("Clear notes").
pub fn forget_notes(dirs: &DataDirs) {
    forget_kind(dirs, true);
}

fn forget_kind(dirs: &DataDirs, is_note: bool) {
    let _lock = lock();
    for folder in entries(&kind_folder(dirs, is_note)) {
        remove_entry(&folder);
    }
}

/// Deletes the voice files of every entry but these: for a "Keep" window the
/// user made shorter, which deletes the recordings past it.
pub fn forget_all_but(dirs: &DataDirs, transcript_ids: &[String]) {
    let kept: HashSet<String> = transcript_ids.iter().map(|id| key(id)).collect();
    let _lock = lock();
    for folder in all_entries(dirs) {
        let name = folder.file_name().unwrap_or_default().to_string_lossy();
        if !kept.contains(name.as_ref()) {
            remove_entry(&folder);
        }
    }
}

/// The clean-up at startup: old voice files, those marked as deleted, and
/// what a crash left half-copied. Returns how many entries' files it removed.
pub fn sweep(dirs: &DataDirs) -> usize {
    let _lock = lock();
    sweep_at(dirs, SystemTime::now())
}

/// [`sweep`] as if it were `now`. Needs the lock.
fn sweep_at(dirs: &DataDirs, now: SystemTime) -> usize {
    let mut removed = 0;
    let mut kept = Vec::new();
    for folder in all_entries(dirs) {
        match newest_file(&folder).filter(|_| !folder.join(DELETED).exists()) {
            Some(made) => kept.push((made, folder)),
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

fn entries(folder: &Path) -> Vec<PathBuf> {
    let Ok(found) = fs::read_dir(folder) else {
        return Vec::new();
    };
    found
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect()
}

fn all_entries(dirs: &DataDirs) -> Vec<PathBuf> {
    [false, true]
        .into_iter()
        .flat_map(|is_note| entries(&kind_folder(dirs, is_note)))
        .collect()
}

/// When the newest finished voice file in an entry's folder was made.
fn newest_file(folder: &Path) -> Option<SystemTime> {
    fs::read_dir(folder)
        .ok()?
        .flatten()
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "wav"))
        .filter_map(|entry| entry.metadata().ok()?.modified().ok())
        .max()
}

/// Removes an entry's folder, or marks it when a file in it is still open in
/// another app. Returns whether it is gone.
fn remove_entry(folder: &Path) -> bool {
    match fs::remove_dir_all(folder) {
        Ok(()) => true,
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(error) => {
            // The kind only: nothing that could name the file.
            log::warn!(
                "A copied recording could not be deleted yet ({:?}); Scribe tries again later",
                error.kind()
            );
            let _ = fs::write(folder.join(DELETED), b"");
            false
        }
    }
}

/// Dates a file now: a copy keeps the recording's own time on Windows, and
/// the clean-up goes by when it was last put on the clipboard. Best effort.
fn touch(path: &Path) {
    let _ = fs::File::options()
        .write(true)
        .open(path)
        .and_then(|file| file.set_modified(SystemTime::now()));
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
            let path = make(&self.dirs, &self.entry(id, "words", false)).unwrap();
            let file = fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(SystemTime::now() - age).unwrap();
            path
        }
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
        forget_dictations(dirs);
        assert_eq!(left(&made), [false, false, true]);

        let made = files();
        forget_notes(dirs);
        assert_eq!(left(&made), [true, true, false]);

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
        // Making them already cleaned up: nothing is over 20 until the end.
        let exist = |files: &[PathBuf]| files.iter().filter(|file| file.exists()).count();
        sweep(&folder.dirs);
        assert_eq!(exist(&old), 20);
        assert!(!old[20].exists() && !old[21].exists(), "the oldest go");

        // 25 from this week: all stay, and push the old ones out.
        let new: Vec<PathBuf> = (0..25_u32)
            .map(|n| folder.aged(&format!("new{n}"), DAY * (n % 7)))
            .collect();
        sweep(&folder.dirs);
        assert_eq!((exist(&new), exist(&old)), (25, 0));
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

        assert_eq!(sweep(dirs), 2);
        assert!(kept.exists() && !marked.exists() && !half.exists());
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
        sweep(dirs);
        assert!(again.exists());
    }
}
