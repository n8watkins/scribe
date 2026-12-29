//! Replacements live in one plain text file, `replacements.txt` in Scribe's
//! data folder: one `heard -> written` per line, `#` comments and blank lines
//! ignored. The file is the source of truth; the app reads it, appends to it
//! and removes single lines from it, and picks up the user's own edits.
//!
//! Concurrency: every app write re-reads the file under a lock, changes only
//! its own lines, and replaces the file atomically (write a temp file, then
//! rename over the original), so a reader never sees half a file and a user's
//! saved edit is never mixed into a partial write. If the user's editor saves
//! an older copy after an app write, the editor's copy wins, as with any file
//! two programs edit. A background watcher reloads after any change.
//!
//! Reading: only a file that is not there counts as an empty list. One that
//! cannot be read (another program holds it, no permission, not text) keeps
//! the last list read in use, and [`ReplacementStore::add`],
//! [`ReplacementStore::put`] and [`ReplacementStore::remove`] refuse rather
//! than write over it. A file an
//! editor saved as UTF-16 or in the system's ANSI code page is read too
//! ([`decode`]); the first app write turns it into UTF-8 and keeps the file
//! as it was beside it ([`ORIGINAL_NAME`]).
//!
//! Format guide for people: docs/REPLACEMENTS.md.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use serde::Serialize;

use crate::text_replace::TextReplacement;

pub const FILE_NAME: &str = "replacements.txt";

/// The user's file as it was before Scribe first wrote it as UTF-8.
pub const ORIGINAL_NAME: &str = "replacements-before-utf8.txt";

const HEADER: &str = "# Scribe replacements: one \"heard -> written\" per line.\n\
# Matching ignores case and only matches whole words; longer phrases are applied first.\n\
# Lines starting with # are comments. Format guide: Words > Replacements > Format.\n";

/// How often the watcher checks the file for outside edits.
const WATCH_INTERVAL: Duration = Duration::from_secs(2);

/// Sent with the new contents when replacements.txt changes outside Scribe.
pub const REPLACEMENTS_CHANGED_EVENT: &str = "scribe:replacements-changed";

/// The error code of a replacements.txt that could not be read
/// ([`ReplacementStore::problem`]).
pub const READ_FAILED: &str = "replacements_read_failed";

/// What the file holds right now.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplacementsInfo {
    pub path: String,
    pub rows: Vec<TextReplacement>,
    /// 1-based numbers of lines that aren't comments, blank or `heard -> written`.
    pub skipped_lines: Vec<usize>,
}

/// What an append did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddReport {
    pub added: usize,
    pub duplicates: usize,
    pub info: ReplacementsInfo,
}

/// One parsed line: a replacement, a line to ignore, or a line that can't be read.
#[derive(Debug, PartialEq, Eq)]
enum Line {
    Entry(TextReplacement),
    Ignore,
    Invalid,
}

const ARROWS: [&str; 3] = ["->", "=>", "\u{2192}"];

fn strip_quotes(text: &str) -> &str {
    text.trim()
        .trim_matches(|c| {
            matches!(
                c,
                '"' | '\'' | '\u{201c}' | '\u{201d}' | '\u{2018}' | '\u{2019}' | '`'
            )
        })
        .trim()
}

fn parse_line(raw: &str) -> Line {
    let line = raw.trim();
    if line.is_empty() || line.starts_with('#') {
        return Line::Ignore;
    }
    let found = ARROWS
        .iter()
        .filter_map(|arrow| line.find(arrow).map(|index| (index, arrow.len())))
        .min_by_key(|(index, _)| *index);
    let Some((index, len)) = found else {
        return Line::Invalid;
    };
    let from = strip_quotes(&line[..index]);
    let to = strip_quotes(&line[index + len..]);
    if from.is_empty() || to.is_empty() {
        return Line::Invalid;
    }
    Line::Entry(TextReplacement {
        from: from.to_string(),
        to: to.to_string(),
    })
}

