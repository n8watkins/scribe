use std::time::Instant;

use chrono::{Duration, FixedOffset};

use super::*;
use crate::{
    local_day::test_zones::{east, utc},
    note_file::{parse, parse_readme, render_readme, MAX_TEXT_BYTES},
    transcript::TranscriptOrigin,
};

const PHONE: &str = "phone-7hd2mw4c";
const OTHER: &str = "pc-k3v7x2qa";
const NOON: &str = "2026-12-28T12:00:00Z";

fn note(id: &str, text: &str) -> NoteEntry {
    NoteEntry {
        id: id.into(),
        made: utc(NOON),
        offset: Some(-300),
        rev: 1,
        from: Some(TranscriptOrigin::Spoken),
        saved_by: None,
        started: None,
        stopped: None,
        text: text.into(),
        summary: None,
    }
}

fn rev(rev: u32, note: NoteEntry) -> NoteEntry {
    NoteEntry { rev, ..note }
}

fn day_of(notes: Vec<NoteEntry>, removed: &[&str]) -> DayNotes {
    DayNotes {
        notes,
        removed: removed.iter().map(|id| id.to_string()).collect(),
        unread: 0,
    }
}

fn file(folder: &str, sha: &str) -> FileHere {
    FileHere {
        path: format!("notes/{folder}/2026-12/2026-12-28.md"),
        sha: sha.into(),
    }
}

/// Brings in the phone's file of December 28.
fn from_phone(db: &mut Database, notes: Vec<NoteEntry>, removed: &[&str]) -> BroughtIn {
    db.bring_in(&file(PHONE, "sha"), &day_of(notes, removed))
        .unwrap()
}

fn own(id: &str, text: &str) -> Transcript {
    let mut own = Transcript::new_last_buffer(text, None, None, None).unwrap();
    own.id = id.into();
    own.created_at = utc(NOON);
    own.is_note = true;
    own.origin = Some(TranscriptOrigin::Spoken);
    own
}

fn save(db: &Database, id: &str, text: &str) {
    db.save_note_transcript(&own(id, text)).unwrap();
}

/// Id, words and device of what History would show.
fn shown(db: &Database) -> Vec<(String, String, Option<String>)> {
    db.conn
        .prepare("SELECT id, text, device FROM all_entries ORDER BY id")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<Sql<_>>()
        .unwrap()
}

/// The same without the device, as one line for each.
fn words(db: &Database) -> Vec<String> {
    let shown = shown(db).into_iter();
    shown.map(|(id, text, _)| format!("{id} {text}")).collect()
}

