//! The Markdown files in which devices share their notes: one for each day,
//! `notes/<device>/2026-12/2026-12-28.md`, and a `README.md` that holds the
//! device's name. `docs/NOTE-SYNC.md`, section 2, describes them.
//!
//! Only text goes in and out here: no clock, no database, no network, and
//! nothing is logged. What comes from the repository is untrusted, so reading
//! never fails on one bad note and takes time in proportion to the file.
//!
//! Another app reads and writes the same files. The examples in
//! `tests/note-files/` say what both must do, so a change here that alters
//! one of them breaks the other app.

use std::collections::{HashMap, HashSet};

use chrono::{
    DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, SecondsFormat, Timelike, Utc,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::transcript::TranscriptOrigin;

/// The version of the files written here. It goes up only when an older
/// reader would get them wrong.
pub const FORMAT: u32 = 1;
/// A larger file is neither read nor to be sent.
pub const MAX_FILE_BYTES: usize = 10 * 1024 * 1024;
/// For a note's text, and for its summary, as in `import.rs`.
pub const MAX_TEXT_BYTES: usize = 5 * 1024 * 1024;
/// For a device's name, in Unicode code points.
pub const MAX_NAME_CHARACTERS: usize = 40;

const MAX_ID_BYTES: usize = 128;
const MAX_SAVED_BY_BYTES: usize = 256;
/// No place is more than 14 hours from UTC.
const FURTHEST_OFFSET: i32 = 14 * 60;

const COMMENT: &str = "<!--";
const NOTE: &str = "<!-- note";
const SUMMARY: &str = "<!-- summary";
const REMOVED: &str = "<!-- removed";
const DAY_HEADER: &str = "<!-- scribe-notes";
const DEVICE_HEADER: &str = "<!-- scribe-device";

/// A note as the files hold it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteEntry {
    pub id: String,
    /// When its text was ready (`Transcript::created_at`).
    pub made: DateTime<Utc>,
    /// Minutes from UTC where it was made. With `made` it fixes the note's
    /// file and visible time, so the sender fills it in, once. Without it
    /// both are in UTC.
    pub offset: Option<i32>,
    /// 1 at first, one more with every change of the words or the summary.
    /// Any number may come from the repository, `u32::MAX` too.
    pub rev: u32,
    pub from: Option<TranscriptOrigin>,
    /// The name of the assistant that saved it.
    pub saved_by: Option<String>,
    pub started: Option<DateTime<Utc>>,
    pub stopped: Option<DateTime<Utc>>,
    pub text: String,
    pub summary: Option<String>,
}

/// What one day's file holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DayNotes {
    pub notes: Vec<NoteEntry>,
    /// The ids of deleted notes. Only these delete a note elsewhere.
    pub removed: Vec<String>,
    /// How many notes or lines could not be read. [`render`] can't write them
    /// back, so replacing a file that has any loses what only it holds.
    pub unread: u32,
}

/// Why a whole file could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unreadable {
    /// Written by a newer Scribe: not to be written over either.
    Newer,
    /// Not one of these files, cut off in its first line, or too large.
    Broken,
}

/// Why a note can't be written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unfit {
    Id,
    /// A year that has no four digits.
    Time,
    /// `rev` starts at 1.
    Rev,
    NoWords,
    TooLong,
}

impl NoteEntry {
    /// The note exactly as it comes back from the file it is written to, or
    /// why it can't be written. [`render`] leaves such a note out, so whoever
    /// sends asks here first and names it.
    pub fn as_written(&self) -> Result<NoteEntry, Unfit> {
        if !valid_id(&self.id) {
            return Err(Unfit::Id);
        }
        if self.rev == 0 {
            return Err(Unfit::Rev);
        }
        let text = words(&self.text);
        let summary = self.summary.as_deref().map(words);
        let summary = summary.filter(|summary| !summary.is_empty());
        if text.is_empty() {
            return Err(Unfit::NoWords);
        }
        if text.len() > MAX_TEXT_BYTES || summary.as_ref().is_some_and(|s| s.len() > MAX_TEXT_BYTES)
        {
            return Err(Unfit::TooLong);
        }
        let note = NoteEntry {
            id: self.id.clone(),
            made: self.made,
            offset: possible_offset(self.offset),
            rev: self.rev,
            from: self.from,
            saved_by: self
                .saved_by
                .clone()
                .filter(|name| !name.is_empty() && name.len() <= MAX_SAVED_BY_BYTES),
            started: self.started.filter(|at| four_digits(at.year())),
            stopped: self.stopped.filter(|at| four_digits(at.year())),
            text,
            summary,
        };
        if !four_digits(note.made.year()) || !four_digits(note.local().year()) {
            return Err(Unfit::Time);
        }
        Ok(note)
    }