/// The replacements in `text`, in file order, and the numbers of lines that
/// couldn't be read.
pub fn parse(text: &str) -> (Vec<TextReplacement>, Vec<usize>) {
    let mut rows = Vec::new();
    let mut skipped = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        match parse_line(raw) {
            Line::Entry(row) => rows.push(row),
            Line::Ignore => {}
            Line::Invalid => skipped.push(index + 1),
        }
    }
    (rows, skipped)
}

pub(crate) fn format_row(row: &TextReplacement) -> String {
    format!("{} -> {}", row.from.trim(), row.to.trim())
}

/// A new file: the header, then one line per replacement.
pub fn format_file(rows: &[TextReplacement]) -> String {
    let mut text = String::from(HEADER);
    text.push('\n');
    for row in rows
        .iter()
        .filter(|row| !row.from.trim().is_empty() && !row.to.trim().is_empty())
    {
        text.push_str(&format_row(row));
        text.push('\n');
    }
    text
}

/// What two heard phrases are compared by: trimmed, in any case.
pub(crate) fn heard_key(heard: &str) -> String {
    heard.trim().to_lowercase()
}

fn same_heard(a: &TextReplacement, b: &TextReplacement) -> bool {
    heard_key(&a.from) == heard_key(&b.from)
}

/// Whether `row`, written as a line, is read as this same row. A line break,
/// an arrow in the heard phrase, a `#` before it or quotes around either text
/// would make it another rule, or two.
pub(crate) fn reads_back(row: &TextReplacement) -> bool {
    let (rows, skipped) = parse(&format_row(row));
    skipped.is_empty() && rows.as_slice() == std::slice::from_ref(row)
}

/// `text` with `row` in the place of the first line with its heard phrase, or
/// at the end when no line has it. Every other line is kept as it is.
fn put_row(text: &str, row: &TextReplacement) -> String {
    let mut placed = false;
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        match parse_line(line) {
            Line::Entry(entry) if !placed && same_heard(&entry, row) => {
                placed = true;
                out.push_str(&format_row(row));
                out.push_str(&line[line.trim_end_matches(['\r', '\n']).len()..]);
            }
            _ => out.push_str(line),
        }
    }
    if placed {
        out
    } else {
        append_rows(text, std::slice::from_ref(row)).0
    }
}

/// `rows` as [`ReplacementStore::put`] leaves them.
pub(crate) fn with_row(rows: &[TextReplacement], row: &TextReplacement) -> Vec<TextReplacement> {
    let mut rows = rows.to_vec();
    match rows.iter_mut().find(|have| same_heard(have, row)) {
        Some(have) => *have = row.clone(),
        None => rows.push(row.clone()),
    }
    rows
}

/// `text` with `rows` appended, skipping any whose heard phrase is already
/// there. Comments and the user's own lines are kept as they are.
pub fn append_rows(text: &str, rows: &[TextReplacement]) -> (String, usize, usize) {
    let (mut existing, _) = parse(text);
    let mut out = text.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    let (mut added, mut duplicates) = (0, 0);
    for row in rows {
        if row.from.trim().is_empty() || row.to.trim().is_empty() {
            continue;
        }
        if existing.iter().any(|have| same_heard(have, row)) {
            duplicates += 1;
            continue;
        }
        out.push_str(&format_row(row));
        out.push('\n');
        existing.push(row.clone());
        added += 1;
    }
    (out, added, duplicates)
}

/// `text` without the first line that holds `row`, or None when no line does.
pub fn remove_row(text: &str, row: &TextReplacement) -> Option<String> {
    let mut removed = false;
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        if !removed {
            if let Line::Entry(entry) = parse_line(line) {
                if same_heard(&entry, row) && entry.to.trim() == row.to.trim() {
                    removed = true;
                    continue;
                }
            }
        }
        out.push_str(line);
    }
    removed.then_some(out)
}