fn state(db: &Database, id: &str) -> Option<(String, u32, String)> {
    db.conn
        .query_row(
            "SELECT state, rev, text FROM device_notes WHERE id = ?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .unwrap()
}

fn keep_notes_for(db: &mut Database, days: Option<u16>) {
    let mut settings = db.get_settings().unwrap();
    settings.notes_retention_days = days;
    db.save_settings(&settings).unwrap();
}

/// A repository, and the rounds of section 3 against it.
#[derive(Clone, Default)]
struct Repo {
    files: BTreeMap<String, String>,
    id: u64,
}

fn sha(text: &str) -> String {
    format!("{:x}", Sha256::digest(text))
}

impl Repo {
    fn bring_in(&self, db: &mut Database) -> Vec<BroughtIn> {
        let mut all = Vec::new();
        db.begin_note_round(self.id).unwrap();
        db.forget_other_note_files(&self.files.keys().cloned().collect())
            .unwrap();
        loop {
            let kept = db.note_files().unwrap();
            let changed = self
                .files
                .iter()
                .rev()
                .filter(|(path, text)| kept.get(*path) != Some(&sha(text)));
            let mut moved = false;
            for (path, text) in changed {
                let file = FileHere {
                    path: path.clone(),
                    sha: sha(text),
                };
                if path.ends_with("README.md") {
                    let name = parse_readme(text).unwrap();
                    db.bring_in_device_name(&file, &name).unwrap();
                } else {
                    let brought = db.bring_in(&file, &parse(text).unwrap()).unwrap();
                    moved |= brought.moved_to.is_some();
                    all.push(brought);
                }
            }
            if !moved {
                return all;
            }
        }
    }

    fn write(&mut self, day: &DayToSend) -> String {
        let there = self.files.get(&day.path);
        let there = there.map_or_else(DayNotes::default, |text| parse(text).unwrap());
        let text = render(day.day, &day.over(&there));
        self.files.insert(day.path.clone(), text.clone());
        sha(&text)
    }

    fn send(&mut self, db: &mut Database, zone: FixedOffset) -> NotesToSend {
        let sending = db.notes_to_send_in(Utc::now(), &zone).unwrap();
        for day in &sending.days {
            let sha = self.write(day);
            db.note_day_was_sent(day, &sha).unwrap();
        }
        let device = db.note_device().unwrap().unwrap();
        let path = readme_path(&device.folder);
        if !db.note_files().unwrap().contains_key(&path) {
            let text = render_readme(&device.name).unwrap();
            let sha = sha(&text);
            self.files.insert(path.clone(), text);
            db.keep_note_file(&FileHere { path, sha }).unwrap();
        }
        sending
    }

    fn round(&mut self, db: &mut Database) -> Vec<BroughtIn> {
        let brought = self.bring_in(db);
        self.send(db, east(0));
        brought
    }

    /// Every day's file with its folder.
    fn days(&self) -> Vec<(&str, DayNotes)> {
        let days = self.files.iter().filter(|(path, _)| path.contains("/20"));
        days.map(|(path, text)| (path.split('/').nth(1).unwrap(), parse(text).unwrap()))
            .collect()
    }

    fn has_words(&self, words: &str) -> bool {
        self.files.values().any(|text| text.contains(words))
    }
}

fn database() -> Database {
    Database::in_memory().unwrap()
}

fn folder(db: &Database) -> String {
    db.note_device().unwrap().unwrap().folder
}

/// The whole database again, as a copied data folder has it.
fn copy_of(db: &Database) -> Database {
    let mut copy = database();
    rusqlite::backup::Backup::new(&db.conn, &mut copy.conn)
        .unwrap()
        .run_to_completion(100, std::time::Duration::ZERO, None)
        .unwrap();
    copy
}

// ---------------------------------------------------------------------------
// Bringing in
// ---------------------------------------------------------------------------

#[test]
fn a_note_follows_what_its_device_does_with_it() {
    let mut db = database();
    let mut first = note("tx_1", "Call the plumber");
    first.summary = Some("Errand".into());
    let brought = from_phone(&mut db, vec![first.clone(), note("tx_2", "Milk")], &[]);
    assert_eq!((brought.new, brought.changed, brought.removed), (2, 0, 0));
    assert_eq!(words(&db), ["tx_1 Call the plumber", "tx_2 Milk"]);
    assert_eq!(shown(&db)[0].2.as_deref(), Some(UNNAMED));
    // The view has the same name for a folder without a row.
    db.conn.execute("DELETE FROM note_devices", []).unwrap();
    assert_eq!(shown(&db)[0].2.as_deref(), Some(UNNAMED));
    let kept = db.note_files().unwrap();
    assert_eq!(kept[&file(PHONE, "").path], "sha");

    // Read again: nothing.
    let again = from_phone(&mut db, vec![first.clone(), note("tx_2", "Milk")], &[]);
    assert_eq!(again, BroughtIn::default());

    let newer = rev(2, note("tx_1", "Call the electrician today"));
    let brought = from_phone(&mut db, vec![newer], &[]);
    assert_eq!((brought.new, brought.changed), (0, 1));
    // Without its summary now, counted here, and the other note stays though
    // the file no longer has it.
    assert_eq!(words(&db), ["tx_1 Call the electrician today", "tx_2 Milk"]);
    let (summary, count): (Option<String>, u32) = db
        .conn
        .query_row(
            "SELECT analysis, word_count FROM all_entries WHERE id = 'tx_1'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!((summary, count), (None, 4));

    // An older file, or one changed by hand on GitHub.
    let by_hand = rev(2, note("tx_1", "Pay somebody"));
    for note in [first, by_hand] {
        assert_eq!(from_phone(&mut db, vec![note], &[]), BroughtIn::default());
    }
    assert_eq!(words(&db)[0], "tx_1 Call the electrician today");
}

#[test]
fn a_removed_line_wins_for_good_in_any_folder() {
    let mut db = database();
    from_phone(&mut db, vec![note("tx_1", "secret")], &[]);
    let there = day_of(vec![], &["tx_1", "tx_later"]);
    let brought = db.bring_in(&file(OTHER, "a"), &there).unwrap();
    assert_eq!(brought.removed, 1, "one of them was never here");
    assert!(shown(&db).is_empty());
    let newest = rev(u32::MAX, note("tx_1", "secret"));
    let brought = from_phone(&mut db, vec![newest, note("tx_later", "secret")], &[]);
    assert_eq!(brought, BroughtIn::default());
    assert!(shown(&db).is_empty());
    assert_eq!(state(&db, "tx_1").unwrap().2, "");
    // Hidden here first, then removed there: the stronger one stays.
    from_phone(&mut db, vec![note("tx_2", "two")], &[]);
    db.hide_device_note("tx_2").unwrap();
    assert_eq!(from_phone(&mut db, vec![], &["tx_2"]).removed, 0);
    assert_eq!(state(&db, "tx_2").unwrap().0, "removed");
}

#[test]
fn the_same_note_in_two_folders_goes_by_its_rev() {
    let mut db = database();
    db.bring_in_device_name(
        &FileHere {
            path: readme_path(OTHER),
            sha: "r".into(),
        },
        "Laptop",
    )
    .unwrap();
    from_phone(&mut db, vec![note("tx_1", "first")], &[]);
    let same = day_of(vec![note("tx_1", "second")], &[]);
    db.bring_in(&file(OTHER, "a"), &same).unwrap();
    assert_eq!(words(&db), ["tx_1 first"]);
    let higher = day_of(vec![rev(3, note("tx_1", "third"))], &[]);
    db.bring_in(&file(OTHER, "b"), &higher).unwrap();
    let expected = ("tx_1".into(), "third".into(), Some("Laptop".into()));
    assert_eq!(shown(&db), [expected]);
    from_phone(&mut db, vec![rev(2, note("tx_1", "late"))], &[]);
    assert_eq!(words(&db), ["tx_1 third"]);
}

#[test]
fn nothing_from_a_file_touches_an_own_entry() {
    let mut db = database();
    save(&db, "tx_note", "mine");
    let mut dictation = own("tx_said", "said");
    dictation.is_note = false;
    db.save_note_transcript(&dictation).unwrap();
    let before = db.list_recent_transcripts(10).unwrap();
    let hostile = vec![
        rev(9, note("tx_note", "theirs")),
        rev(9, note("tx_said", "theirs")),
    ];
    let brought = from_phone(&mut db, hostile, &[]);
    assert_eq!((brought.new, brought.changed), (0, 0), "nobody sees them");
    assert_eq!(words(&db), ["tx_note mine", "tx_said said"]);
    let brought = from_phone(&mut db, vec![], &["tx_note", "tx_said"]);
    assert_eq!(brought.removed, 0);
    assert_eq!(db.list_recent_transcripts(10).unwrap(), before);
    assert_eq!(words(&db), ["tx_note mine", "tx_said said"]);
    // The note was deleted for good elsewhere, so it lives here only.
    assert_eq!(db.notes_to_send(Utc::now()).unwrap(), Default::default());
}

#[test]
fn what_was_taken_off_this_pc_stays_off() {
    let mut db = database();
    let phone = || vec![note("tx_1", "one"), note("tx_2", "two")];
    from_phone(&mut db, phone(), &[]);
    save(&db, "tx_own", "mine");
    let mut dictation = own("tx_said", "said");
    dictation.is_note = false;
    db.save_note_transcript(&dictation).unwrap();

    db.hide_device_note("tx_1").unwrap();
    db.clear_transcript_history().unwrap();
    assert_eq!(words(&db), ["tx_2 two", "tx_own mine"]);
    db.clear_notes().unwrap();
    assert!(shown(&db).is_empty());
    for id in ["tx_1", "tx_2"] {
        assert_eq!(state(&db, id).unwrap(), ("hidden".into(), 1, String::new()));
    }
    let newer = phone().into_iter().map(|note| rev(2, note)).collect();
    assert_eq!(from_phone(&mut db, newer, &[]), BroughtIn::default());
    assert!(shown(&db).is_empty());
    assert_eq!(state(&db, "tx_1").unwrap(), ("hidden".into(), 2, "".into()));
    // None of it is a deletion.
    assert_eq!(db.notes_to_send(Utc::now()).unwrap(), Default::default());
}

#[test]
fn a_clear_leaves_what_was_made_since_the_user_agreed() {
    let mut db = database();
    let now = Utc::now();
    let mut before = note("tx_1", "before");
    before.made = now - Duration::minutes(9);
    let mut since = note("tx_2", "since");
    since.made = now - Duration::minutes(1);
    let mut later = note("tx_3", "by a wrong clock");
    later.made = now + Duration::days(3);
    from_phone(&mut db, vec![before, since, later], &[]);
    db.clear_confirmed(true, now - Duration::minutes(5))
        .unwrap();
    assert_eq!(words(&db), ["tx_2 since"]);
}

#[test]
fn the_age_limit_is_for_imported_notes_too() {
    let mut db = database();
    let aged = |id: &str, days| NoteEntry {
        made: Utc::now() - Duration::days(days),
        ..note(id, "words")
    };
    from_phone(&mut db, vec![aged("tx_1", 5), aged("tx_2", 20)], &[]);
    keep_notes_for(&mut db, Some(30));
    let brought = from_phone(&mut db, vec![aged("tx_3", 31), aged("tx_4", 29)], &[]);
    assert_eq!((brought.new, brought.too_old), (1, 1));
    assert_eq!(state(&db, "tx_3"), None);
    db.enforce_notes_retention(None).unwrap();
    assert_eq!(shown(&db).len(), 3);
    db.enforce_notes_retention(Some(10)).unwrap();
    assert_eq!(words(&db), ["tx_1 words"]);
    assert_eq!(state(&db, "tx_2").unwrap().0, "hidden");
}

#[test]
fn a_longer_limit_brings_in_what_was_too_old() {
    let mut pc = database();
    let mut laptop = database();
    let mut repo = Repo::default();
    let mut old = own("tx_1", "old");
    old.created_at = Utc::now() - Duration::days(60);
    pc.save_note_transcript(&old).unwrap();
    save(&laptop, "tx_2", "mine");
    laptop
        .conn
        .execute(
            "UPDATE transcripts SET created_at = ?1",
            [Utc::now().to_rfc3339()],
        )
        .unwrap();
    repo.round(&mut pc);
    keep_notes_for(&mut laptop, Some(30));
    assert_eq!(repo.round(&mut laptop)[0].too_old, 1);
    // Not read again while the limit is the same, or shorter.
    assert!(repo.round(&mut laptop).is_empty());
    keep_notes_for(&mut laptop, Some(7));
    assert!(repo.round(&mut laptop).is_empty());
    keep_notes_for(&mut laptop, Some(90));
    let brought = repo.round(&mut laptop);
    assert_eq!((brought.len(), brought[0].new), (1, 1));
    keep_notes_for(&mut laptop, None);
    assert_eq!(repo.round(&mut laptop), [BroughtIn::default()]);
    assert_eq!(words(&laptop), ["tx_1 old", "tx_2 mine"]);
}

#[test]
fn there_is_room_for_so_many_devices_and_notes() {
    let mut db = database();
    for at in 0..MAX_DEVICES {
        let folder = format!("phone-{at:08}");
        let notes = day_of(vec![note(&format!("tx_{at}"), "words")], &[]);
        let brought = db.bring_in(&file(&folder, "a"), &notes).unwrap();
        assert_eq!((brought.new, brought.no_room), (1, 0));
    }
    let more = day_of(vec![note("tx_more", "words")], &["tx_0"]);
    let brought = db.bring_in(&file(OTHER, "a"), &more).unwrap();
    // A deletion counts even so: it takes nothing and must not be missed.
    assert_eq!((brought.new, brought.no_room, brought.removed), (0, 1, 1));
    assert_eq!(state(&db, "tx_more"), None);
    // It isn't read again and again.
    assert!(db.note_files().unwrap().contains_key(&file(OTHER, "").path));

    let db = database();
    let notes: Vec<_> = (0..5).map(|at| note(&format!("tx_{at}"), "a")).collect();
    let some = day_of(notes[..2].to_vec(), &[]);
    db.bring_in_up_to(&file(PHONE, "a"), &some, 3).unwrap();
    let newer: Vec<_> = notes.into_iter().map(|note| rev(2, note)).collect();
    let all = day_of(newer, &[]);
    let brought = db.bring_in_up_to(&file(PHONE, "b"), &all, 3).unwrap();
    assert_eq!((brought.new, brought.changed, brought.no_room), (1, 2, 2));
    // What left the list makes room.
    db.hide_device_note("tx_0").unwrap();
    let brought = db.bring_in_up_to(&file(PHONE, "c"), &all, 3).unwrap();
    assert_eq!((brought.new, brought.no_room), (1, 1));
}

#[test]
fn a_file_is_brought_in_whole_or_not_at_all() {
    let mut db = database();
    db.conn
        .execute_batch(
            "CREATE TRIGGER fail BEFORE INSERT ON device_notes WHEN NEW.id = 'tx_2'
             BEGIN SELECT RAISE(ABORT, 'stopped'); END",
        )
        .unwrap();
    let notes = day_of(vec![note("tx_1", "one"), note("tx_2", "two")], &["tx_0"]);
    assert!(db.bring_in(&file(PHONE, "a"), &notes).is_err());
    assert!(shown(&db).is_empty());
    assert_eq!(state(&db, "tx_0"), None);
    assert!(db.note_files().unwrap().is_empty());
    db.conn.execute_batch("DROP TRIGGER fail").unwrap();
    assert_eq!(db.bring_in(&file(PHONE, "a"), &notes).unwrap().new, 2);

    let odd = FileHere {
        path: "notes/../x.md".into(),
        sha: "a".into(),
    };
    assert!(db.bring_in(&odd, &notes).is_err());
    assert!(db.bring_in_device_name(&file(PHONE, "a"), "Phone").is_err());
}

/// The view is what assistants will read, and "Today only" leaves out what
/// is `combined`, because such an entry can hold older words.
#[test]
fn an_origin_nobody_knows_never_looks_safer_than_it_is() {
    let mut db = database();
    let line = |id: &str, from: &str| {
        format!(
            "<!-- note {{\"id\":\"{id}\",\"made\":\"{NOON}\",\"rev\":1{from}}} -->\n\
             **12:00 PM**\n\nwords\n\n"
        )
    };
    let text = [
        "<!-- scribe-notes {\"format\":1} -->\n# December 28, 2026\n\n".to_string(),
        line("tx_assistant", ",\"from\":\"assistant\""),
        line("tx_combined", ",\"from\":\"combined\""),
        line("tx_missing", ""),
        line("tx_newer", ",\"from\":\"meeting\""),
        line("tx_odd", ",\"from\":7"),
        line("tx_spoken", ",\"from\":\"spoken\""),
    ]
    .concat();
    let notes = parse(&text).unwrap();
    assert_eq!((notes.notes.len(), notes.unread), (6, 0));
    db.bring_in(&file(PHONE, "a"), &notes).unwrap();
    // As in `Access::readable`.
    let safe = |db: &Database| -> Vec<String> {
        db.conn
            .prepare("SELECT id FROM all_entries WHERE origin IS NOT 'combined' ORDER BY id")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Sql<_>>()
            .unwrap()
    };
    assert_eq!(safe(&db), ["tx_assistant", "tx_spoken"]);
    db.conn
        .execute(
            "UPDATE device_notes SET origin = 'later' WHERE id = 'tx_spoken'",
            [],
        )
        .unwrap();
    assert_eq!(safe(&db), ["tx_assistant"]);

    // Later words can't make a note newer, nor a joined or unknown one spoken.
    let mut newer = rev(2, note("tx_combined", "older words"));
    newer.made = utc("2026-12-29T12:00:00Z");
    let missing = rev(2, note("tx_missing", "older words"));
    from_phone(&mut db, vec![newer, missing], &[]);
    let mut unknown = rev(2, note("tx_assistant", "older words"));
    unknown.from = None;
    from_phone(&mut db, vec![unknown], &[]);
    assert!(safe(&db).is_empty());
    let made: String = db
        .conn
        .query_row(
            "SELECT created_at FROM all_entries WHERE id = 'tx_combined'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(made, utc(NOON).to_rfc3339());
}

// ---------------------------------------------------------------------------
// Sending
// ---------------------------------------------------------------------------

#[test]
fn a_change_is_sent_once_with_the_next_rev() {
    let mut db = database();
    let now = Utc::now();
    save(&db, "tx_1", "one");
    let mut summed = own("tx_2", "two");
    summed.created_at = utc("2026-12-30T12:00:00Z");
    db.save_note_transcript(&summed).unwrap();
    let mut dictation = own("tx_said", "said");
    dictation.is_note = false;
    db.save_note_transcript(&dictation).unwrap();

    let revs = |sending: &NotesToSend| -> Vec<(String, u32)> {
        let notes = sending.days.iter().flat_map(|day| &day.notes);
        notes.map(|note| (note.id.clone(), note.rev)).collect()
    };
    let first = db.notes_to_send(now).unwrap();
    assert_eq!(revs(&first), [("tx_2".into(), 1), ("tx_1".into(), 1)]);
    let expected = format!("notes/{}/2026-12/2026-12-30.md", folder(&db));
    assert_eq!(first.days[0].path, expected);
    // It stopped before anything was sent: the same again.
    assert_eq!(db.notes_to_send(now).unwrap(), first);
    for day in &first.days {
        db.note_day_was_sent(day, "a").unwrap();
    }
    assert_eq!(db.notes_to_send(now).unwrap(), Default::default());

    db.update_transcript("tx_1", "one more").unwrap();
    db.save_note_analysis("tx_2", "a summary", "model").unwrap();
    let second = db.notes_to_send(now).unwrap();
    assert_eq!(revs(&second), [("tx_2".into(), 2), ("tx_1".into(), 2)]);
    assert_eq!(
        second.days[0].notes[0].summary.as_deref(),
        Some("a summary")
    );
    for day in &second.days {
        db.note_day_was_sent(day, "b").unwrap();
    }
    // Words that a file can't hold otherwise are no change.
    db.update_transcript("tx_1", "one more\r\n").unwrap();
    assert_eq!(db.notes_to_send(now).unwrap(), Default::default());
}

#[test]
fn a_rev_never_overflows() {
    let mut db = database();
    let mut repo = Repo::default();
    save(&db, "tx_1", "one");
    repo.round(&mut db);
    let theirs = day_of(vec![rev(u32::MAX, note("tx_1", "theirs"))], &[]);
    db.bring_in(&file(PHONE, "a"), &theirs).unwrap();
    assert_eq!(db.notes_to_send(Utc::now()).unwrap(), Default::default());
    db.update_transcript("tx_1", "edited").unwrap();
    let last = NotesToSend {
        days: vec![],
        unsent: vec![UnsentNote {
            id: "tx_1".into(),
            why: NotSent::LastRev,
        }],
    };
    assert_eq!(db.notes_to_send(Utc::now()).unwrap(), last);
    // It can still be deleted everywhere.
    db.delete_transcript("tx_1").unwrap();
    let sending = db.notes_to_send(Utc::now()).unwrap();
    assert_eq!(sending.days[0].removed, ["tx_1"]);
}

#[test]
fn a_note_that_cannot_be_written_is_named() {
    let mut db = database();
    let (first, second) = ("a".repeat(MAX_TEXT_BYTES), "b".repeat(MAX_TEXT_BYTES));
    save(&db, "tx_1", &first);
    save(&db, "tx_2", &second);
    save(&db, "tx_3", "fits");
    let mut empty = own("tx_4", "-");
    empty.text = "\u{7}".into();
    db.save_note_transcript(&empty).unwrap();
    save(&db, "odd id", "words");
    let sending = db.notes_to_send(Utc::now()).unwrap();
    let mut unsent: Vec<_> = sending
        .unsent
        .iter()
        .map(|note| (note.id.as_str(), note.why))
        .collect();
    unsent.sort_by_key(|(id, _)| *id);
    assert_eq!(unsent.len(), 3);
    assert_eq!(unsent[0], ("odd id", NotSent::Unfit(Unfit::Id)));
    assert_eq!(unsent[1].1, NotSent::DayFull);
    assert_eq!(unsent[2], ("tx_4", NotSent::Unfit(Unfit::NoWords)));
    let day = &sending.days[0];
    assert_eq!(day.notes.len(), 2);
    let text = render(day.day, &day.over(&DayNotes::default()));
    assert!(text.len() <= MAX_FILE_BYTES);
    // Once the rest is there, only the names come again.
    db.note_day_was_sent(day, "a").unwrap();
    let again = db.notes_to_send(Utc::now()).unwrap();
    assert!(again.days.is_empty());
    assert_eq!(again.unsent.len(), 3);
}

#[test]
fn a_note_held_for_an_assistant_waits() {
    let mut db = database();
    let now = utc(NOON);
    let mut held = own("tx_1", "an assistant's");
    held.origin = Some(TranscriptOrigin::Assistant);
    held.saved_by = Some("Claude".into());
    db.save_held_note(&held, now + Duration::minutes(10))
        .unwrap();
    assert_eq!(db.notes_to_send(now).unwrap(), Default::default());
    let later = now + Duration::minutes(10);
    let sending = db.notes_to_send(later).unwrap();
    let sent = &sending.days[0].notes[0];
    assert_eq!(sent.from, Some(TranscriptOrigin::Assistant));
    assert_eq!(sent.saved_by.as_deref(), Some("Claude"));

    // Undone while it waited: nothing about it goes to GitHub.
    held.id = "tx_2".into();
    db.save_held_note(&held, Utc::now() + Duration::minutes(10))
        .unwrap();
    db.delete_transcript("tx_2").unwrap();
    let sending = db.notes_to_send(Utc::now()).unwrap();
    assert!(sending.days[0].removed.is_empty());
}

#[test]
fn the_file_and_the_time_never_change_again() {
    let mut db = database();
    let mut repo = Repo::default();
    // 11 PM on the 27th in New York; the note doesn't say where it was made.
    let mut late = own("tx_1", "late");
    late.created_at = utc("2026-12-28T04:00:00Z");
    db.save_note_transcript(&late).unwrap();
    let mut told = late.clone();
    told.id = "tx_2".into();
    told.utc_offset_minutes = Some(60);
    db.save_note_transcript(&told).unwrap();
    let (new_york, tokyo) = (east(-5 * 60), east(9 * 60));
    let days = |sending: NotesToSend| -> Vec<(String, Vec<Option<i32>>)> {
        let days = sending.days.into_iter();
        days.map(|day| {
            let offsets = day.notes.iter().map(|note| note.offset).collect();
            (day.day.to_string(), offsets)
        })
        .collect()
    };
    let first = [
        ("2026-12-28".to_string(), vec![Some(60)]),
        ("2026-12-27".to_string(), vec![Some(-300)]),
    ];
    assert_eq!(days(repo.send(&mut db, new_york)), first);
    db.update_transcript("tx_1", "edited in Tokyo").unwrap();
    assert_eq!(days(repo.send(&mut db, tokyo)), first[1..]);
    // Also when a restored export says another time.
    let mut restored = db.get_transcript_by_id("tx_1").unwrap().unwrap();
    restored.created_at = utc("2026-12-20T12:00:00Z");
    restored.text = "restored".into();
    db.restore_transcripts(&[restored], true).unwrap();
    assert_eq!(days(repo.send(&mut db, tokyo)), first[1..]);
    db.delete_transcript("tx_1").unwrap();
    let sending = repo.send(&mut db, tokyo);
    assert_eq!(sending.days[0].day.to_string(), "2026-12-27");
    assert_eq!(sending.days[0].removed, ["tx_1"]);
    assert!(!repo.has_words("restored"));
}

// ---------------------------------------------------------------------------
// Deleting
// ---------------------------------------------------------------------------

#[test]
fn a_deletion_and_its_mark_are_one() {
    let db = database();
    save(&db, "tx_1", "one");
    db.conn
        .execute_batch(
            "CREATE TRIGGER fail BEFORE INSERT ON sent_notes
             BEGIN SELECT RAISE(ABORT, 'stopped'); END",
        )
        .unwrap();
    assert!(db.delete_transcript("tx_1").is_err());
    assert!(db.get_transcript_by_id("tx_1").unwrap().is_some());
    db.conn
        .execute_batch(
            "DROP TRIGGER fail;
             CREATE TRIGGER fail BEFORE DELETE ON transcripts
             BEGIN SELECT RAISE(ABORT, 'stopped'); END",
        )
        .unwrap();
    assert!(db.delete_transcript("tx_1").is_err());
    let marks: u32 = db
        .conn
        .query_row("SELECT COUNT(*) FROM sent_notes", [], |row| row.get(0))
        .unwrap();
    assert_eq!(marks, 0);
}

/// Nothing is shared yet when the note is deleted, and a copy of this data
/// folder sent it.
#[test]
fn a_note_deleted_before_sharing_goes_from_the_others_too() {
    let mut db = database();
    let mut repo = Repo::default();
    save(&db, "tx_1", "in both");
    save(&db, "tx_2", "in both too");
    let mut other = copy_of(&db);
    db.delete_transcript("tx_1").unwrap();
    // Nobody is known to have it, so there is nothing to say about it.
    let sending = copy_of(&db).notes_to_send(Utc::now()).unwrap();
    assert!(sending.days[0].removed.is_empty());

    repo.round(&mut other);
    repo.round(&mut db);
    assert_eq!(words(&db), ["tx_2 in both too"]);
    let own_folder = folder(&db);
    let mine: Vec<_> = repo
        .days()
        .into_iter()
        .filter(|(folder, _)| *folder == own_folder)
        .collect();
    assert_eq!(mine[0].1.removed, ["tx_1"]);
    assert!(mine[0].1.notes.is_empty(), "the other folder holds it");
    let mut third = database();
    repo.round(&mut third);
    assert_eq!(words(&third), ["tx_2 in both too"]);
}

#[test]
fn a_note_deleted_while_its_file_is_on_the_way_goes_after_it() {
    let mut db = database();
    let mut repo = Repo::default();
    save(&db, "tx_1", "one");
    let sending = db.notes_to_send(Utc::now()).unwrap();
    let sha = repo.write(&sending.days[0]);
    db.delete_transcript("tx_1").unwrap();
    db.note_day_was_sent(&sending.days[0], &sha).unwrap();
    repo.send(&mut db, east(0));
    assert!(!repo.has_words("one"));
    assert_eq!(repo.days()[0].1.removed, ["tx_1"]);
    assert_eq!(db.notes_to_send(Utc::now()).unwrap(), Default::default());
}

#[test]
fn a_deleted_note_never_comes_back() {
    let mut pc = database();
    let mut laptop = database();
    let mut repo = Repo::default();
    save(&pc, "tx_1", "secret");
    save(&pc, "tx_2", "stays");
    repo.round(&mut pc);
    let old = repo.clone();
    let export = pc.get_transcript_by_id("tx_1").unwrap().unwrap();
    assert_eq!(repo.round(&mut laptop)[0].new, 2);
    pc.delete_transcript("tx_1").unwrap();
    repo.round(&mut pc);
    assert!(!repo.has_words("secret"));
    assert_eq!(repo.round(&mut laptop)[0].removed, 1);
    assert_eq!(words(&laptop), ["tx_2 stays"]);

    // An old version of the file, and one the laptop never kept.
    old.bring_in(&mut laptop);
    assert_eq!(words(&laptop), ["tx_2 stays"]);
    // Restored from an export it lives on this PC only, edited or not.
    pc.restore_transcripts(&[export], true).unwrap();
    pc.update_transcript("tx_1", "secret again").unwrap();
    repo.round(&mut pc);
    assert_eq!(words(&pc), ["tx_1 secret again", "tx_2 stays"]);
    assert!(!repo.has_words("secret"));
    pc.delete_transcript("tx_1").unwrap();
    repo.round(&mut pc);
    repo.round(&mut laptop);
    assert_eq!(words(&pc), words(&laptop));
}

/// To the other devices a note made a dictation is a deleted one. Made a note
/// again it is one they have never seen.
#[test]
fn a_note_made_a_dictation_goes_from_the_others() {
    let mut pc = database();
    let mut laptop = database();
    let mut repo = Repo::default();
    save(&pc, "tx_1", "a thought");
    save(&pc, "tx_2", "stays");
    repo.round(&mut pc);
    repo.round(&mut laptop);
    assert_eq!(words(&laptop).len(), 2);

    pc.set_kind("tx_1", false).unwrap();
    repo.round(&mut pc);
    assert!(!repo.has_words("a thought"));
    repo.round(&mut laptop);
    assert_eq!(words(&laptop), ["tx_2 stays"]);
    assert_eq!(words(&pc), ["tx_1 a thought", "tx_2 stays"]);

    let again = pc.set_kind("tx_1", true).unwrap();
    assert_ne!(again.id, "tx_1");
    repo.round(&mut pc);
    repo.round(&mut laptop);
    assert_eq!(words(&pc).len(), 2);
    assert_eq!(words(&laptop), words(&pc));
}

/// While nobody was told of either change there is nothing to say, and it
/// keeps its id.
#[test]
fn a_kind_changed_back_before_a_sync_is_no_change() {
    let mut db = database();
    let mut repo = Repo::default();
    save(&db, "tx_1", "a thought");
    db.set_kind("tx_1", false).unwrap();
    assert_eq!(db.set_kind("tx_1", true).unwrap().id, "tx_1");
    repo.round(&mut db);
    assert!(repo.has_words("a thought"));
    assert!(repo.days()[0].1.removed.is_empty());
}

/// A dictation is never sent, also when it was a note as its file was made.
#[test]
fn a_note_made_a_dictation_while_its_file_is_on_the_way_goes_after_it() {
    let mut db = database();
    let mut repo = Repo::default();
    save(&db, "tx_1", "one");
    let sending = db.notes_to_send(Utc::now()).unwrap();
    let sha = repo.write(&sending.days[0]);
    db.set_kind("tx_1", false).unwrap();
    db.note_day_was_sent(&sending.days[0], &sha).unwrap();
    repo.send(&mut db, east(0));
    assert!(!repo.has_words("one"));
    assert_eq!(repo.days()[0].1.removed, ["tx_1"]);
    assert_eq!(words(&db), ["tx_1 one"]);
}

#[test]
fn clearing_and_age_limits_leave_the_notes_in_the_repository() {
    let mut pc = database();
    let mut laptop = database();
    let mut repo = Repo::default();
    save(&pc, "tx_1", "cleared");
    save(&pc, "tx_2", "cleared too");
    repo.round(&mut pc);
    repo.round(&mut laptop);
    pc.clear_notes().unwrap();
    save(&pc, "tx_3", "new on the same day");
    repo.round(&mut pc);
    repo.round(&mut laptop);
    assert_eq!(shown(&pc).len(), 1);
    assert_eq!(shown(&laptop).len(), 3);
    pc.enforce_notes_retention(Some(0)).unwrap();
    assert!(shown(&pc).is_empty());
    repo.round(&mut pc);
    repo.round(&mut laptop);
    assert_eq!(shown(&laptop).len(), 3);
    assert!(repo.days().iter().all(|(_, day)| day.removed.is_empty()));
}

// ---------------------------------------------------------------------------
// Rounds
// ---------------------------------------------------------------------------

#[test]
fn a_file_changed_by_hand_gets_this_devices_words_back() {
    let mut pc = database();
    let mut repo = Repo::default();
    save(&pc, "tx_1", "right words");
    save(&pc, "tx_2", "others");
    repo.round(&mut pc);
    let folder_before = folder(&pc);
    let path = repo.files.keys().find(|path| path.contains("/20")).cloned();
    let path = path.unwrap();
    let by_hand = repo.files[&path].replace("right words", "wrong words");
    repo.files.insert(path.clone(), by_hand);
    // The laptop sees those words first.
    let mut laptop = database();
    repo.round(&mut laptop);
    assert_eq!(words(&laptop)[0], "tx_1 wrong words");
    repo.round(&mut pc);
    repo.round(&mut laptop);
    assert_eq!(words(&laptop), words(&pc));
    assert_eq!(words(&pc)[0], "tx_1 right words");
    assert_eq!(folder(&pc), folder_before);

    // A note cut out, and then the whole folder deleted.
    let day = parse(&repo.files[&path]).unwrap();
    let less = day_of(day.notes[..1].to_vec(), &[]);
    let date = utc(NOON).date_naive();
    let whole = repo.files.insert(path.clone(), render(date, &less));
    repo.round(&mut laptop);
    assert_eq!(shown(&laptop).len(), 2);
    repo.round(&mut pc);
    assert_eq!(repo.files.get(&path), whole.as_ref());
    repo.files.retain(|path, _| !path.contains(&folder_before));
    repo.round(&mut laptop);
    assert_eq!(shown(&laptop).len(), 2);
    repo.round(&mut pc);
    assert_eq!(repo.files.get(&path), whole.as_ref());
    assert!(repo.files.contains_key(&readme_path(&folder_before)));

    // A new note written by hand comes in, though it looks like a copy's.
    let line = "<!-- note {\"id\":\"tx_3\",\"made\":\"2026-12-28T13:00:00Z\",\"rev\":1} -->\n\nby hand\n\n";
    repo.files.get_mut(&path).unwrap().push_str(line);
    repo.round(&mut laptop);
    repo.round(&mut pc);
    assert_eq!(words(&pc)[2], "tx_3 by hand");
    assert_eq!(words(&laptop), words(&pc));
}

#[test]
fn a_crash_at_any_point_of_sending_ends_the_same() {
    let start = |repo: &mut Repo| {
        let mut pc = database();
        save(&pc, "tx_1", "one");
        save(&pc, "tx_2", "two");
        repo.round(&mut pc);
        pc.update_transcript("tx_1", "edited").unwrap();
        pc.delete_transcript("tx_2").unwrap();
        pc
    };
    let end = |repo: &Repo| -> Vec<DayNotes> {
        let days = repo.days().into_iter();
        days.map(|(_, day)| day).collect()
    };
    let mut repo = Repo::default();
    let mut pc = start(&mut repo);
    repo.round(&mut pc);
    let expected = end(&repo);
    for written in [false, true] {
        let mut repo = Repo::default();
        let mut pc = start(&mut repo);
        repo.bring_in(&mut pc);
        let sending = pc.notes_to_send_in(Utc::now(), &east(0)).unwrap();
        if written {
            repo.write(&sending.days[0]);
        }
        let folder_before = folder(&pc);
        repo.round(&mut pc);
        assert_eq!(end(&repo), expected, "written: {written}");
        assert_eq!(folder(&pc), folder_before);
        assert_eq!(repo.round(&mut pc), []);
        assert_eq!(pc.notes_to_send(Utc::now()).unwrap(), Default::default());
    }
}

/// The data folder was copied to a second PC, and both live on.
#[test]
fn a_copy_that_lives_on_beside_the_original_gets_its_own_folder() {
    let mut pc = database();
    let mut repo = Repo::default();
    for id in ["tx_1", "tx_2", "tx_3", "tx_4"] {
        save(&pc, id, "before the copy");
    }
    repo.round(&mut pc);
    pc.clear_notes().unwrap();
    for id in ["tx_1", "tx_2", "tx_3"] {
        save(&pc, id, "before the copy");
    }
    let mut copy = copy_of(&pc);
    assert_eq!(pc.note_device().unwrap(), copy.note_device().unwrap());

    save(&pc, "tx_a", "on the PC");
    save(&copy, "tx_b", "on the copy");
    pc.delete_transcript("tx_1").unwrap();
    copy.update_transcript("tx_2", "edited on the copy")
        .unwrap();
    repo.round(&mut pc);
    let moved = repo.round(&mut copy);
    let moved: Vec<_> = moved.into_iter().filter_map(|b| b.moved_to).collect();
    assert_eq!(moved.len(), 1);
    assert_eq!(moved[0].name, "PC 2");
    assert_eq!(copy.note_device().unwrap().unwrap(), moved[0]);
    for _ in 0..2 {
        for db in [&mut pc, &mut copy] {
            assert!(repo.round(db).iter().all(|b| b.moved_to.is_none()));
        }
    }
    assert_eq!(pc.note_device().unwrap().unwrap().name, "PC");

    // What the other made is there, by its name. A deletion takes nothing
    // from the other's own notes, and an own note shows its own words.
    let on_pc = shown(&pc);
    let on_copy = shown(&copy);
    let of = |shown: &[(String, String, Option<String>)], id: &str| {
        shown.iter().find(|(it, ..)| it == id).cloned()
    };
    let at = |id: &str, text: &str, device: Option<&str>| {
        Some((id.to_string(), text.to_string(), device.map(str::to_string)))
    };
    assert_eq!(of(&on_pc, "tx_b"), at("tx_b", "on the copy", Some("PC 2")));
    assert_eq!(of(&on_copy, "tx_a"), at("tx_a", "on the PC", Some("PC")));
    assert_eq!(of(&on_pc, "tx_1"), None);
    assert!(of(&on_copy, "tx_1").is_some());
    assert_eq!((on_pc.len(), on_copy.len()), (4, 5));
    // tx_4 was cleared before the copy was made.
    assert!(of(&on_pc, "tx_4").is_none() && of(&on_copy, "tx_4").is_none());

    // A third device has each note once, the edited one with its new words.
    let mut laptop = database();
    repo.round(&mut laptop);
    let expected = [
        "tx_2 edited on the copy",
        "tx_3 before the copy",
        "tx_4 before the copy",
        "tx_a on the PC",
        "tx_b on the copy",
    ];
    assert_eq!(words(&laptop), expected);
    // What the PC's folder holds is not written again by the copy.
    let copies = folder(&copy);
    let in_copy = repo.days().into_iter().find(|(it, _)| *it == copies);
    let ids: Vec<_> = in_copy.unwrap().1.notes.into_iter().map(|n| n.id).collect();
    assert_eq!(ids, ["tx_2", "tx_b"]);
}

/// The same PC from an old backup of its data folder: it knows less than its
/// own folder on GitHub.
#[test]
fn a_restored_data_folder_gets_back_what_it_lost() {
    let mut pc = database();
    let mut repo = Repo::default();
    save(&pc, "tx_1", "first words");
    save(&pc, "tx_2", "deleted later");
    repo.round(&mut pc);
    let mut restored = copy_of(&pc);
    pc.update_transcript("tx_1", "better words").unwrap();
    pc.delete_transcript("tx_2").unwrap();
    save(&pc, "tx_3", "made since");
    repo.round(&mut pc);
    drop(pc);

    repo.round(&mut restored);
    repo.round(&mut restored);
    assert_eq!(restored.note_device().unwrap().unwrap().name, "PC 2");
    // Its own notes are as they were; nothing old is sent over the new.
    let expected = ["tx_1 first words", "tx_2 deleted later", "tx_3 made since"];
    assert_eq!(words(&restored), expected);
    let mut laptop = database();
    repo.round(&mut laptop);
    assert_eq!(words(&laptop), ["tx_1 better words", "tx_3 made since"]);
    // An edit here is above what the old folder holds.
    restored.update_transcript("tx_1", "best words").unwrap();
    repo.round(&mut restored);
    repo.round(&mut laptop);
    assert_eq!(words(&laptop)[0], "tx_1 best words");
}

#[test]
fn another_repository_gets_everything_of_this_device() {
    let mut pc = database();
    let mut first = Repo::default();
    save(&pc, "tx_1", "one");
    save(&pc, "tx_2", "two");
    first.round(&mut pc);
    // The copy leaves the notes in the old folder, which only the first
    // repository has.
    let mut copy = copy_of(&pc);
    save(&pc, "tx_3", "three");
    first.round(&mut pc);
    first.round(&mut copy);
    pc.note_commit_was_seen("abc").unwrap();
    pc.begin_note_round(0).unwrap();
    assert_eq!(pc.seen_note_commit().unwrap().as_deref(), Some("abc"));

    let mut second = Repo {
        id: 7,
        ..Repo::default()
    };
    second.round(&mut copy);
    assert_eq!(copy.seen_note_commit().unwrap(), None);
    let notes: Vec<_> = second
        .days()
        .into_iter()
        .flat_map(|(_, day)| day.notes)
        .map(|note| note.id)
        .collect();
    assert_eq!(notes, ["tx_1", "tx_2"]);
    assert_eq!(shown(&copy).len(), 3, "what came from the first stays");
}

#[test]
fn a_device_has_a_name_of_its_own() {
    let mut db = database();
    assert_eq!(db.note_device().unwrap(), None);
    let readme = |folder: &str| FileHere {
        path: readme_path(folder),
        sha: "a".into(),
    };
    db.bring_in_device_name(&readme(OTHER), "pc").unwrap();
    db.bring_in_device_name(&readme(PHONE), "PC 2").unwrap();
    let device = db.ensure_note_device().unwrap();
    assert_eq!(device.name, "PC 3");
    assert!(valid_folder(&device.folder) && device.folder.starts_with("pc-"));
    assert_eq!(db.ensure_note_device().unwrap(), device);

    db.keep_note_file(&readme(&device.folder)).unwrap();
    assert!(db.rename_note_device(" \n ").is_err());
    let renamed = db.rename_note_device(" Desk\nupstairs ").unwrap();
    assert_eq!(renamed.name, "Desk upstairs");
    assert_eq!(renamed.folder, device.folder);
    let own = readme_path(&device.folder);
    assert!(!db.note_files().unwrap().contains_key(&own));
    // Its own file with another name is not as it should be.
    let theirs = readme(&device.folder);
    db.bring_in_device_name(&theirs, "PC").unwrap();
    assert!(!db.note_files().unwrap().contains_key(&own));
    db.bring_in_device_name(&theirs, "Desk upstairs").unwrap();
    assert!(db.note_files().unwrap().contains_key(&own));

    let long = "x".repeat(MAX_NAME_CHARACTERS);
    db.bring_in_device_name(&readme("phone-aaaaaaaa"), &long)
        .unwrap();
    let free = free_name(&db.conn, &long).unwrap();
    assert_eq!(free, format!("{} 2", "x".repeat(MAX_NAME_CHARACTERS - 2)));
    // App settings are kept apart.
    let settings = db.get_settings().unwrap();
    db.save_settings(&settings).unwrap();
    assert_eq!(db.note_device().unwrap().unwrap(), renamed);
}

/// Three devices do things in any order, with rounds in between. In the end
/// they show the same, and nothing that was deleted.
#[test]
fn devices_end_up_the_same_whatever_happens() {
    for seed in 1..=12_u64 {
        let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut random = |below: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % below as u64) as usize
        };
        let mut repo = Repo::default();
        let mut devices = [database(), database(), database()];
        let mut alive: Vec<BTreeMap<String, String>> = vec![BTreeMap::new(); 3];
        for step in 0..60 {
            let at = random(3);
            let db = &mut devices[at];
            let picked = |random: usize| alive[at].keys().nth(random).cloned();
            match random(7) {
                0 | 1 => {
                    let mut new = own(&format!("tx_{step}"), &format!("words {step}"));
                    new.created_at -= Duration::hours(random(72) as i64);
                    db.save_note_transcript(&new).unwrap();
                    alive[at].insert(new.id, new.text);
                }
                2 => {
                    if let Some(id) = picked(random(8)) {
                        let text = format!("edited {step}");
                        db.update_transcript(&id, &text).unwrap();
                        alive[at].insert(id, text);
                    }
                }
                3 => {
                    if let Some(id) = picked(random(8)) {
                        db.delete_transcript(&id).unwrap();
                        alive[at].remove(&id);
                    }
                }
                4 => {
                    // Made a dictation and a note again, with a sync between
                    // or not.
                    if let Some(id) = picked(random(8)) {
                        db.set_kind(&id, false).unwrap();
                        if random(2) == 0 {
                            repo.round(db);
                        }
                        let again = db.set_kind(&id, true).unwrap();
                        alive[at].remove(&id);
                        alive[at].insert(again.id, again.text);
                    }
                }
                5 => {
                    // It stops half way.
                    repo.bring_in(db);
                    let sending = db.notes_to_send(Utc::now()).unwrap();
                    if let Some(day) = sending.days.first() {
                        repo.write(day);
                    }
                }
                _ => drop(repo.round(db)),
            }
        }
        for _ in 0..2 {
            for db in &mut devices {
                repo.round(db);
            }
        }
        let mut expected: Vec<String> = alive
            .iter()
            .flatten()
            .map(|(id, text)| format!("{id} {text}"))
            .collect();
        expected.sort();
        for db in &devices {
            assert_eq!(words(db), expected, "seed {seed}");
            assert_eq!(db.note_device().unwrap().unwrap().folder.len(), 11);
        }
        let names: HashSet<String> = devices.iter().map(folder).collect();
        assert_eq!(names.len(), 3);
    }
}

// ---------------------------------------------------------------------------
// Time
// ---------------------------------------------------------------------------

#[test]
fn a_year_of_notes_is_brought_in() {
    // Not on disk, where the time is mostly the disk's.
    let mut db = database();
    let text = "Some words of a note that somebody spoke. ".repeat(6);
    let began = Instant::now();
    let mut brought = 0;
    for day in 0..365 {
        let made = utc(NOON) - Duration::days(day);
        let notes: Vec<_> = (0..10)
            .map(|at| NoteEntry {
                made,
                ..note(&format!("tx_{day}_{at}"), &text)
            })
            .collect();
        let file = FileHere {
            path: path_of(PHONE, &notes[0]),
            sha: "a".into(),
        };
        brought += db.bring_in(&file, &day_of(notes, &[])).unwrap().new;
    }
    // `cargo test -- --nocapture` tells.
    println!("365 files with 3,650 notes: {:?}", began.elapsed());
    assert_eq!(brought, 3650);
}

/// The newest page of History's Notes tab must not read every note first.
#[test]
fn the_newest_page_is_read_by_the_indexes() {
    let db = database();
    db.conn
        .execute_batch(
            "BEGIN;
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 10000)
             INSERT INTO transcripts (id, text, created_at, word_count, character_count, is_note)
             SELECT 'tx_own' || i, 'words of my own',
                    strftime('%Y-%m-%dT%H:%M:%S+00:00', 1790000000 - i * 600, 'unixepoch'), 4, 15, 1
             FROM n;
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 10000)
             INSERT INTO device_notes
                 (id, folder, rev, state, text, created_at, word_count, character_count)
             SELECT 'tx_other' || i, 'phone-7hd2mw4c', 1, 'shown', 'words of the phone',
                    strftime('%Y-%m-%dT%H:%M:%S+00:00', 1790000300 - i * 600, 'unixepoch'), 4, 18
             FROM n;
             COMMIT;",
        )
        .unwrap();
    let page = "SELECT * FROM all_entries WHERE is_note = 1 ORDER BY created_at DESC LIMIT 50";
    let plan: Vec<String> = db
        .conn
        .prepare(&format!("EXPLAIN QUERY PLAN {page}"))
        .unwrap()
        .query_map([], |row| row.get(3))
        .unwrap()
        .collect::<Sql<_>>()
        .unwrap();
    println!("{plan:#?}");
    let began = Instant::now();
    let rows = db
        .conn
        .prepare(page)
        .unwrap()
        .query_map([], |row| row.get::<_, Option<String>>("device"))
        .unwrap()
        .collect::<Sql<Vec<_>>>()
        .unwrap();
    println!("The newest page of 20,000: {:?}", began.elapsed());
    assert_eq!(rows.len(), 50);
    assert_eq!(rows.iter().flatten().count(), 25);
    for round in ["first", "next"] {
        let began = Instant::now();
        let sending = db.notes_to_send_in(Utc::now(), &east(0)).unwrap();
        println!(
            "The {round} look at 10,000 own notes: {:?}",
            began.elapsed()
        );
        for day in &sending.days {
            let file = FileHere {
                path: day.path.clone(),
                sha: "a".into(),
            };
            db.keep_note_file(&file).unwrap();
        }
    }
    let plan = plan.join("\n");
    assert!(!plan.contains("TEMP B-TREE"), "{plan}");
    assert!(plan.contains("idx_transcripts_created_at"), "{plan}");
    assert!(plan.contains("device_notes_created_at"), "{plan}");
}