    /// The day whose file holds the note.
    pub fn day(&self) -> NaiveDate {
        self.local().date()
    }

    /// The clock where the note was made.
    fn local(&self) -> NaiveDateTime {
        let utc = self.made.naive_utc();
        let offset = possible_offset(self.offset).unwrap_or(0);
        utc.checked_add_signed(Duration::minutes(offset.into()))
            .unwrap_or(utc)
    }
}

fn four_digits(year: i32) -> bool {
    (1..=9999).contains(&year)
}

fn possible_offset(offset: Option<i32>) -> Option<i32> {
    offset.filter(|minutes| (-FURTHEST_OFFSET..=FURTHEST_OFFSET).contains(minutes))
}

/// The rule of `import.rs`, `valid_transcript_id`; a test compares the two.
fn valid_id(id: &str) -> bool {
    id.strip_prefix("tx_").is_some_and(|rest| {
        !rest.is_empty()
            && id.len() <= MAX_ID_BYTES
            && rest
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    })
}

// ---------------------------------------------------------------------------
// Words
// ---------------------------------------------------------------------------

/// Every line end as `\n`, and no other control character but the tab.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                chars.next_if_eq(&'\n');
                out.push('\n');
            }
            // Vertical tab, form feed and next line end a line too: only
            // dropped, they would join two words.
            '\u{b}' | '\u{c}' | '\u{85}' => out.push('\n'),
            '\n' | '\t' => out.push(c),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// A text or summary as the files hold it, and as it comes back from them.
pub fn words(text: &str) -> String {
    plain(text).trim().to_string()
}

/// Where a line's `<!--` is, when only spaces, tabs and then backslashes come
/// before it: the length of the blank part, and whether a backslash follows.
fn comment_at_start(line: &str) -> Option<(usize, bool)> {
    let rest = line.trim_start_matches([' ', '\t']);
    let bare = rest.trim_start_matches('\\');
    bare.starts_with(COMMENT)
        .then_some((line.len() - rest.len(), bare.len() < rest.len()))
}

/// One more backslash, so that no line of a text looks like the format's own.
fn push_guarded(out: &mut String, line: &str) {
    match comment_at_start(line) {
        Some((blank, _)) => {
            out.push_str(&line[..blank]);
            out.push('\\');
            out.push_str(&line[blank..]);
        }
        None => out.push_str(line),
    }
}

fn push_unguarded(out: &mut String, line: &str) {
    match comment_at_start(line) {
        Some((blank, true)) => {
            out.push_str(&line[..blank]);
            out.push_str(&line[blank + 1..]);
        }
        _ => out.push_str(line),
    }
}

// ---------------------------------------------------------------------------
// Comments
// ---------------------------------------------------------------------------

/// `<!-- kind {...} -->`. No value can end the comment or its line.
fn comment(kind: &str, value: &impl Serialize) -> String {
    let json = serde_json::to_string(value).expect("strings and numbers always serialize");
    let mut out = format!("{kind} ");
    for c in json.chars() {
        // JSON has these only inside strings, where `\u` stands for them.
        if matches!(c, '<' | '>') || c.is_control() {
            out.push_str(&format!("\\u{:04x}", u32::from(c)));
        } else {
            out.push(c);
        }
    }
    out.push_str(" -->\n");
    out
}

