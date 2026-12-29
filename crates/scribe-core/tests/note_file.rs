//! The shared notes' files (`src/note_file.rs`), used as another app uses
//! them: the examples in `note-files/`, then texts and damage at random.

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use chrono::{DateTime, NaiveDate, Utc};
use scribe_core::{
    import,
    note_file::{
        device_name, new_folder, parse, parse_path, parse_readme, path_of, render, render_readme,
        valid_folder, words, DayNotes, DeviceKind, NoteEntry, NotePath, Unfit, Unreadable,
        MAX_FILE_BYTES, MAX_NAME_CHARACTERS, MAX_TEXT_BYTES,
    },
    transcript::{Transcript, TranscriptOrigin},
};
use serde_json::{json, Value};

const HEADER: &str = "<!-- scribe-notes {\"format\":1} -->\n";

fn at(text: &str) -> DateTime<Utc> {
    text.parse().unwrap()
}

fn day() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, 28).unwrap()
}

fn note(id: &str, text: &str) -> NoteEntry {
    NoteEntry {
        id: id.into(),
        made: at("2026-12-28T20:51:07.482Z"),
        offset: Some(-300),
        rev: 1,
        from: None,
        saved_by: None,
        started: None,
        stopped: None,
        text: text.into(),
        summary: None,
    }
}

fn notes(notes: Vec<NoteEntry>) -> DayNotes {
    DayNotes {
        notes,
        ..DayNotes::default()
    }
}

// ---------------------------------------------------------------------------
// The examples
// ---------------------------------------------------------------------------

fn examples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/note-files")
}

