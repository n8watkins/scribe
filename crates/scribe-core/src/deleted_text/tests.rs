//! Every way of deleting text, through Scribe's own code, and then a look at
//! the bytes of the database's files. Made-up words in a temporary folder.

use std::path::Path;

use chrono::{Duration as Days, Utc};

use super::*;
use crate::{
    core::{test_core::TestCore, Core},
    data_hygiene,
    db::{Database, OlderEntries},
    settings_store,
    transcript::Transcript,
};

/// What is deleted is written with these letters and what stays with the
/// others, so any run of them in a file is a scrap of deleted text.
const GONE: &[u8] = b"qxzjvk";
const STAYS: &[u8] = b"abcdefghilmnoprstuwy";
/// The shortest run that counts: no id, date or setting has one.
const SCRAP: usize = 5;

/// A small generator of its own, so a run can be repeated.
struct Rng(u64);

impl Rng {
    fn next(&mut self, below: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) % below as u64) as usize
    }

    fn text(&mut self, letters: &[u8]) -> String {
        let words = [3, 10, 25, 60, 200][self.next(5)];
        let word = |rng: &mut Self| -> String {
            (0..9 + rng.next(6))
                .map(|_| letters[rng.next(letters.len())] as char)
                .collect()
        };
        (0..words).map(|_| word(self)).collect::<Vec<_>>().join(" ")
    }

    fn entry(&mut self, letters: &[u8]) -> Transcript {
        Transcript::new_last_buffer(self.text(letters), None, None, None).unwrap()
    }
}

/// Scraps of deleted text in the database, its log and its journal.
fn scraps(data: &Path) -> Vec<(&'static str, usize)> {
    [
        "scribe.sqlite3",
        "scribe.sqlite3-wal",
        "scribe.sqlite3-journal",
    ]
    .into_iter()
    .filter_map(|name| {
        let bytes = std::fs::read(data.join(name)).ok()?;
        let found = bytes
            .split(|byte| !GONE.contains(byte))
            .filter(|run| run.len() >= SCRAP)
            .count();
        (found > 0).then_some((name, found))
    })
    .collect()
}

struct History {
    test: TestCore,
    rng: Rng,
    doomed: Vec<String>,
}

impl History {
    /// 2,000 entries, a fifth of them (`doomed`) in the letters that go, and
    /// then 900 edits, as a person's own corrections make.
    fn new(seed: u64, notes: bool, days_old: i64) -> Self {
        let test = TestCore::new();
        let mut rng = Rng(seed);
        let mut entries = Vec::new();
        let mut doomed = Vec::new();
        for n in 0..2000 {
            let goes = rng.next(5) == 0;
            let mut entry = rng.entry(if goes { GONE } else { STAYS });
            entry.is_note = goes && notes;
            let age = if goes { days_old } else { 0 };
            entry.created_at = Utc::now() - Days::days(age) - Days::seconds(4000 - n);
            if goes {
                doomed.push(entry.id.clone());
            }
            entries.push(entry);
        }
        let core = &test.core;
        for some in entries.chunks(50) {
            let mut db = core.backend().db().unwrap();
            db.restore_transcripts(some, false).unwrap();
        }
        for _ in 0..900 {
            let id = &entries[rng.next(entries.len())].id;
            let text = rng.text(if doomed.contains(id) { GONE } else { STAYS });
            data_hygiene::update_transcript(core, id, &text).unwrap();
        }
        Self { test, rng, doomed }
    }

    fn core(&self) -> &Core {
        &self.test.core
    }

    fn scraps(&self) -> Vec<(&'static str, usize)> {
        scraps(&self.core().backend().dirs().data_dir)
    }

    fn nothing_is_left(self, what: &str) {
        self.core().backend().db().unwrap().clean_up().finish();
        let left = self.scraps();
        assert!(
            left.is_empty(),
            "{what}: scraps of deleted text in {left:?}"
        );
        self.core().shutdown();
    }
}

#[test]
fn one_entry_after_another() {
    for seed in 0..6 {
        let history = History::new(seed, false, 0);
        for id in &history.doomed {
            data_hygiene::delete_transcript(history.core(), id).unwrap();
        }
        history.nothing_is_left(&format!("deleting one by one, {seed}"));
    }
}

#[test]
fn several_entries() {
    let history = History::new(10, false, 0);
    data_hygiene::delete_transcripts(history.core(), &history.doomed).unwrap();
    history.nothing_is_left("deleting several");
}