/// The JSON of a whole `<!-- kind {...} -->` line.
fn comment_json<'a>(line: &'a str, kind: &str) -> Option<&'a str> {
    let rest = line.trim_end().strip_prefix(kind)?;
    let json = rest.strip_suffix("-->")?;
    // An object, because serde would take a list for one too.
    (json.starts_with([' ', '\t']) && json.trim_start().starts_with('{')).then(|| json.trim())
}

#[derive(Serialize)]
struct DayHeader {
    format: u32,
}

#[derive(Serialize)]
struct DeviceHeader<'a> {
    format: u32,
    name: &'a str,
}

/// A first line, of either kind of file.
#[derive(Deserialize)]
struct Header {
    format: Value,
    #[serde(default)]
    name: Value,
}

#[derive(Serialize)]
struct NoteLine<'a> {
    id: &'a str,
    made: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    offset: Option<i32>,
    rev: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    from: Option<TranscriptOrigin>,
    #[serde(skip_serializing_if = "Option::is_none")]
    saved_by: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    started: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stopped: Option<String>,
}

/// Without `id`, `made` or `rev` there is no note. The others are read as
/// missing when they can't be right: no reason to lose the words.
#[derive(Deserialize)]
struct NoteLineRead {
    id: String,
    made: String,
    rev: u32,
    #[serde(default)]
    offset: Value,
    #[serde(default)]
    from: Value,
    #[serde(default)]
    saved_by: Value,
    #[serde(default)]
    started: Value,
    #[serde(default)]
    stopped: Value,
}

#[derive(Serialize, Deserialize)]
struct RemovedLine {
    id: String,
}

fn time(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::AutoSi, true)
}

fn read_time(text: &str) -> Option<DateTime<Utc>> {
    let at = DateTime::parse_from_rfc3339(text).ok()?;
    Some(at.with_timezone(&Utc))
}

/// A note's line, still without its words.
fn read_note_line(line: &str) -> Option<NoteEntry> {
    let line: NoteLineRead = serde_json::from_str(comment_json(line, NOTE)?).ok()?;
    let from = match line.from.as_str() {
        Some("spoken") => Some(TranscriptOrigin::Spoken),
        Some("combined") => Some(TranscriptOrigin::Combined),
        Some("assistant") => Some(TranscriptOrigin::Assistant),
        _ => None,
    };
    Some(NoteEntry {
        id: line.id,
        made: read_time(&line.made)?,
        offset: line.offset.as_i64().and_then(|m| i32::try_from(m).ok()),
        rev: line.rev,
        from,
        saved_by: line.saved_by.as_str().map(str::to_string),
        started: line.started.as_str().and_then(read_time),
        stopped: line.stopped.as_str().and_then(read_time),
        text: String::new(),
        summary: None,
    })
}

fn read_removed_line(line: &str) -> Option<String> {
    let line: RemovedLine = serde_json::from_str(comment_json(line, REMOVED)?).ok()?;
    valid_id(&line.id).then_some(line.id)
}

/// Checks a file's first line and gives it with what comes after it.
fn read_header<'a>(text: &'a str, kind: &str) -> Result<(Header, &'a str), Unreadable> {
    // Some editors put a byte order mark in front.
    let start = text.strip_prefix('\u{feff}').unwrap_or(text).trim_start();
    let end = start.find(['\n', '\r']).unwrap_or(start.len());
    let header: Header = comment_json(&start[..end], kind)
        .and_then(|json| serde_json::from_str(json).ok())
        .ok_or(Unreadable::Broken)?;
    match header.format.as_f64() {
        Some(format) if format > f64::from(FORMAT) => Err(Unreadable::Newer),
        Some(format) if format == f64::from(FORMAT) && text.len() <= MAX_FILE_BYTES => {
            Ok((header, &start[end..]))
        }
        _ => Err(Unreadable::Broken),
    }
}

// ---------------------------------------------------------------------------
// A day
// ---------------------------------------------------------------------------