fn json_file(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

/// Name, Markdown and JSON of every example in a folder.
fn pairs(folder: &str) -> Vec<(String, String, Value)> {
    let mut names = HashSet::new();
    for file in fs::read_dir(examples().join(folder)).unwrap() {
        let path = file.unwrap().path();
        names.insert(path.file_stem().unwrap().to_str().unwrap().to_string());
    }
    assert!(!names.is_empty());
    let read = |name: String| {
        let path = examples().join(folder).join(&name);
        let markdown = fs::read_to_string(path.with_extension("md")).unwrap();
        let expected = json_file(&path.with_extension("json"));
        (name, markdown, expected)
    };
    names.into_iter().map(read).collect()
}

fn from_json(value: &Value) -> DayNotes {
    let text = |value: &Value| value.as_str().map(str::to_string);
    let moment = |value: &Value| value.as_str().map(at);
    let one = |value: &Value| {
        assert_eq!(value.as_object().unwrap().len(), 10, "{value}");
        NoteEntry {
            id: text(&value["id"]).unwrap(),
            made: moment(&value["made"]).unwrap(),
            offset: value["offset"].as_i64().map(|m| m as i32),
            rev: value["rev"].as_u64().unwrap() as u32,
            from: value["from"].as_str().map(|from| match from {
                "spoken" => TranscriptOrigin::Spoken,
                "combined" => TranscriptOrigin::Combined,
                "assistant" => TranscriptOrigin::Assistant,
                other => panic!("{other}"),
            }),
            saved_by: text(&value["saved_by"]),
            started: moment(&value["started"]),
            stopped: moment(&value["stopped"]),
            text: text(&value["text"]).unwrap(),
            summary: text(&value["summary"]),
        }
    };
    let removed = value["removed"].as_array().unwrap();
    DayNotes {
        notes: value["notes"].as_array().unwrap().iter().map(one).collect(),
        removed: removed.iter().map(|id| text(id).unwrap()).collect(),
        unread: value["unread"].as_u64().unwrap() as u32,
    }
}

fn write_example(name: &str, value: &Value) -> String {
    if name.starts_with("device-") {
        return render_readme(value["name"].as_str().unwrap()).unwrap();
    }
    let day = value["day"].as_str().unwrap().parse().unwrap();
    render(day, &from_json(value))
}

fn check_reading(name: &str, markdown: &str, expected: &Value) {
    let error = expected["error"].as_str().map(|error| match error {
        "newer" => Unreadable::Newer,
        "broken" => Unreadable::Broken,
        other => panic!("{other}"),
    });
    if name.starts_with("device-") {
        let name_there = expected["name"].as_str().map(str::to_string);
        assert_eq!(
            parse_readme(markdown),
            name_there.ok_or_else(|| error.unwrap()),
            "{name}"
        );
    } else {
        let expected = match error {
            Some(error) => Err(error),
            None => Ok(from_json(expected)),
        };
        assert_eq!(parse(markdown), expected, "{name}");
    }
}

#[test]
fn examples_are_written_and_read_back() {
    for (name, markdown, expected) in pairs("write-and-read") {
        assert_eq!(write_example(&name, &expected), markdown, "{name}");
        check_reading(&name, &markdown, &expected);
    }
}

#[test]
fn examples_are_only_read() {
    for (name, markdown, expected) in pairs("read-only") {
        check_reading(&name, &markdown, &expected);
    }
}

#[test]
fn examples_are_only_written() {
    for (name, markdown, value) in pairs("write-only") {
        assert_eq!(write_example(&name, &value), markdown, "{name}");
        let back = parse(&markdown).unwrap();
        assert_eq!(render(day(), &back), markdown, "{name}");
    }
}

#[test]
fn examples_of_words() {
    for pair in json_file(&examples().join("words.json"))
        .as_array()
        .unwrap()
    {
        let (before, after) = (pair["in"].as_str().unwrap(), pair["out"].as_str().unwrap());
        assert_eq!(words(before), after, "{before:?}");
        assert_eq!(words(after), after, "{after:?}");
    }
}

#[test]
fn examples_of_paths() {
    let paths = json_file(&examples().join("paths.json"));
    for case in paths["of_a_note"].as_array().unwrap() {
        let mut note = note("tx_1", "words");
        note.made = at(case["made"].as_str().unwrap());
        note.offset = case["offset"].as_i64().map(|m| m as i32);
        let folder = case["folder"].as_str().unwrap();
        let path = path_of(folder, &note);
        assert_eq!(path, case["path"].as_str().unwrap());
        let there = NotePath::Day {
            folder: folder.into(),
            day: note.day(),
        };
        assert_eq!(parse_path(&path), Some(there));
    }
    for case in paths["good"].as_array().unwrap() {
        let folder = case["folder"].as_str().unwrap().to_string();
        let there = match case["day"].as_str() {
            Some(day) => NotePath::Day {
                folder,
                day: day.parse().unwrap(),
            },
            None => NotePath::Readme { folder },
        };
        assert_eq!(parse_path(case["path"].as_str().unwrap()), Some(there));
    }
    for path in paths["bad"].as_array().unwrap() {
        assert_eq!(parse_path(path.as_str().unwrap()), None, "{path}");
    }
}

// ---------------------------------------------------------------------------
// At random
// ---------------------------------------------------------------------------

/// SplitMix64: the same numbers in every run.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, end: usize) -> usize {
        (self.next() % end as u64) as usize
    }

    fn pick<'a>(&mut self, from: &[&'a str]) -> &'a str {
        from[self.below(from.len())]
    }

    fn maybe<T>(&mut self, value: impl FnOnce(&mut Self) -> T) -> Option<T> {
        (self.below(2) == 0).then(|| value(self))
    }

    /// Any character at all, the small ones more often.
    fn character(&mut self) -> char {
        let end = [0x20, 0x80, 0x100, 0x3000, 0x11_0000][self.below(5)];
        char::from_u32(self.below(end) as u32).unwrap_or('\u{fffd}')
    }

    /// Made of what the format itself is made of, mostly.
    fn text(&mut self) -> String {
        const PIECES: &[&str] = &[
            "<!-- note",
            "<!-- note {\"id\":\"tx_fake\",\"made\":\"2026-12-28T20:51:07Z\",\"rev\":1} -->",
            "<!-- summary",
            "<!-- summary -->",
            "<!-- removed {\"id\":\"tx_fake\"} -->",
            "<!-- scribe-notes {\"format\":2} -->",
            "<!--",
            "-->",
            "<!-",
            "\\",
            "\\\\",
            "\\<!--",
            "**3:51 PM**",
            "**",
            "# December 28, 2026",
            "> ",
            ">",
            "words",
            "3",
            " ",
            "  ",
            "\t",
            "\n",
            "\n",
            "\n\n",
            "\r\n",
            "\r",
            "\u{b}",
            "\u{c}",
            "\u{85}",
            "\u{2028}",
            "\u{2029}",
            "\u{a0}",
            "\u{3000}",
            "\u{feff}",
            "\0",
            "\u{1b}",
            "\u{7f}",
            "田中さん",
            "السباك",
            "हिन्दी",
            "👨‍👩‍👧",
            "e\u{301}",
        ];
        let mut out = String::new();
        for _ in 0..self.below(14) {
            if self.below(6) == 0 {
                out.push(self.character());
            } else {
                out.push_str(self.pick(PIECES));
            }
        }
        out
    }

    fn moment(&mut self) -> DateTime<Utc> {
        let nanos = [0, 482_000_000, 1_000, 123_456_789][self.below(4)];
        DateTime::from_timestamp(1_798_416_000 + self.below(86_400) as i64, nanos).unwrap()
    }

    /// A note that can be written, though not yet in the form it comes back.
    fn note(&mut self, id: usize) -> NoteEntry {
        NoteEntry {
            id: format!("tx_{id:04}-{:016x}", self.next()),
            made: self.moment(),
            offset: self.maybe(|random| random.below(1681) as i32 - 840),
            rev: self.next() as u32 | 1,
            from: self.maybe(|random| {
                [
                    TranscriptOrigin::Spoken,
                    TranscriptOrigin::Combined,
                    TranscriptOrigin::Assistant,
                ][random.below(3)]
            }),
            saved_by: self.maybe(|random| {
                let mut name = random.text();
                while name.len() > 256 {
                    name.pop();
                }
                name
            }),
            started: self.maybe(Self::moment),
            stopped: self.maybe(Self::moment),
            text: format!("{}w{}", self.text(), self.text()),
            summary: self.maybe(Self::text),
        }
    }

    fn day(&mut self) -> DayNotes {
        let count = self.below(5);
        DayNotes {
            notes: (0..count).map(|id| self.note(id)).collect(),
            removed: (0..self.below(3))
                .map(|id| format!("tx_gone{id}_{:x}", self.next()))
                .collect(),
            unread: 0,
        }
    }
}