#[test]
fn clear_notes() {
    let history = History::new(11, true, 0);
    data_hygiene::clear_notes(history.core().backend()).unwrap();
    history.nothing_is_left("Clear notes");
}

#[test]
fn clear_history() {
    let history = History::new(12, false, 0);
    // What stays has to be a note.
    for id in ids_that_stay(&history) {
        data_hygiene::set_kind(history.core(), &id, true).unwrap();
    }
    data_hygiene::clear_history(history.core().backend()).unwrap();
    history.nothing_is_left("Clear history");
}

fn ids_that_stay(history: &History) -> Vec<String> {
    let db = history.core().backend().db().unwrap();
    let mut ids: Vec<String> = db
        .list_recent_transcripts(100_000)
        .unwrap()
        .into_iter()
        .map(|entry| entry.id)
        .collect();
    ids.retain(|id| !history.doomed.contains(id));
    ids.truncate(300);
    ids
}

#[test]
fn a_shorter_timer() {
    for notes in [false, true] {
        let history = History::new(13, notes, 40);
        let timer = if notes {
            "notesRetentionDays"
        } else {
            "historyRetentionDays"
        };
        let patch = serde_json::json!({ timer: 30 });
        settings_store::patch_settings_now(history.core(), patch.as_object().unwrap()).unwrap();
        history.nothing_is_left(&format!("a timer, notes {notes}"));
    }
}

#[test]
fn an_edit_that_replaces_the_words() {
    let mut history = History::new(14, false, 0);
    for id in history.doomed.clone() {
        let text = history.rng.text(STAYS);
        data_hygiene::update_transcript(history.core(), &id, &text).unwrap();
    }
    history.nothing_is_left("edits");
}

#[test]
fn a_restore_that_replaces_the_words() {
    let mut history = History::new(16, false, 0);
    let ids = history.doomed.clone();
    let entries: Vec<Transcript> = ids
        .into_iter()
        .map(|id| Transcript {
            id,
            ..history.rng.entry(STAYS)
        })
        .collect();
    data_hygiene::restore_backup(history.core(), &entries, true, OlderEntries::KeepForever)
        .unwrap();
    history.nothing_is_left("a restore");
}

#[test]
fn clearing_the_last_transcript() {
    let mut history = History::new(15, false, 0);
    data_hygiene::delete_transcripts(history.core(), &history.doomed).unwrap();
    let last = history.rng.entry(GONE);
    {
        let db = history.core().backend().db().unwrap();
        db.save_last_transcript_with_history(&last, false).unwrap();
    }
    data_hygiene::clear_last_transcript(history.core().backend()).unwrap();
    history.nothing_is_left("clearing the last transcript");
}

/// The Last Transcript Buffer has a copy of the newest dictation.
#[test]
fn the_last_dictation_is_gone_from_the_buffer_too() {
    for edited in [false, true] {
        let test = TestCore::new();
        let mut rng = Rng(20);
        let state = test.core.backend();
        let last = rng.entry(GONE);
        state.db().unwrap().save_last_transcript(&last).unwrap();
        let left = if edited {
            let text = rng.text(STAYS);
            data_hygiene::update_transcript(&test.core, &last.id, &text).unwrap();
            Some(text)
        } else {
            data_hygiene::delete_transcript(&test.core, &last.id).unwrap();
            None
        };
        // What "Paste last transcript" pastes.
        let pasted = state.last_transcript().unwrap().map(|last| last.text);
        assert_eq!(pasted, left);
        state.db().unwrap().clean_up().finish();
        assert_eq!(scraps(&state.dirs().data_dir), [], "edited: {edited}");
        test.core.shutdown();
    }
}

/// With "Keep history" off the buffer has the only copy, which the next
/// dictation replaces.
#[test]
fn a_dictation_that_is_in_no_history_goes_with_the_next_one() {
    let test = TestCore::new();
    let mut rng = Rng(21);
    let state = test.core.backend();
    for letters in [GONE, STAYS] {
        let entry = rng.entry(letters);
        let db = state.db().unwrap();
        db.save_last_transcript_with_history(&entry, false).unwrap();
    }
    state.db().unwrap().clean_up().finish();
    assert_eq!(scraps(&state.dirs().data_dir), []);
    test.core.shutdown();
}