/// One note for each id, the one with the highest `rev` and of equal ones the
/// first, and none that was removed.
fn settle(notes: Vec<NoteEntry>, removed: &HashSet<&str>) -> Vec<NoteEntry> {
    let mut kept: Vec<NoteEntry> = Vec::with_capacity(notes.len());
    let mut places: HashMap<String, usize> = HashMap::with_capacity(notes.len());
    for note in notes {
        if removed.contains(note.id.as_str()) {
            continue;
        }
        match places.get(&note.id) {
            Some(&at) if kept[at].rev >= note.rev => {}
            Some(&at) => kept[at] = note,
            None => {
                places.insert(note.id.clone(), kept.len());
                kept.push(note);
            }
        }
    }
    kept
}

/// A day's file. The same notes give the same file, in whatever order they
/// come. Notes that [`NoteEntry::as_written`] refuses are left out, and a
/// result over [`MAX_FILE_BYTES`] is not to be sent: no device would read it.
pub fn render(day: NaiveDate, notes: &DayNotes) -> String {
    let mut removed: Vec<&str> = notes.removed.iter().map(String::as_str).collect();
    removed.retain(|id| valid_id(id));
    removed.sort_unstable();
    removed.dedup();

    let written = notes.notes.iter().filter_map(|note| note.as_written().ok());
    let mut written = settle(written.collect(), &removed.iter().copied().collect());
    written.sort_by(|a, b| (a.made, &a.id).cmp(&(b.made, &b.id)));

    let mut out = comment(DAY_HEADER, &DayHeader { format: FORMAT });
    out.push_str(&format!(
        "# {} {}, {}\n\n",
        day.format("%B"),
        day.day(),
        day.year()
    ));
    for note in &written {
        push_note(&mut out, note);
    }
    for id in removed {
        out.push_str(&comment(REMOVED, &RemovedLine { id: id.to_string() }));
    }
    out
}

fn push_note(out: &mut String, note: &NoteEntry) {
    out.push_str(&comment(
        NOTE,
        &NoteLine {
            id: &note.id,
            made: time(note.made),
            offset: note.offset,
            rev: note.rev,
            from: note.from,
            saved_by: note.saved_by.as_deref(),
            started: note.started.map(time),
            stopped: note.stopped.map(time),
        },
    ));
    let local = note.local();
    let (afternoon, hour) = local.hour12();
    let half = if afternoon { "PM" } else { "AM" };
    out.push_str(&format!("**{hour}:{:02} {half}**\n\n", local.minute()));
    for line in note.text.split('\n') {
        push_guarded(out, line);
        out.push('\n');
    }
    // This blank line is also how a reader knows that the words are whole.
    out.push('\n');
    if let Some(summary) = &note.summary {
        out.push_str(SUMMARY);
        out.push_str(" -->\n");
        for line in summary.split('\n') {
            out.push('>');
            if !line.is_empty() {
                out.push(' ');
                push_guarded(out, line);
            }
            out.push('\n');
        }
        out.push('\n');
    }
}

/// A line of the format's own, by where it starts and where the lines under
/// it start.
struct Mark {
    kind: Kind,
    start: usize,
    under: usize,
}

#[derive(Clone, Copy)]
enum Kind {
    Note,
    Summary,
    Removed,
}

fn marks(body: &str) -> Vec<Mark> {
    let mut marks = Vec::new();
    let mut start = 0;
    for line in body.split_inclusive('\n') {
        let under = start + line.len();
        let kind = if line.starts_with(NOTE) {
            Some(Kind::Note)
        } else if line.starts_with(SUMMARY) {
            Some(Kind::Summary)
        } else if line.starts_with(REMOVED) {
            Some(Kind::Removed)
        } else {
            None
        };
        if let Some(kind) = kind {
            marks.push(Mark { kind, start, under });
        }
        start = under;
    }
    marks
}

/// A note while its lines are gathered. `line` is `None` when its own line
/// could not be read: its words are then nobody's.
struct Open {
    line: Option<NoteEntry>,
    whole: bool,
}

impl Open {
    fn close(self) -> Option<NoteEntry> {
        let note = self.line.filter(|_| self.whole)?;
        note.as_written().ok()
    }
}