/// Replaces `path` with `text` atomically: a temp file next to it, flushed,
/// then renamed over it.
pub fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    let temp = path.with_extension("txt.tmp");
    {
        let mut file = fs::File::create(&temp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
    }
    fs::rename(&temp, path)
}

fn stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let meta = fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// The file's text, read.
#[derive(Debug, Default, PartialEq, Eq)]
struct FileText {
    text: String,
    /// The bytes, when they were not UTF-8: kept beside the file before the
    /// first write ([`ORIGINAL_NAME`]).
    original: Option<Vec<u8>>,
}

/// The text of a file saved by any of the usual editors: UTF-8 (a byte order
/// mark dropped), UTF-16 with its byte order mark (Notepad's "Unicode"), or
/// the system's ANSI code page. An error for a file that is not text.
fn decode(bytes: Vec<u8>) -> std::io::Result<FileText> {
    let utf16 = |unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| unit(*pair))
            .collect();
        String::from_utf16(&units).ok()
    };
    let (text, utf8) = match bytes.as_slice() {
        [0xff, 0xfe, ..] => (utf16(u16::from_le_bytes), false),
        [0xfe, 0xff, ..] => (utf16(u16::from_be_bytes), false),
        _ => match std::str::from_utf8(&bytes) {
            Ok(text) => (
                Some(text.strip_prefix('\u{feff}').unwrap_or(text).to_string()),
                true,
            ),
            Err(_) => (Some(ansi_text(&bytes)), false),
        },
    };
    let text = text.filter(|text| !text.contains('\0')).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "the file does not hold plain text",
        )
    })?;
    Ok(FileText {
        text,
        original: (!utf8).then_some(bytes),
    })
}

/// `bytes` in the system's ANSI code page, which is what an editor's "ANSI"
/// means on this computer.
#[cfg(windows)]
fn ansi_text(bytes: &[u8]) -> String {
    use windows::Win32::Globalization::{MultiByteToWideChar, CP_ACP, MB_ERR_INVALID_CHARS};
    // SAFETY: both slices are valid for the call and carry their lengths;
    // the first call only asks for the size.
    let units = unsafe {
        let size = MultiByteToWideChar(CP_ACP, MB_ERR_INVALID_CHARS, bytes, None);
        let mut units = vec![0_u16; usize::try_from(size).unwrap_or(0)];
        let written = MultiByteToWideChar(CP_ACP, MB_ERR_INVALID_CHARS, bytes, Some(&mut units));
        units.truncate(usize::try_from(written).unwrap_or(0));
        units
    };
    match String::from_utf16(&units) {
        Ok(text) if !text.is_empty() => text,
        // The code page is UTF-8 (a Windows setting) or has no such bytes.
        _ => windows_1252_text(bytes),
    }
}

#[cfg(not(windows))]
fn ansi_text(bytes: &[u8]) -> String {
    windows_1252_text(bytes)
}

/// `bytes` as Windows-1252, the ANSI code page of Western Windows. Every
/// byte has a character, so nothing is lost.
fn windows_1252_text(bytes: &[u8]) -> String {
    /// 0x80 to 0x9f, where it differs from Latin-1; the five bytes it leaves
    /// out read as the control characters they are in Latin-1.
    const HIGH: [char; 32] = [
        '\u{20ac}', '\u{81}', '\u{201a}', '\u{192}', '\u{201e}', '\u{2026}', '\u{2020}',
        '\u{2021}', '\u{2c6}', '\u{2030}', '\u{160}', '\u{2039}', '\u{152}', '\u{8d}', '\u{17d}',
        '\u{8f}', '\u{90}', '\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}', '\u{2022}', '\u{2013}',
        '\u{2014}', '\u{2dc}', '\u{2122}', '\u{161}', '\u{203a}', '\u{153}', '\u{9d}', '\u{17e}',
        '\u{178}',
    ];
    bytes
        .iter()
        .map(|&byte| match byte {
            0x80..=0x9f => HIGH[usize::from(byte - 0x80)],
            _ => char::from(byte),
        })
        .collect()
}