/// What comes back when `notes`, each with an id of its own, are written.
fn written(notes: &DayNotes) -> DayNotes {
    let mut out = notes.clone();
    for note in &mut out.notes {
        *note = note.as_written().unwrap();
    }
    out.notes
        .sort_by(|a, b| (a.made, &a.id).cmp(&(b.made, &b.id)));
    out.removed.sort();
    out
}

#[test]
fn whatever_the_words_are_they_come_back() {
    let mut random = Random(1);
    for round in 0..3_000 {
        let notes = random.day();
        let expected = written(&notes);
        let file = render(day(), &notes);
        assert_eq!(parse(&file), Ok(expected.clone()), "{round}: {file}");
        assert_eq!(render(day(), &expected), file, "{round}");
        for (note, before) in expected.notes.iter().zip(&expected.notes) {
            assert_eq!(note.as_written().as_ref(), Ok(before));
        }
        // Another program may have changed every line end on the way.
        assert_eq!(parse(&file.replace('\n', "\r\n")), Ok(expected), "{round}");
    }
}

/// Every line end, blank edge and character, one at a time.
#[test]
fn every_character_comes_back() {
    for c in (0..=0x10_ffff).filter_map(char::from_u32) {
        // The later planes hold no control character or blank.
        if c > '\u{ffff}' && u32::from(c) % 97 != 0 {
            continue;
        }
        let mut before = note("tx_1", &format!("{c}a{c}<!-- removed{c}{c}b{c}"));
        before.summary = Some(format!("a{c}<!--{c}"));
        before.saved_by = Some(format!("{c}-->{c}"));
        let after = parse(&render(day(), &notes(vec![before.clone()]))).unwrap();
        assert_eq!(
            after,
            notes(vec![before.as_written().unwrap()]),
            "{:x}",
            u32::from(c)
        );
        let [after] = &after.notes[..] else { panic!() };
        assert_eq!(after.saved_by, before.saved_by);
        if !c.is_control() && !c.is_whitespace() {
            assert_eq!(after.text, before.text);
            assert_eq!(after.summary, before.summary);
        }
    }
}