/// Versions before this one left the old words of an edited entry in the
/// buffer. The dictation that replaces them stays, also with History off.
#[test]
fn a_dictation_after_an_old_edit_is_kept() {
    let test = TestCore::new();
    let mut rng = Rng(28);
    let state = test.core.backend();
    let (old, next) = (rng.entry(GONE), rng.entry(STAYS));
    let db = state.db().unwrap();
    db.save_last_transcript(&old).unwrap();
    db.conn
        .execute("UPDATE transcripts SET text = 'other words'", [])
        .unwrap();
    db.save_last_transcript_with_history(&next, false).unwrap();
    assert_eq!(db.get_last_transcript().unwrap().unwrap().id, next.id);
    db.clean_up().finish();
    drop(db);
    assert_eq!(scraps(&state.dirs().data_dir), []);
    test.core.shutdown();
}

fn rebuilt(db: &Database) -> usize {
    db.clean_up().shared.rebuilt.load(Ordering::Relaxed)
}

fn is_marked(db: &Database) -> bool {
    read_mark(&db.conn).unwrap().as_deref() != Some("")
}

fn due(db: &Database) -> Option<Duration> {
    let due = lock(&db.clean_up().shared.plan).due;
    due.map(|due| due - Instant::now())
}

/// Nothing is rebuilt for a dictation, a note, an edit that changes no word
/// or a timer with nothing to delete; many deletes are one rebuild.
#[test]
fn it_runs_only_when_text_went() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::open(dir.path().join("scribe.sqlite3")).unwrap();
    let mut rng = Rng(22);
    let mut ids = Vec::new();
    for _ in 0..20 {
        let entry = rng.entry(GONE);
        db.save_last_transcript(&entry).unwrap();
        db.update_transcript(&entry.id, &entry.text).unwrap();
        ids.push(entry.id);
    }
    db.save_note_transcript(&rng.entry(GONE)).unwrap();
    db.save_note_analysis(&ids[0], "in short", "a model")
        .unwrap();
    db.enforce_history_retention(Some(1)).unwrap();
    db.delete_transcript("tx_none").unwrap();
    assert!(!is_marked(&db) && due(&db).is_none());

    // Other words can wait a while, a delete does not.
    db.update_transcript(&ids[0], "other words").unwrap();
    assert!(is_marked(&db));
    assert!(due(&db).unwrap() > TextRemoved::OnRequest.wait());
    for id in &ids {
        db.delete_transcript(id).unwrap();
    }
    assert!(due(&db).unwrap() <= TextRemoved::OnRequest.wait());
    assert_eq!(rebuilt(&db), 0);
    db.clean_up().finish();
    assert_eq!(rebuilt(&db), 1);
}

/// A crash or a quit before the clean-up, and a database from a version that
/// had none.
#[test]
fn a_start_takes_up_what_is_left() {
    for from_before in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scribe.sqlite3");
        let mut rng = Rng(23);
        // Something else has the file open, so closing it empties no log.
        let other;
        {
            let db = Database::open(&path).unwrap();
            other = Connection::open(&path).unwrap();
            let entry = rng.entry(GONE);
            db.save_last_transcript(&entry).unwrap();
            read_mark(&other).unwrap();
            db.delete_transcript(&entry.id).unwrap();
            if from_before {
                db.conn
                    .execute("DELETE FROM settings WHERE key = ?1", [MARK_KEY])
                    .unwrap();
            }
        }
        assert_ne!(scraps(dir.path()), []);
        let db = Database::open(&path).unwrap();
        assert!(due(&db).unwrap() <= AFTER_START);
        db.clean_up().finish();
        assert_eq!(scraps(dir.path()), []);
        drop((db, other));
        // And then there is nothing to do.
        assert_eq!(due(&Database::open(&path).unwrap()), None);
    }
}