struct Loaded {
    info: ReplacementsInfo,
    /// The file `info` was read from; `None` when there was none, or the
    /// last read failed.
    stamp: Option<(SystemTime, u64)>,
    /// Why the last read failed: `info` is then the last list that was read.
    problem: Option<String>,
}

/// The loaded file, reloaded when it changes on disk.
pub struct ReplacementStore {
    path: PathBuf,
    loaded: Mutex<Loaded>,
}

impl ReplacementStore {
    /// Opens `path`, creating it from `legacy` (the list Scribe kept in its
    /// settings before) the first time, with a JSON backup of that list next
    /// to it.
    pub fn open(path: PathBuf, legacy: &[TextReplacement]) -> Self {
        // Only when it is surely not there: a file that cannot be looked at
        // is never replaced by a new one.
        if matches!(path.try_exists(), Ok(false)) {
            if let Some(dir) = path.parent() {
                let _ = fs::create_dir_all(dir);
            }
            if !legacy.is_empty() {
                let backup = path.with_file_name("replacements-backup-from-settings.json");
                if let Ok(json) = serde_json::to_string_pretty(legacy) {
                    let _ = fs::write(backup, json);
                }
            }
            match write_atomic(&path, &format_file(legacy)) {
                Ok(()) => log::info!(
                    "Created {} with {} replacements from settings",
                    path.display(),
                    legacy.len()
                ),
                Err(error) => log::warn!("Could not create {}: {}", path.display(), error),
            }
        }
        let store = Self {
            path,
            loaded: Mutex::new(Loaded {
                info: ReplacementsInfo::default(),
                stamp: None,
                problem: None,
            }),
        };
        store.reload();
        store
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Loaded> {
        self.loaded
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The file's text; empty only when there is no file.
    fn read(&self) -> std::io::Result<FileText> {
        match fs::read(&self.path) {
            Ok(bytes) => decode(bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(FileText::default()),
            Err(error) => Err(error),
        }
    }

    /// [`Self::read`] before a write: a file that cannot be read is not
    /// written over.
    fn read_to_change(&self) -> std::io::Result<FileText> {
        self.read().map_err(|error| {
            std::io::Error::new(
                error.kind(),
                format!("It could not be read first, so nothing was changed: {error}."),
            )
        })
    }

    /// Writes `next` over the file read as `read`, which is kept beside it
    /// first when it was not UTF-8.
    fn write(&self, read: &FileText, next: &str) -> std::io::Result<()> {
        if let Some(bytes) = &read.original {
            fs::write(self.path.with_file_name(ORIGINAL_NAME), bytes)?;
            log::info!("replacements.txt was not UTF-8; kept it as {ORIGINAL_NAME}");
        }
        write_atomic(&self.path, next)
    }

    fn info_for(&self, text: &str) -> ReplacementsInfo {
        let (rows, skipped_lines) = parse(text);
        ReplacementsInfo {
            path: self.path.to_string_lossy().into_owned(),
            rows,
            skipped_lines,
        }
    }

    /// Reads the file again; returns true when it changed since the last read.
    /// A file that cannot be read changes nothing: the last list stays in
    /// use, and the next call tries again.
    pub fn reload(&self) -> bool {
        let now = stamp(&self.path);
        let mut loaded = self.lock();
        if loaded.stamp.is_some() && loaded.stamp == now {
            return false;
        }
        let read = match self.read() {
            Ok(read) => read,
            Err(error) => {
                let problem = error.to_string();
                if loaded.problem.as_deref() != Some(&problem) {
                    log::warn!(
                        "replacements.txt could not be read ({problem}); keeping the {} replacements read before",
                        loaded.info.rows.len()
                    );
                }
                loaded.problem = Some(problem);
                loaded.stamp = None;
                return false;
            }
        };
        let info = self.info_for(&read.text);
        let changed = loaded.stamp != now || loaded.info != info || loaded.problem.is_some();
        *loaded = Loaded {
            info,
            stamp: now,
            problem: None,
        };
        changed
    }

    /// The current replacements, after picking up any outside edit.
    pub fn current(&self) -> ReplacementsInfo {
        self.reload();
        self.lock().info.clone()
    }

    /// Appends rows whose heard phrase isn't in the file yet.
    pub fn add(&self, rows: &[TextReplacement]) -> std::io::Result<AddReport> {
        let mut loaded = self.lock();
        let read = self.read_to_change()?;
        let (next, added, duplicates) = append_rows(&read.text, rows);
        if added > 0 {
            self.write(&read, &next)?;
        }
        *loaded = Loaded {
            info: self.info_for(&next),
            stamp: stamp(&self.path),
            problem: None,
        };
        Ok(AddReport {
            added,
            duplicates,
            info: loaded.info.clone(),
        })
    }

    /// Makes `row` the rule for its heard phrase, in one write: it takes the
    /// place of the one there is, or is added. A row that would not read back
    /// as it is changes nothing.
    pub fn put(&self, row: &TextReplacement) -> std::io::Result<ReplacementsInfo> {
        if !reads_back(row) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "This can't be written as one line of the file.",
            ));
        }
        let mut loaded = self.lock();
        let read = self.read_to_change()?;
        let next = put_row(&read.text, row);
        if next != read.text {
            self.write(&read, &next)?;
        }
        *loaded = Loaded {
            info: self.info_for(&next),
            stamp: stamp(&self.path),
            problem: None,
        };
        Ok(loaded.info.clone())
    }