/// The two cuts that nobody can see in the file: after a blank line in the
/// last text, and between a text and its summary.
fn cut_unseen(whole: &NoteEntry, cut: &NoteEntry) -> bool {
    let mut same = cut.clone();
    same.text.clone_from(&whole.text);
    same.summary.clone_from(&whole.summary);
    let next = whole.text.strip_prefix(cut.text.as_str());
    let blank_line = next.is_some_and(|next| {
        let blank = &next[..next.len() - next.trim_start().len()];
        blank.matches('\n').count() >= 2
    });
    same == *whole && cut.summary.is_none() && (cut.text == whole.text || blank_line)
}

#[test]
fn a_file_cut_off_anywhere_shows_it() {
    let mut random = Random(2);
    let (mut unseen, mut told) = (0, 0);
    for round in 0..200 {
        let whole = random.day();
        let file = render(day(), &whole);
        let whole = written(&whole);
        let removed_from = file.find("\n<!-- removed").map_or(file.len(), |at| at + 1);
        for end in 0..file.len() {
            // In the middle of a character a careless reader has U+FFFD.
            let cut = String::from_utf8_lossy(&file.as_bytes()[..end]);
            let Ok(day) = parse(&cut) else {
                assert!(end <= HEADER.len(), "{round}: {cut}");
                continue;
            };
            // Ids come whole, in order, and from a `removed` line only.
            assert!(whole.removed.starts_with(&day.removed), "{round}: {cut}");
            assert!(
                day.removed.is_empty() || end > removed_from,
                "{round}: {cut}"
            );
            for (at, note) in day.notes.iter().enumerate() {
                let before = &whole.notes[at];
                if note != before {
                    assert_eq!(at + 1, day.notes.len(), "{round}: {cut}");
                    assert!(cut_unseen(before, note), "{round}: {cut:?} {note:?}");
                    assert_eq!(day.unread, 0);
                    unseen += 1;
                }
            }
            assert!(day.unread <= 1, "{round}: {cut}");
            told += day.unread;
        }
    }
    // Both kinds were met, and nearly every cut is told.
    assert!(
        unseen > 0 && told > 20 * unseen,
        "{unseen} unseen, {told} told"
    );
}

#[test]
fn damage_deletes_no_note() {
    let mut random = Random(3);
    for round in 0..3_000 {
        let whole = random.day();
        let file = render(day(), &whole);
        let mut bytes = file.into_bytes();
        for _ in 0..=random.below(3) {
            let from = random.below(bytes.len() + 1);
            let to = (from + random.below(60)).min(bytes.len());
            match random.below(5) {
                0 => drop(bytes.drain(from..to)),
                1 => bytes[from..to].reverse(),
                2 => bytes[from..to].iter_mut().for_each(|b| *b ^= 1),
                3 => {
                    let copy = bytes[from..to].to_vec();
                    let at = random.below(bytes.len() + 1);
                    bytes.splice(at..at, copy);
                }
                _ => {
                    let noise: Vec<u8> = (0..20).map(|_| random.next() as u8).collect();
                    bytes.splice(from..to, noise);
                }
            }
        }
        let damaged = String::from_utf8_lossy(&bytes);
        let Ok(day) = parse(&damaged) else { continue };
        for id in &day.removed {
            // Damage inside an id, or the loss of a backslash, can't be told.
            // But a line with exactly this id has to be in the file.
            let line = format!("<!-- removed {{\"id\":\"{id}\"");
            assert!(
                damaged
                    .split(['\n', '\r', '\u{b}', '\u{c}', '\u{85}'])
                    .any(|there| there
                        .chars()
                        .filter(|c| !c.is_control())
                        .collect::<String>()
                        .starts_with(&line)),
                "{round}: {id} in {damaged}"
            );
        }
        for note in &day.notes {
            assert_eq!(note.as_written().as_ref(), Ok(note), "{round}");
        }
        // What was understood can be written, and stays the same from then on.
        let again = render(self::day(), &day);
        let read = parse(&again).unwrap();
        assert_eq!((read.notes.len(), read.unread), (day.notes.len(), 0));
        assert_eq!(render(self::day(), &read), again, "{round}");
    }
}