/// Reads a day's file. A note that can't be read is counted in
/// [`DayNotes::unread`] and the others are kept.
///
/// A note that was cut off is not given as a whole one, with two exceptions:
/// a cut right after a blank line inside its text, or between its text and
/// its summary, leaves a file that Scribe could have written. Only the file's
/// `sha` or length tells those, so whoever fetches it compares one of them.
pub fn parse(text: &str) -> Result<DayNotes, Unreadable> {
    let (_, body) = read_header(text, DAY_HEADER)?;
    let body = plain(body);
    let marks = marks(&body);
    let first = marks.first().map_or(body.len(), |mark| mark.start);

    let mut notes = Vec::new();
    let mut removed = Vec::new();
    // Words that belong to no note, so a line above them was damaged. The
    // date is the only thing expected before the first note.
    let mut unread = u32::from(
        body[..first]
            .lines()
            .any(|line| !is_blank(line) && !line.starts_with('#')),
    );
    let mut open: Option<Open> = None;
    let mut close = |open: Option<Open>, unread: &mut u32| {
        if let Some(open) = open {
            match open.close() {
                Some(note) => notes.push(note),
                None => *unread += 1,
            }
        }
    };
    for (at, mark) in marks.iter().enumerate() {
        let next = marks.get(at + 1);
        let line = &body[mark.start..mark.under];
        let under = &body[mark.under..next.map_or(body.len(), |next| next.start)];
        let whole = next.is_some() || ends_with_blank_line(under);
        match mark.kind {
            Kind::Note => {
                close(open.take(), &mut unread);
                let mut line = read_note_line(line);
                if let Some(note) = &mut line {
                    note.text = read_text(under);
                }
                open = Some(Open { line, whole });
            }
            Kind::Summary => match &mut open {
                Some(open) => {
                    open.whole &= whole;
                    if let Some(note) = &mut open.line {
                        // A second one is odd, but its words are kept too.
                        let summary = note.summary.get_or_insert_default();
                        if !summary.is_empty() {
                            summary.push_str("\n\n");
                        }
                        summary.push_str(read_summary(under).trim());
                    }
                }
                None => unread += 1,
            },
            Kind::Removed => {
                close(open.take(), &mut unread);
                match read_removed_line(line) {
                    Some(id) => removed.push(id),
                    None => unread += 1,
                }
                unread += u32::from(!is_blank(under));
            }
        }
    }
    close(open, &mut unread);

    let mut gone = HashSet::with_capacity(removed.len());
    let first_of_each: Vec<bool> = removed.iter().map(|id| gone.insert(id.as_str())).collect();
    let notes = settle(notes, &gone);
    let mut first_of_each = first_of_each.into_iter();
    removed.retain(|_| first_of_each.next() == Some(true));
    Ok(DayNotes {
        notes,
        removed,
        unread,
    })
}

fn is_blank(text: &str) -> bool {
    text.trim().is_empty()
}

fn ends_with_blank_line(text: &str) -> bool {
    text.strip_suffix('\n')
        .and_then(|text| text.rsplit('\n').next())
        .is_some_and(is_blank)
}

/// The words under a note's line, without the visible time.
fn read_text(under: &str) -> String {
    // Told by its place and how it starts, whatever time it says. Somebody may
    // have taken it out, and then the first line is the note's.
    let is_time = |line: &str| {
        line.strip_prefix("**")
            .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
    };
    let text = match under.split_once('\n') {
        Some((first, rest)) if is_time(first) => rest,
        _ => under,
    };
    let mut out = String::with_capacity(text.len());
    for line in text.split('\n') {
        push_unguarded(&mut out, line);
        out.push('\n');
    }
    out
}

fn read_summary(under: &str) -> String {
    let mut out = String::with_capacity(under.len());
    for line in under.split('\n') {
        let line = match line.strip_prefix('>') {
            Some(quoted) => quoted.strip_prefix(' ').unwrap_or(quoted),
            None => line,
        };
        push_unguarded(&mut out, line);
        out.push('\n');
    }
    out
}