    /// Removes the first line holding `row`.
    pub fn remove(&self, row: &TextReplacement) -> std::io::Result<ReplacementsInfo> {
        let mut loaded = self.lock();
        let read = self.read_to_change()?;
        if let Some(next) = remove_row(&read.text, row) {
            self.write(&read, &next)?;
            *loaded = Loaded {
                info: self.info_for(&next),
                stamp: stamp(&self.path),
                problem: None,
            };
        }
        Ok(loaded.info.clone())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Why replacements.txt could not be read just now, for the page to say;
    /// `None` when it was. [`Self::current`] is then the last list read.
    pub fn problem(&self) -> Option<crate::error::CommandError> {
        self.lock().problem.as_ref().map(|problem| {
            crate::error::CommandError::new(
                READ_FAILED,
                format!(
                    "Could not read replacements.txt: {problem}. Scribe keeps using the replacements it read before. Close other programs that have the file open, or save it again as UTF-8 text."
                ),
            )
        })
    }

    /// Checks the file every couple of seconds and calls `on_change` with the
    /// new contents after an outside edit.
    pub fn watch(self: &Arc<Self>, on_change: impl Fn(&ReplacementsInfo) + Send + 'static) {
        let store = Arc::clone(self);
        let _ = std::thread::Builder::new()
            .name("replacements-watch".to_string())
            .spawn(move || loop {
                std::thread::sleep(WATCH_INTERVAL);
                if store.reload() {
                    on_change(&store.lock().info);
                }
            });
    }
}

/// The shared store, as the `Core` holds it.
pub type Replacements = Arc<ReplacementStore>;

/// Lets GitHub backup pick up a changed replacements.txt.
pub fn notify_backup(core: &crate::core::Core) {
    core.note_sync().notify();
}

/// Opens replacements.txt in the default text editor (the
/// `open_replacements_file` command).
pub fn open_replacements_file(core: &crate::core::Core) -> Result<(), crate::error::CommandError> {
    open_in_editor(core.host().as_ref(), core.replacements().path())
}

/// The body of [`open_replacements_file`]: opens `path` through the
/// host.
fn open_in_editor(
    host: &dyn crate::host::Host,
    path: &Path,
) -> Result<(), crate::error::CommandError> {
    host.open_path(path).map_err(|error| {
        crate::error::CommandError::new(
            "replacements_open_failed",
            format!("Could not open replacements.txt. {}", error),
        )
    })
}

/// The error for a replacements.txt that could not be written.
pub fn replacements_error(error: std::io::Error) -> crate::error::CommandError {
    crate::error::CommandError::new(
        "replacements_write_failed",
        format!("Could not save replacements.txt. {}", error),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(from: &str, to: &str) -> TextReplacement {
        TextReplacement {
            from: from.into(),
            to: to.into(),
        }
    }

    #[test]
    fn reads_entries_and_reports_bad_lines() {
        let text = "# comment\n\nnate builds -> n8builds\nnot a rule\nclawed => Claude\n \"cloud md\" \u{2192} CLAUDE.md\n -> nothing\n";
        let (rows, skipped) = parse(text);
        assert_eq!(
            rows,
            vec![
                row("nate builds", "n8builds"),
                row("clawed", "Claude"),
                row("cloud md", "CLAUDE.md")
            ]
        );
        assert_eq!(skipped, vec![4, 7]);
    }

    #[test]
    fn a_new_file_keeps_the_order_and_reads_back() {
        let rows = vec![row("b", "B"), row("a", "A"), row(" ", "x")];
        let (back, skipped) = parse(&format_file(&rows));
        assert_eq!(back, vec![row("b", "B"), row("a", "A")]);
        assert!(skipped.is_empty());
    }

    #[test]
    fn appending_skips_duplicates_and_keeps_comments() {
        let text = "# mine\nclawed -> Claude";
        let (next, added, duplicates) = append_rows(
            text,
            &[row("Clawed", "Claude"), row("superbase", "Supabase")],
        );
        assert_eq!((added, duplicates), (1, 1));
        assert_eq!(next, "# mine\nclawed -> Claude\nsuperbase -> Supabase\n");
    }

    #[test]
    fn removing_drops_only_the_first_matching_line() {
        let text = "a -> A\n# keep\nb -> B\na -> A\n";
        assert_eq!(
            remove_row(text, &row("A", "A")).unwrap(),
            "# keep\nb -> B\na -> A\n"
        );
        assert_eq!(remove_row(text, &row("zz", "Z")), None);
    }

    /// What stands around the changed line, its line ending and the order
    /// stay as the user has them.
    #[test]
    fn putting_a_row_changes_its_line_or_adds_one() {
        for (text, put, expected) in [
            (
                "# mine\r\n  Tray Bay => tray\r\nb -> B\r\n",
                row("tray bay", "Traybay"),
                "# mine\r\ntray bay -> Traybay\r\nb -> B\r\n",
            ),
            ("a -> A\nb -> B", row("B", "Bee"), "a -> A\nB -> Bee"),
            ("a -> A", row("b", "B"), "a -> A\nb -> B\n"),
            ("", row("b", "B"), "b -> B\n"),
            ("a -> A\n", row("a", "A"), "a -> A\n"),
            // Only the first of two is the rule.
            ("a -> A\nA -> x\n", row("a", "B"), "a -> B\nA -> x\n"),
            (
                "# a -> A\nno rule\n",
                row("a", "B"),
                "# a -> A\nno rule\na -> B\n",
            ),
        ] {
            let next = put_row(text, &put);
            assert_eq!(next, expected);
            let rows = with_row(&parse(text).0, &put);
            assert_eq!(rows, parse(&next).0, "the preview is what is written");
        }
    }

    #[test]
    fn the_store_puts_one_row_and_never_two() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        fs::write(&path, "a -> A\n").unwrap();
        let store = ReplacementStore::open(path.clone(), &[]);
        let info = store.put(&row("A", "Ah")).unwrap();
        assert_eq!(info.rows, [row("A", "Ah")]);
        assert_eq!(store.put(&row("b", "B")).unwrap().rows.len(), 2);
        let text = "A -> Ah\nb -> B\n";
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
        assert_eq!(store.current().rows, [row("A", "Ah"), row("b", "B")]);

        for (from, to) in [
            ("c", "C\nthe -> evil"),
            ("c\r", "C"),
            ("c -> d", "C"),
            ("c => d", "C"),
            ("c \u{2192} d", "C"),
            ("# c", "C"),
            ("\"c\"", "C"),
            ("c", "'C'"),
            (" c", "C"),
            ("c", "C "),
            ("c", ""),
            ("", "C"),
        ] {
            let refused = store.put(&row(from, to)).unwrap_err();
            assert_eq!(refused.kind(), std::io::ErrorKind::InvalidInput);
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
        assert!(!dir.path().join("replacements.txt.tmp").exists());
        // An arrow in what is written can't start another rule.
        let arrow = row("arrow", "a -> b");
        assert!(store.put(&arrow).unwrap().rows.contains(&arrow));
    }

    #[test]
    fn the_store_migrates_appends_removes_and_sees_outside_edits() {
        let dir = std::env::temp_dir().join(format!("scribe-repl-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join(FILE_NAME);
        let store = ReplacementStore::open(path.clone(), &[row("natebuilds", "n8builds")]);
        assert_eq!(store.current().rows, vec![row("natebuilds", "n8builds")]);
        assert!(dir.join("replacements-backup-from-settings.json").exists());

        let report = store
            .add(&[row("clawed", "Claude"), row("NateBuilds", "x")])
            .unwrap();
        assert_eq!((report.added, report.duplicates), (1, 1));

        // The user edits the file in an editor.
        std::thread::sleep(Duration::from_millis(20));
        let mut text = fs::read_to_string(&path).unwrap();
        text.push_str("oops no arrow\nversal -> Vercel\n");
        fs::write(&path, text).unwrap();
        let info = store.current();
        assert_eq!(info.rows.len(), 3);
        assert_eq!(info.skipped_lines.len(), 1);

        let info = store.remove(&row("clawed", "Claude")).unwrap();
        assert_eq!(
            info.rows,
            vec![row("natebuilds", "n8builds"), row("versal", "Vercel")]
        );
        assert!(!dir.join("replacements.txt.tmp").exists());

        // Opening again never overwrites the user's file.
        let again = ReplacementStore::open(path.clone(), &[row("other", "x")]);
        assert_eq!(again.current().rows.len(), 2);
        let _ = fs::remove_dir_all(&dir);
    }

    /// A file saved as ANSI (Windows-1252) by an editor is read, and adding
    /// or removing one keeps every other line, now in UTF-8, with the file
    /// as it was kept beside it.
    #[test]
    fn a_file_saved_as_ansi_is_read_and_never_lost() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let bytes = b"clawed -> Claude\nversal -> Vercel\ncafe -> caf\xe9\n".to_vec();
        fs::write(&path, &bytes).unwrap();
        let store = ReplacementStore::open(path.clone(), &[]);
        let all = [
            row("clawed", "Claude"),
            row("versal", "Vercel"),
            row("cafe", "caf\u{e9}"),
        ];
        assert_eq!(store.current().rows, all);

        let report = store.add(&[row("new", "New")]).unwrap();
        assert_eq!((report.added, report.info.rows.len()), (1, 4));
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "clawed -> Claude\nversal -> Vercel\ncafe -> caf\u{e9}\nnew -> New\n"
        );
        assert_eq!(fs::read(dir.path().join(ORIGINAL_NAME)).unwrap(), bytes);
        assert_eq!(
            store.remove(&row("versal", "Vercel")).unwrap().rows.len(),
            3
        );
    }

    /// Notepad's other two encodings: UTF-8 with a byte order mark, and
    /// "Unicode" (UTF-16).
    #[test]
    fn files_with_a_byte_order_mark_are_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let text = "\u{feff}clawed -> Claude\r\ncafe -> caf\u{e9}\r\n";
        let little: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let big: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
        for bytes in [text.as_bytes().to_vec(), little, big] {
            fs::write(&path, bytes).unwrap();
            let store = ReplacementStore::open(path.clone(), &[]);
            assert_eq!(
                store.current().rows,
                [row("clawed", "Claude"), row("cafe", "caf\u{e9}")]
            );
            assert_eq!(store.add(&[row("new", "New")]).unwrap().info.rows.len(), 3);
        }
    }

    /// A file that is there but cannot be read (here it is a folder, as a
    /// file another program holds refuses the read) is not an empty list:
    /// the last list read stays in use, nothing is written, and the error
    /// says so. Once it reads again, everything works again.
    #[test]
    fn a_file_that_cannot_be_read_is_never_written_over() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let aside = dir.path().join("aside.txt");
        fs::write(&path, "a -> A\nb -> B\n").unwrap();
        let store = ReplacementStore::open(path.clone(), &[]);
        assert_eq!(store.current().rows.len(), 2);

        fs::rename(&path, &aside).unwrap();
        fs::create_dir(&path).unwrap();
        assert_eq!(store.current().rows.len(), 2, "the last good list stays");
        assert!(store.problem().is_some());
        assert!(!store.reload(), "an unread file is not a change");
        for refused in [
            store.add(&[row("new", "New")]).map(|report| report.info),
            store.put(&row("a", "other")),
            store.remove(&row("a", "A")),
        ] {
            let message = replacements_error(refused.unwrap_err()).message;
            assert!(message.contains("nothing was changed"), "{message}");
        }

        fs::remove_dir(&path).unwrap();
        fs::rename(&aside, &path).unwrap();
        assert_eq!(store.add(&[row("new", "New")]).unwrap().info.rows.len(), 3);
        assert!(store.problem().is_none());
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "a -> A\nb -> B\nnew -> New\n"
        );
    }

    /// The same on a file the account may not read (Unix permissions), from
    /// the first start on, and a file that is not text at all.
    #[test]
    fn a_first_read_that_fails_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        fs::write(&path, b"PK\x03\x04\0\0\0\0not text").unwrap();
        let store = ReplacementStore::open(path.clone(), &[row("old", "Old")]);
        assert!(store.current().rows.is_empty());
        assert!(store.problem().is_some());
        assert!(store.add(&[row("new", "New")]).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"PK\x03\x04\0\0\0\0not text");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::write(&path, "a -> A\n").unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
            // Root reads it anyway: nothing to check then.
            if fs::read(&path).is_err() {
                let store = ReplacementStore::open(path.clone(), &[]);
                assert!(store.add(&[row("new", "New")]).is_err());
                fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
                assert_eq!(fs::read_to_string(&path).unwrap(), "a -> A\n");
            }
        }
    }

    #[test]
    fn opening_the_file_goes_through_the_host_once() {
        use crate::host::{Failing, Flavor, HostCall, RecordingHost};

        let root = tempfile::tempdir().unwrap();
        let host = RecordingHost::new(
            crate::paths::Paths::from_parts(
                root.path().join("data"),
                root.path().join("cache"),
                root.path().join("logs"),
                None,
                None,
            ),
            Flavor::Stable,
        );
        let store = ReplacementStore::open(root.path().join(FILE_NAME), &[]);

        open_in_editor(&host, store.path()).unwrap();
        assert_eq!(
            host.calls(),
            [HostCall::OpenPath(root.path().join(FILE_NAME))]
        );
        assert!(host.events().is_empty());

        host.fail(Failing::OpenPath);
        let error = open_in_editor(&host, store.path()).unwrap_err();
        assert_eq!(error.code, "replacements_open_failed");
        assert_eq!(
            error.message,
            format!(
                "Could not open replacements.txt. {}",
                Failing::OpenPath.message()
            )
        );
        assert_eq!(host.calls().len(), 2);
        assert!(host.events().is_empty());
    }
}