/// A whole line lost, doubled or moved never turns words into a deletion.
#[test]
fn lines_out_of_place_delete_no_note() {
    let mut random = Random(4);
    for round in 0..3_000 {
        let whole = random.day();
        let file = render(day(), &whole);
        let mut lines: Vec<&str> = file.split_inclusive('\n').collect();
        for _ in 0..3 {
            let at = 1 + random.below(lines.len() - 1);
            let line = lines[at];
            match random.below(3) {
                0 if lines.len() > 2 => drop(lines.remove(at)),
                1 => lines.insert(1 + random.below(lines.len() - 1), line),
                _ => {
                    lines.remove(at);
                    lines.insert(1 + random.below(lines.len()), line);
                }
            }
        }
        let day = parse(&lines.concat()).unwrap();
        assert!(
            day.removed.iter().all(|id| whole.removed.contains(id)),
            "{round}"
        );
        assert!(
            day.notes
                .iter()
                .all(|note| whole.notes.iter().any(|there| there.id == note.id)),
            "{round}"
        );
    }
}

// ---------------------------------------------------------------------------
// Limits
// ---------------------------------------------------------------------------

#[test]
fn a_note_that_cannot_be_written_is_named() {
    let refused = |change: &dyn Fn(&mut NoteEntry)| {
        let mut note = note("tx_1", "words");
        change(&mut note);
        let refused = note.as_written().unwrap_err();
        // Left out of the file, and the others are still written.
        let other = self::note("tx_2", "others");
        let file = render(day(), &notes(vec![note, other.clone()]));
        assert_eq!(parse(&file), Ok(notes(vec![other])));
        refused
    };
    assert_eq!(refused(&|note| note.id = "tx_".into()), Unfit::Id);
    assert_eq!(
        refused(&|note| note.id = format!("tx_{}", "a".repeat(126))),
        Unfit::Id
    );
    assert_eq!(refused(&|note| note.rev = 0), Unfit::Rev);
    assert_eq!(
        refused(&|note| note.text = "\0 \r\n".into()),
        Unfit::NoWords
    );
    let long = "a".repeat(MAX_TEXT_BYTES + 1);
    assert_eq!(refused(&|note| note.text = long.clone()), Unfit::TooLong);
    assert_eq!(
        refused(&|note| note.summary = Some(long.clone())),
        Unfit::TooLong
    );
    for (made, offset) in [
        (DateTime::<Utc>::MAX_UTC, 0),
        (DateTime::<Utc>::MIN_UTC, -300),
        (at("9999-12-31T23:59:00Z"), 60),
        (at("0001-01-01T00:59:00Z"), -60),
    ] {
        let change = |note: &mut NoteEntry| {
            note.made = made;
            note.offset = Some(offset);
        };
        assert_eq!(refused(&change), Unfit::Time);
        let mut note = note("tx_1", "words");
        change(&mut note);
        assert!(path_of("pc-k3v9x2qa", &note).starts_with("notes/pc-k3v9x2qa/"));
    }
}