/// A full disk leaves the mark, but not the log, which has the most.
#[test]
fn a_full_disk_is_tried_again() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::open(dir.path().join("scribe.sqlite3")).unwrap();
    let entry = Rng(24).entry(GONE);
    db.save_last_transcript(&entry).unwrap();
    db.delete_transcript(&entry.id).unwrap();
    let shared = &db.clean_up().shared;
    *lock(&shared.room) = Some(SPARE_ROOM - 1);
    assert!(matches!(shared.clean(), Ended::Failed(_)));
    assert!(is_marked(&db));
    assert_eq!(scraps(dir.path()), []);

    // SQLite itself says so, in the middle of it.
    *lock(&shared.room) = None;
    let conn = shared.open().unwrap();
    conn.pragma_update(None, "max_page_count", 1).unwrap();
    let full = conn
        .execute_batch("CREATE TABLE more (some); INSERT INTO more VALUES (zeroblob(1000000));");
    assert_eq!(
        Ended::from(&full.unwrap_err()),
        Ended::Failed("DiskFull".into())
    );
    drop(conn);

    assert_eq!(shared.clean(), Ended::Done);
    assert!(!is_marked(&db));
}

/// What is deleted while the file is rebuilt needs a clean-up of its own.
#[test]
fn a_delete_during_a_clean_up_is_not_forgotten() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::open(dir.path().join("scribe.sqlite3")).unwrap();
    let mut rng = Rng(25);
    for round in 0..40 {
        let entry = rng.entry(GONE);
        db.save_last_transcript(&entry).unwrap();
        db.delete_transcript(&entry.id).unwrap();
        db.clean_up().now();
        std::thread::sleep(Duration::from_millis(round % 8));
    }
    db.clean_up().finish();
    assert_eq!(scraps(dir.path()), []);
}

/// Dictations saved, and hotkeys counted, all the while the file is being
/// rebuilt: none fails, and none waits as long as a rebuild takes.
#[test]
fn a_save_stops_a_clean_up() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Database::open(dir.path().join("scribe.sqlite3")).unwrap();
    let mut rng = Rng(26);
    let entries: Vec<_> = (0..20_000).map(|_| rng.entry(STAYS)).collect();
    db.restore_transcripts(&entries, false).unwrap();
    db.delete_transcript(&entries[0].id).unwrap();
    let mut stopped = 0;
    let mut longest = Duration::ZERO;
    for round in 0..25 {
        db.clean_up().now();
        std::thread::sleep(Duration::from_millis(5 + 7 * round));
        let running = lock(&db.clean_up().shared.running).is_some();
        let began = Instant::now();
        db.save_last_transcript(&rng.entry(STAYS)).unwrap();
        // Reads the settings first and then writes, in one transaction.
        db.restore_transcripts(&[rng.entry(STAYS)], false).unwrap();
        longest = longest.max(began.elapsed());
        stopped += usize::from(running);
        if !is_marked(&db) {
            crate::deleted_text::mark(&db.conn).unwrap();
        }
    }
    println!("{stopped} stopped, the longest save {longest:?}");
    assert!(stopped > 0);
    assert!(longest < BUSY_TIMEOUT, "{longest:?}");
    db.clean_up().finish();
}

/// How long a clean-up takes, and a save during one, for the pull request:
/// `cargo test --release -p scribe-core --lib how_long -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement"]
fn how_long_it_takes() {
    for count in [1_000, 20_000, 100_000] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scribe.sqlite3");
        let mut db = Database::open(&path).unwrap();
        let mut rng = Rng(27);
        let entries: Vec<_> = (0..count).map(|_| rng.entry(STAYS)).collect();
        db.restore_transcripts(&entries, false).unwrap();
        let shared = db.clean_up().shared.clone();

        db.delete_transcript(&entries[0].id).unwrap();
        let began = Instant::now();
        let conn = shared.open().unwrap();
        conn.execute_batch("VACUUM").unwrap();
        let vacuum = began.elapsed();
        assert!(shared.empty_log(&conn).unwrap());
        let whole = began.elapsed();
        drop(conn);
        let size = std::fs::metadata(&path).unwrap().len() / 1_000_000;

        // A save at 40 moments of one.
        let mut saves = Vec::new();
        for moment in 0..40 {
            mark(&db.conn).unwrap();
            let theirs = shared.clone();
            let cleaning = std::thread::spawn(move || theirs.clean());
            std::thread::sleep(whole * moment / 40);
            let began = Instant::now();
            db.save_last_transcript(&rng.entry(STAYS)).unwrap();
            saves.push(began.elapsed());
            cleaning.join().unwrap();
        }
        saves.sort();
        println!(
            "{count} entries, {size} MB: VACUUM {vacuum:?}, with the log {whole:?}; \
             a save during it: median {:?}, longest {:?}",
            saves[saves.len() / 2],
            saves[saves.len() - 1]
        );
    }
}