// ---------------------------------------------------------------------------
// A device
// ---------------------------------------------------------------------------

/// A device's name as it is shown and written: one line. `None` when nothing
/// is left of it, or more than [`MAX_NAME_CHARACTERS`].
pub fn device_name(name: &str) -> Option<String> {
    let name = plain(name);
    let mut out = String::new();
    for word in name.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    (1..=MAX_NAME_CHARACTERS)
        .contains(&out.chars().count())
        .then_some(out)
}

/// The `README.md` in a device's folder. `None` for a name that
/// [`device_name`] refuses.
pub fn render_readme(name: &str) -> Option<String> {
    let name = device_name(name)?;
    let mut out = comment(
        DEVICE_HEADER,
        &DeviceHeader {
            format: FORMAT,
            name: &name,
        },
    );
    out.push_str("# ");
    for c in name.chars() {
        // The heading shows the name as typed, not as Markdown.
        if "\\`*_[]<>&~$#".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out.push_str(
        "\n\nScribe on this device writes the notes in this folder.\n\
         Change or delete them there, in Scribe. What you change here is not followed.\n",
    );
    Some(out)
}

/// The device's name from its `README.md`.
pub fn parse_readme(text: &str) -> Result<String, Unreadable> {
    let (header, _) = read_header(text, DEVICE_HEADER)?;
    header
        .name
        .as_str()
        .and_then(device_name)
        .ok_or(Unreadable::Broken)
}

// ---------------------------------------------------------------------------
// Paths
// ---------------------------------------------------------------------------

/// What a device's folder name begins with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceKind {
    Pc,
    Phone,
}

/// A path in the repository that is looked at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotePath {
    Readme { folder: String },
    Day { folder: String, day: NaiveDate },
}

/// A new device's folder, `pc-k3v9x2qa`, from 5 random bytes.
pub fn new_folder(kind: DeviceKind, random: [u8; 5]) -> String {
    const LETTERS: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    let bits = random
        .iter()
        .fold(0_u64, |bits, byte| bits << 8 | u64::from(*byte));
    let mut out = String::from(match kind {
        DeviceKind::Pc => "pc-",
        DeviceKind::Phone => "phone-",
    });
    for place in (0..8).rev() {
        out.push(char::from(LETTERS[(bits >> (place * 5) & 31) as usize]));
    }
    out
}

/// `<letters>-<8 characters>`: any kind of device, so that a later one is
/// read too, and every digit, though [`new_folder`] uses 2 to 7 only.
pub fn valid_folder(folder: &str) -> bool {
    folder.split_once('-').is_some_and(|(kind, random)| {
        !kind.is_empty()
            && kind.bytes().all(|byte| byte.is_ascii_lowercase())
            && random.len() == 8
            && random
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
    })
}

pub fn readme_path(folder: &str) -> String {
    format!("notes/{folder}/README.md")
}

pub fn day_path(folder: &str, day: NaiveDate) -> String {
    let (year, month) = (day.year(), day.month());
    format!(
        "notes/{folder}/{year:04}-{month:02}/{year:04}-{month:02}-{:02}.md",
        day.day()
    )
}

/// The file that holds `note`.
pub fn path_of(folder: &str, note: &NoteEntry) -> String {
    day_path(folder, note.day())
}

/// Reads a path from the repository. `None` for every one that isn't exactly
/// as written here, on a real date.
pub fn parse_path(path: &str) -> Option<NotePath> {
    let (folder, file) = path.strip_prefix("notes/")?.split_once('/')?;
    if !valid_folder(folder) {
        return None;
    }
    let folder = folder.to_string();
    if file == "README.md" {
        return Some(NotePath::Readme { folder });
    }
    let (_, name) = file.split_once('/')?;
    let day = NaiveDate::parse_from_str(name.strip_suffix(".md")?, "%Y-%m-%d").ok()?;
    // Written again, it must be the same: chrono also reads "2026-1-5".
    (four_digits(day.year()) && day_path(&folder, day) == path)
        .then_some(NotePath::Day { folder, day })
}