#[test]
fn a_note_and_a_file_can_be_as_long_as_allowed() {
    let mut longest = note("tx_1", &format!(" {}\0", "a".repeat(MAX_TEXT_BYTES)));
    let file = render(day(), &notes(vec![longest.clone()]));
    assert_eq!(parse(&file).unwrap().notes[0].text.len(), MAX_TEXT_BYTES);

    // One byte more in the text, put there by hand.
    let longer = file.replacen("\n\na", "\n\naa", 1);
    let read = parse(&longer).unwrap();
    assert_eq!((read.notes.len(), read.unread), (0, 1));

    longest.summary = Some("b".repeat(MAX_TEXT_BYTES));
    let file = render(day(), &notes(vec![longest]));
    assert!(file.len() > MAX_FILE_BYTES, "the caller sees this");
    assert_eq!(parse(&file), Err(Unreadable::Broken));

    let mut file = render(day(), &notes(vec![note("tx_1", "words")]));
    file.push_str(&"\n".repeat(MAX_FILE_BYTES - file.len()));
    assert_eq!(parse(&file).unwrap().notes.len(), 1);
    file.push('\n');
    assert_eq!(parse(&file), Err(Unreadable::Broken));
    // Too long for this Scribe, but what it needs to know is that it is newer.
    let newer = file.replacen("\"format\":1", "\"format\":2", 1);
    assert_eq!(parse(&newer), Err(Unreadable::Newer));
}

#[test]
fn a_hostile_file_is_read_quickly() {
    // A tenth of what is allowed shows the same: quadratic would still take far
    // too long, and the test stays short.
    const SIZE: usize = MAX_FILE_BYTES / 10;
    let fill = |piece: &str| {
        let room = SIZE - HEADER.len();
        format!("{HEADER}{}", piece.repeat(room / piece.len()))
    };
    let one = |json: &str| format!("{HEADER}<!-- note {{{json}}} -->\n\nwords\n\n");
    let fields = "\"id\":\"tx_1\",\"made\":\"2026-12-28T20:51:07Z\",\"rev\":1";
    let half = SIZE / 2 - 100;
    let mut files = vec![
        fill("a"),
        fill(" "),
        fill("\n"),
        fill("\r"),
        fill("\\"),
        fill("\\\n"),
        fill("<!--"),
        fill("<!-- note\n"),
        fill("<!-- note {} -->\n"),
        fill("<!-- summary\n"),
        fill("<!-- removed {\"id\":\"tx_1\"} -->\n"),
        fill(&format!("<!-- note {{{fields}}} -->\n\na\n")),
        // Unknown, so skipped, however deep it goes.
        one(&format!(
            "{fields},\"deep\":{}{}",
            "[".repeat(half),
            "]".repeat(half)
        )),
        one(&format!("{fields},\"deep\":{}", "{\"a\":".repeat(half / 5))),
        one(&format!(
            "{fields},\"from\":{}{}",
            "[".repeat(half),
            "]".repeat(half)
        )),
        one(&format!("{fields},\"offset\":{}", "9".repeat(half))),
        one(&format!("\"rev\":{}", "9".repeat(half))),
        one(&format!("\"id\":\"tx_{}\"", "a".repeat(half))),
        one(&format!(
            "{fields},\"saved_by\":\"{}\"",
            "\\\"".repeat(half)
        )),
        format!("<!-- scribe-notes {{\"format\":{}", "[".repeat(half)),
        format!("<!-- scribe-notes {{\"format\":{}}} -->", "9".repeat(half)),
        format!("{HEADER}<!-- note {{{fields}}} -->\n\nwords\n<!-- summary -->\n")
            + &">\n".repeat(half),
        format!("{HEADER}<!-- note {{{fields}}} -->\n\n") + &" ".repeat(half) + "\\<!--\n\n",
    ];
    // As many different notes and deletions as fit.
    let many = |line: &dyn Fn(usize) -> String| {
        let mut file = HEADER.to_string();
        for id in 0.. {
            let line = line(id);
            if file.len() + line.len() > SIZE {
                break;
            }
            file.push_str(&line);
        }
        file
    };
    files.push(many(&|id| {
        format!("<!-- note {{\"id\":\"tx_{id}\",\"made\":\"2026-12-28T20:51:07Z\",\"rev\":1}} -->\n\na\n")
    }));
    files.push(many(&|id| {
        format!("<!-- removed {{\"id\":\"tx_{id}\"}} -->\n")
    }));
    for file in &files {
        let start = Instant::now();
        let read = parse(file);
        if let Ok(day) = &read {
            render(self::day(), day);
        }
        let _ = parse_readme(file);
        let _ = parse_path(file);
        let _ = device_name(file);
        let took = start.elapsed();
        let begins: String = file.chars().skip(HEADER.len()).take(120).collect();
        assert!(took < Duration::from_secs(10), "{took:?}: {begins}");
    }
    let last = parse(files.last().unwrap()).unwrap();
    assert!(last.removed.len() > 25_000);
    // The deep value under a key nobody knows costs the note nothing.
    assert_eq!(parse(&files[12]).unwrap().notes.len(), 1);
}

#[test]
fn ids_follow_the_rule_of_a_restored_backup() {
    let longest = format!("tx_{}", "a".repeat(125));
    let too_long = format!("tx_{}", "a".repeat(126));
    for id in [
        "tx_6f1c0d5e8a2b4c7d9e0f1a2b3c4d5e6f",
        "tx_a",
        "tx_A-b_9",
        &longest,
        &too_long,
        "tx_",
        "tx",
        "",
        "TX_a",
        " tx_a",
        "tx_a ",
        "tx_a.b",
        "tx_../a",
        "tx_a\n",
        "tx_é",
        "tx_\u{661}",
        "6f1c0d5e",
    ] {
        let mut transcript = Transcript::new_last_buffer("words", None, None, None).unwrap();
        transcript.id = id.into();
        let export = serde_json::to_vec(&json!([transcript])).unwrap();
        let restored = import::prepare_json(&export).is_ok();
        assert_eq!(note(id, "words").as_written().is_ok(), restored, "{id:?}");
        let line = format!("{HEADER}<!-- removed {} -->\n", json!({ "id": id }));
        assert_eq!(parse(&line).unwrap().removed.len(), usize::from(restored));
    }
}

#[test]
fn devices_have_names_and_folders() {
    assert_eq!(
        device_name("  Kitchen\r\nPC\t2 "),
        Some("Kitchen PC 2".into())
    );
    assert_eq!(device_name(" \0\n"), None);
    let longest = "é".repeat(MAX_NAME_CHARACTERS);
    assert_eq!(device_name(&longest).as_ref(), Some(&longest));
    assert_eq!(device_name(&format!("{longest}é")), None);
    assert_eq!(render_readme(&format!("{longest}é")), None);

    // The alphabet of RFC 4648, in small letters.
    assert_eq!(new_folder(DeviceKind::Pc, [0; 5]), "pc-aaaaaaaa");
    assert_eq!(new_folder(DeviceKind::Phone, [0xff; 5]), "phone-77777777");
    assert_eq!(new_folder(DeviceKind::Pc, *b"hello"), "pc-nbswy3dp");
    let mut random = Random(5);
    for _ in 0..1000 {
        let bytes = random.next().to_le_bytes();
        let folder = new_folder(DeviceKind::Pc, bytes[..5].try_into().unwrap());
        assert!(valid_folder(&folder), "{folder}");
    }

    let mut random = Random(6);
    for _ in 0..20_000 {
        let name = random.text();
        if let Some(file) = render_readme(&name) {
            assert_eq!(parse_readme(&file).ok(), device_name(&name), "{file}");
            for end in 0..file.find('\n').unwrap() {
                let cut = String::from_utf8_lossy(&file.as_bytes()[..end]);
                assert_eq!(parse_readme(&cut), Err(Unreadable::Broken));
            }
        }
    }
}
