use std::collections::HashSet;

use super::*;
use crate::local_day::test_zones::{east, pacific, utc};

const NOON: &str = "2026-12-28T12:00:00Z";

fn entry_at(id: &str, at: &str, text: &str) -> Transcript {
    let mut entry = Transcript::new_last_buffer(text, None, None, None).unwrap();
    entry.id = id.to_string();
    entry.created_at = utc(at);
    entry
}

fn note_at(id: &str, at: &str, text: &str) -> Transcript {
    Transcript {
        is_note: true,
        ..entry_at(id, at, text)
    }
}

fn from(entry: Transcript, origin: TranscriptOrigin) -> Transcript {
    Transcript {
        origin: Some(origin),
        ..entry
    }
}

fn save(db: &Database, entry: &Transcript) {
    // It inserts whatever kind it is given.
    db.save_note_transcript(entry).unwrap();
}

/// A connected assistant's key, with these levels.
fn connected(db: &Database, dictations: Level, notes: Level) -> String {
    let (assistant, key) = db.add_assistant("Claude", utc(NOON)).unwrap();
    db.set_assistant_levels(&assistant.id, dictations, notes)
        .unwrap();
    key
}

fn search(limit: u32) -> Search {
    Search {
        limit,
        ..Search::default()
    }
}

fn ids(page: &Page) -> Vec<&str> {
    page.entries.iter().map(|entry| entry.id.as_str()).collect()
}

fn day(text: &str) -> Option<NaiveDate> {
    Some(text.parse().unwrap())
}

#[test]
fn a_new_assistant_has_a_key_that_scribe_can_only_recognize() {
    let db = Database::in_memory().unwrap();
    let (assistant, key) = db.add_assistant("  Claude Code ", utc(NOON)).unwrap();
    assert_eq!(assistant.name, "Claude Code");
    assert_eq!(
        (assistant.dictations, assistant.notes),
        (Level::Today, Level::Today)
    );
    let random = key.strip_prefix("scribe_").unwrap();
    assert_eq!(URL_SAFE_NO_PAD.decode(random).unwrap().len(), 32);
    assert_eq!(
        db.assistant_by_key(&key).unwrap(),
        Some(assistant.clone()),
        "found by its key as it was made"
    );
    assert_eq!(db.assistants().unwrap(), [assistant]);

    // Nothing in the database gives the key away.
    let stored: String = db
        .conn
        .query_row(
            "SELECT id || name || key_hash || dictations || notes || created_at FROM assistants",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(!stored.contains(random), "{stored}");
    assert!(stored.contains(&hash_of(&key)), "{stored}");

    let keys: HashSet<_> = (0..50).map(|_| new_key()).collect();
    assert_eq!(keys.len(), 50);
}

#[test]
fn an_assistant_needs_a_name_that_fits_one_line() {
    let db = Database::in_memory().unwrap();
    for name in ["", "  ", "two\nlines", "x".repeat(61).as_str()] {
        let error = db.add_assistant(name, utc(NOON)).unwrap_err();
        assert_eq!(error.code, "invalid_assistant_name", "{name:?}");
    }
    db.add_assistant(&"é".repeat(60), utc(NOON)).unwrap();
}

/// Everything there is, whatever its age.
fn full_history() -> Database {
    let db = Database::in_memory().unwrap();
    save(
        &db,
        &entry_at("tx_old", "2026-01-02T08:00:00Z", "old words"),
    );
    save(
        &db,
        &entry_at("tx_new", "2026-12-28T08:00:00Z", "new words"),
    );
    save(&db, &note_at("tx_note", "2026-12-28T09:00:00Z", "a note"));
    db
}

#[test]
fn a_disconnected_or_unknown_key_reads_nothing() {
    let db = full_history();
    let key = connected(&db, Level::Everything, Level::Everything);
    let other = connected(&db, Level::Everything, Level::Everything);
    let access = |key: &str| db.assistant_access(key, utc(NOON), Utc).unwrap();
    let page = access(&key).unwrap().search(&search(10)).unwrap();
    assert_eq!(ids(&page), ["tx_note", "tx_new", "tx_old"]);
    let assistant = db.assistant_by_key(&key).unwrap().unwrap();

    for unknown in ["", "scribe_", &hash_of(&key), &key[..key.len() - 1]] {
        assert!(access(unknown).is_none(), "{unknown:?}");
    }

    let second = db.new_assistant_key(&assistant.id).unwrap();
    assert!(access(&key).is_none(), "the old key still works");
    assert_eq!(access(&second).unwrap().assistant(), &assistant);

    db.disconnect_assistant(&assistant.id, utc(NOON)).unwrap();
    assert!(access(&second).is_none(), "it reads after Disconnect");
    let hash: Option<String> = db
        .conn
        .query_row(
            "SELECT key_hash FROM assistants WHERE id = ?1",
            [&assistant.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(hash, None);
    // It stays in the list, and nothing brings it back.
    let mut all = db.assistants().unwrap().into_iter();
    let kept = all.find(|one| one.id == assistant.id).unwrap();
    assert_eq!(kept.disconnected_at, Some(utc(NOON)));
    for refused in [
        db.new_assistant_key(&assistant.id).map(drop),
        db.set_assistant_levels(&assistant.id, Level::Today, Level::Today),
        db.disconnect_assistant(&assistant.id, utc(NOON)),
        db.assistant_was_used(&assistant.id, utc(NOON)),
        db.new_assistant_key("nobody").map(drop),
    ] {
        assert_eq!(refused.unwrap_err().code, "assistant_not_connected");
    }
    // The others are not touched.
    let page = access(&other).unwrap().search(&search(10)).unwrap();
    assert_eq!(page.matching, 3);
}

#[test]
fn a_level_this_version_does_not_know_reads_as_off() {
    let db = full_history();
    let key = connected(&db, Level::Everything, Level::Everything);
    for unknown in ["last_week", "Everything", "", " today"] {
        db.conn
            .execute("UPDATE assistants SET dictations = ?1", [unknown])
            .unwrap();
        let access = db.assistant_access(&key, utc(NOON), Utc).unwrap().unwrap();
        assert_eq!(access.assistant().dictations, Level::Off, "{unknown:?}");
        assert_eq!(ids(&access.search(&search(10)).unwrap()), ["tx_note"]);
        assert_eq!(access.entry("tx_new").unwrap(), None);
        assert_eq!(access.stats().unwrap(), None);
    }
}

#[test]
fn each_level_is_for_its_own_kind_and_works_from_the_next_call() {
    let db = full_history();
    save(&db, &note_at("tx_old_note", "2026-02-02T08:00:00Z", "note"));
    let key = connected(&db, Level::Off, Level::Off);
    let assistant = db.assistant_by_key(&key).unwrap().unwrap();
    let (off, today, all) = (Level::Off, Level::Today, Level::Everything);
    for (dictations, notes, readable) in [
        (off, off, vec![]),
        (today, off, vec!["tx_new"]),
        (off, today, vec!["tx_note"]),
        (today, today, vec!["tx_note", "tx_new"]),
        (all, off, vec!["tx_new", "tx_old"]),
        (off, all, vec!["tx_note", "tx_old_note"]),
        (today, all, vec!["tx_note", "tx_new", "tx_old_note"]),
        (all, today, vec!["tx_note", "tx_new", "tx_old"]),
    ] {
        db.set_assistant_levels(&assistant.id, dictations, notes)
            .unwrap();
        let access = db.assistant_access(&key, utc(NOON), Utc).unwrap().unwrap();
        let page = access.search(&search(10)).unwrap();
        assert_eq!(ids(&page), readable, "{dictations:?}, {notes:?}");
        assert_eq!(page.matching as usize, readable.len());
        for id in ["tx_new", "tx_note", "tx_old", "tx_old_note"] {
            let entry = access.entry(id).unwrap();
            assert_eq!(entry.is_some(), readable.contains(&id), "{id}");
        }
        let saved = access.save_note("by an assistant").unwrap();
        assert_eq!(saved.is_some(), notes != off);
        if let Some(saved) = saved {
            db.delete_transcript(&saved.note.id).unwrap();
        }
    }
}

#[test]
fn first_and_last_use_are_kept() {
    let db = Database::in_memory().unwrap();
    let (assistant, key) = db.add_assistant("Codex", utc(NOON)).unwrap();
    let seen = || {
        let assistant = db.assistant_by_key(&key).unwrap().unwrap();
        (assistant.first_seen_at, assistant.last_used_at)
    };
    assert_eq!(seen(), (None, None));
    let (hello, first, second) = (
        utc("2026-12-28T12:01:00Z"),
        utc("2026-12-28T12:02:00Z"),
        utc("2026-12-28T12:03:00Z"),
    );
    db.assistant_was_seen(&assistant.id, hello).unwrap();
    assert_eq!(seen(), (Some(hello), None));
    db.assistant_was_used(&assistant.id, first).unwrap();
    db.assistant_was_seen(&assistant.id, second).unwrap();
    assert_eq!(seen(), (Some(hello), Some(first)));
    db.assistant_was_used(&assistant.id, second).unwrap();
    assert_eq!(seen(), (Some(hello), Some(second)));
}

#[test]
fn the_activity_list_is_newest_first_and_knows_which_notes_are_left() {
    let db = Database::in_memory().unwrap();
    let key = connected(&db, Level::Today, Level::Today);
    let access = db.assistant_access(&key, utc(NOON), Utc).unwrap().unwrap();
    let id = access.assistant().id.clone();
    let note = access.save_note("Site launch").unwrap().unwrap().note;
    db.add_assistant_activity(
        &id,
        utc(NOON),
        Action::ReadDictations,
        12,
        day("2026-12-28"),
        None,
    )
    .unwrap();
    let saved = db
        .add_assistant_activity(&id, utc(NOON), Action::SavedNote, 0, None, Some(&note.id))
        .unwrap();
    db.conn
        .execute(
            "INSERT INTO assistant_activity (assistant_id, at, action)
             VALUES (?1, '2026-12-28T12:00:01+00:00', 'from_the_future')",
            [&id],
        )
        .unwrap();

    let list = db.assistant_activity(10).unwrap();
    let actions: Vec<_> = list.iter().map(|line| line.action).collect();
    assert_eq!(actions, [Action::SavedNote, Action::ReadDictations]);
    assert_eq!(list[0].id, saved);
    assert_eq!(list[0].assistant_name, "Claude");
    assert_eq!(list[0].note_id, Some(note.id.clone()));
    assert_eq!(
        (list[1].entries, list[1].oldest_day),
        (12, day("2026-12-28"))
    );

    db.delete_transcript(&note.id).unwrap();
    db.disconnect_assistant(&id, utc(NOON)).unwrap();
    let list = db.assistant_activity(10).unwrap();
    assert_eq!(list[0].note_id, None);
    assert_eq!(list[0].assistant_name, "Claude");
}

#[test]
fn what_is_more_than_30_days_old_is_forgotten() {
    let db = Database::in_memory().unwrap();
    let add = |name: &str, disconnected: Option<&str>, used: &[&str]| {
        let (assistant, _) = db.add_assistant(name, utc("2026-01-01T00:00:00Z")).unwrap();
        for at in used {
            let read = Action::ReadDictations;
            db.add_assistant_activity(&assistant.id, utc(at), read, 1, None, None)
                .unwrap();
        }
        if let Some(at) = disconnected {
            db.disconnect_assistant(&assistant.id, utc(at)).unwrap();
        }
    };
    let (gone, kept) = ("2026-11-28T11:59:59Z", "2026-11-28T12:00:01Z");
    add("connected", None, &[gone, kept]);
    add("gone", Some(gone), &[gone]);
    add("kept", Some(kept), &[gone, kept]);

    db.forget_old_assistants(utc(NOON)).unwrap();

    let names = |mut names: Vec<String>| {
        names.sort();
        names
    };
    let assistants = db.assistants().unwrap();
    assert_eq!(
        names(assistants.into_iter().map(|one| one.name).collect()),
        ["connected", "kept"]
    );
    let activity = db.assistant_activity(10).unwrap();
    assert!(activity.iter().all(|line| line.at == utc(kept)));
    assert_eq!(
        names(
            activity
                .into_iter()
                .map(|line| line.assistant_name)
                .collect()
        ),
        ["connected", "kept"]
    );
    let lines: i64 = db
        .conn
        .query_row("SELECT COUNT(*) FROM assistant_activity", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(lines, 2);
}

/// The Words page says who suggested what.
#[test]
fn an_assistant_is_kept_while_its_suggestions_are_shown() {
    let db = Database::in_memory().unwrap();
    let (gone, kept) = ("2026-11-28T11:59:59Z", "2026-11-28T12:00:01Z");
    for (name, state, decided) in [
        ("still waits", "waiting", None),
        ("just decided", "approved", Some(kept)),
        ("long decided", "approved", Some(gone)),
    ] {
        let (assistant, _) = db.add_assistant(name, utc("2026-01-01T00:00:00Z")).unwrap();
        db.conn
            .execute(
                "INSERT INTO suggestions (id, heard, heard_key, written, source, assistant_id,
                                          state, created_at, decided_at)
                 VALUES (?1, ?1, ?1, 'x', 'assistant', ?2, ?3, ?4, ?5)",
                params![
                    name,
                    assistant.id,
                    state,
                    utc(gone).to_rfc3339(),
                    decided.map(|at| utc(at).to_rfc3339())
                ],
            )
            .unwrap();
        db.disconnect_assistant(&assistant.id, utc(gone)).unwrap();
    }
    db.forget_old_assistants(utc(NOON)).unwrap();
    let left = db.conn.query_row(
        "SELECT group_concat(name, ', ') FROM (SELECT name FROM assistants ORDER BY name)",
        [],
        |row| row.get::<_, String>(0),
    );
    assert_eq!(left.unwrap(), "just decided, still waits");
}

#[test]
fn a_search_finds_words_days_and_kinds() {
    let db = Database::in_memory().unwrap();
    let (combined, assistant) = (TranscriptOrigin::Combined, TranscriptOrigin::Assistant);
    for entry in [
        entry_at("tx_1", "2026-12-20T07:59:59.999Z", "100% of Nate Bulds"),
        entry_at("tx_2", "2026-12-20T08:00:00Z", "1000 of them"),
        note_at("tx_3", "2026-12-21T07:59:59.5Z", "nate bulds again"),
        from(
            entry_at("tx_4", "2026-12-21T08:00:00Z", "nate bulds, joined"),
            combined,
        ),
        from(
            note_at("tx_5", "2026-12-22T08:00:00Z", "about nate bulds"),
            assistant,
        ),
    ] {
        save(&db, &entry);
    }
    let key = connected(&db, Level::Everything, Level::Everything);
    // Its days begin at 8:00 UTC.
    let access = db
        .assistant_access(&key, utc(NOON), east(-8 * 60))
        .unwrap()
        .unwrap();
    let found = |wanted: Search| {
        let page = access.search(&wanted).unwrap();
        assert_eq!(page.matching as usize, page.entries.len(), "{wanted:?}");
        ids(&page).join(" ")
    };
    let words = |words: &str, kind| {
        found(Search {
            words: Some(words.into()),
            kind,
            ..search(50)
        })
    };
    assert_eq!(found(search(50)), "tx_3 tx_2 tx_1");
    assert_eq!(words("  nate bulds ", Kind::Spoken), "tx_3 tx_1");
    assert_eq!(words("nate bulds", Kind::Dictations), "tx_4 tx_1");
    assert_eq!(words("nate bulds", Kind::Notes), "tx_5 tx_3");
    assert_eq!(words("100%", Kind::Spoken), "tx_1");
    assert_eq!(words("  ", Kind::Spoken), "tx_3 tx_2 tx_1");

    let days = |from: &str, to: &str| {
        found(Search {
            from: (!from.is_empty()).then(|| from.parse().unwrap()),
            to: (!to.is_empty()).then(|| to.parse().unwrap()),
            ..search(50)
        })
    };
    assert_eq!(days("2026-12-20", "2026-12-20"), "tx_3 tx_2");
    assert_eq!(days("2026-12-20", ""), "tx_3 tx_2");
    assert_eq!(days("", "2026-12-19"), "tx_1");
    assert_eq!(days("2026-12-21", "2026-12-20"), "");
    assert_eq!(days("0001-01-01", "9999-12-31"), "tx_3 tx_2 tx_1");
    assert_eq!(days("9999-12-31", ""), "");

    let note = access.entry("tx_5").unwrap().unwrap();
    assert_eq!((note.is_note, note.origin), (true, Some(assistant)));
}

/// Follows a search to its last page.
fn pages<Z: TimeZone>(access: &Access<'_, Z>, mut search: Search) -> Vec<Page> {
    let mut pages = Vec::new();
    loop {
        let page = access.search(&search).unwrap();
        search.after = page.next.clone();
        pages.push(page);
        if search.after.is_none() {
            return pages;
        }
        assert!(pages.len() < 50, "it never ends");
    }
}

#[test]
fn the_pages_of_a_search_give_every_entry_once() {
    let db = Database::in_memory().unwrap();
    // Several share a time, and one is of the same second.
    for (id, at) in [
        ("tx_a", "2026-12-28T08:00:00Z"),
        ("tx_b", "2026-12-28T08:00:00Z"),
        ("tx_c", "2026-12-28T08:00:00Z"),
        ("tx_d", "2026-12-28T08:00:00.120Z"),
        ("tx_e", "2026-12-28T07:00:00Z"),
    ] {
        save(&db, &entry_at(id, at, "words"));
    }
    let key = connected(&db, Level::Today, Level::Today);
    let access = db.assistant_access(&key, utc(NOON), Utc).unwrap().unwrap();
    for limit in 1..=6 {
        let pages = pages(&access, search(limit));
        let given: Vec<_> = pages.iter().flat_map(ids).collect();
        assert_eq!(given, ["tx_d", "tx_c", "tx_b", "tx_a", "tx_e"], "{limit}");
        assert_eq!(pages.len(), 5_usize.div_ceil(limit as usize), "{limit}");
        assert!(pages.iter().all(|page| page.matching == 5));
    }

    // One that arrives or goes between two pages moves no other.
    let first = access.search(&search(2)).unwrap();
    save(&db, &entry_at("tx_f", "2026-12-28T09:00:00Z", "later"));
    db.delete_transcript("tx_c").unwrap();
    let after = first.next;
    let rest = access.search(&Search { after, ..search(9) }).unwrap();
    assert_eq!(ids(&rest), ["tx_b", "tx_a", "tx_e"]);
}

#[test]
fn a_page_holds_only_so_many_characters() {
    let db = Database::in_memory().unwrap();
    // Two bytes each: characters count, not bytes.
    let long: String = "é".repeat(PAGE_CHARACTERS * 2 + 10);
    let half = "x".repeat(PAGE_CHARACTERS / 2);
    for (id, at, text) in [
        ("tx_1", "2026-12-28T05:00:00Z", half.as_str()),
        ("tx_2", "2026-12-28T04:00:00Z", half.as_str()),
        ("tx_3", "2026-12-28T03:00:00Z", "short"),
        ("tx_4", "2026-12-28T02:00:00Z", long.as_str()),
        ("tx_5", "2026-12-28T01:00:00Z", "last"),
    ] {
        save(&db, &entry_at(id, at, text));
    }
    let key = connected(&db, Level::Today, Level::Today);
    let access = db.assistant_access(&key, utc(NOON), Utc).unwrap().unwrap();
    let pages = pages(&access, search(50));
    let shape: Vec<Vec<_>> = pages
        .iter()
        .map(|page| {
            let entries = page.entries.iter();
            entries
                .map(|entry| (&entry.id[3..], entry.text.chars().count(), entry.continues))
                .collect()
        })
        .collect();
    let (whole, part) = (PAGE_CHARACTERS / 2, PAGE_CHARACTERS);
    assert_eq!(
        shape,
        [
            vec![("1", whole, false), ("2", whole, false)],
            vec![("3", 5, false)],
            vec![("4", part, true)],
            vec![("4", part, true)],
            vec![("4", 10, false), ("5", 4, false)],
        ]
    );
    let again: String = pages[2..]
        .iter()
        .flat_map(|page| &page.entries)
        .filter(|entry| entry.id == "tx_4")
        .map(|entry| entry.text.as_str())
        .collect();
    assert_eq!(again, long);

    // Made shorter, or deleted, before its rest was asked for.
    let after = pages[2].next.clone();
    let rest = Search { after, ..search(9) };
    db.update_transcript("tx_4", "short now").unwrap();
    assert_eq!(ids(&access.search(&rest).unwrap()), ["tx_5"]);
    db.delete_transcript("tx_4").unwrap();
    assert_eq!(ids(&access.search(&rest).unwrap()), ["tx_5"]);
}

#[test]
fn stats_count_the_persons_own_words() {
    let db = Database::in_memory().unwrap();
    for entry in [
        entry_at("tx_1", "2026-12-28T01:00:00Z", "one two three"),
        note_at("tx_2", "2026-12-28T02:00:00Z", "four five"),
        from(
            note_at("tx_3", "2026-12-28T03:00:00Z", "not the person's"),
            TranscriptOrigin::Assistant,
        ),
        entry_at("tx_4", "2026-12-22T00:00:00Z", "six days ago"),
        entry_at("tx_5", "2026-12-21T23:59:59Z", "seven"),
        note_at("tx_6", "2026-01-01T00:00:00Z", "long ago"),
    ] {
        save(&db, &entry);
    }
    let count = |words, dictations| Count { words, dictations };
    let stats = |dictations, notes| {
        let key = connected(&db, dictations, notes);
        let access = db.assistant_access(&key, utc(NOON), Utc).unwrap().unwrap();
        access.stats().unwrap()
    };
    assert_eq!(stats(Level::Off, Level::Everything), None);
    let only_today = |today| Stats {
        today,
        last_7_days: None,
        all_time: None,
    };
    for (notes, today) in [
        (Level::Off, count(3, 1)),
        (Level::Today, count(5, 2)),
        (Level::Everything, count(5, 2)),
    ] {
        assert_eq!(stats(Level::Today, notes), Some(only_today(today)));
    }
    let all = |today, week, all| Stats {
        today,
        last_7_days: Some(week),
        all_time: Some(all),
    };
    assert_eq!(
        stats(Level::Everything, Level::Off),
        Some(all(count(3, 1), count(6, 2), count(7, 3)))
    );
    // Of the notes only today's, in every span.
    assert_eq!(
        stats(Level::Everything, Level::Today),
        Some(all(count(5, 2), count(8, 3), count(9, 4)))
    );
    assert_eq!(
        stats(Level::Everything, Level::Everything),
        Some(all(count(5, 2), count(8, 3), count(11, 5)))
    );
}

/// The answers to every read there is.
#[derive(PartialEq)]
struct Answers {
    stats: Option<Stats>,
    entries: Vec<Option<Entry>>,
    searches: Vec<Vec<Page>>,
}

/// Asks everything there is to ask, of `entries` (id and time) by name too.
fn every_answer<Z: TimeZone>(
    access: &Access<'_, Z>,
    entries: &[(String, String)],
    days: &[NaiveDate],
) -> Answers {
    let mut searches = Vec::new();
    let days: Vec<_> = days.iter().copied().map(Some).chain([None]).collect();
    for kind in [Kind::Spoken, Kind::Dictations, Kind::Notes] {
        for words in [None, Some("nate"), Some("older"), Some("nowhere")] {
            for (from, to) in days
                .iter()
                .flat_map(|from| days.iter().map(move |to| (*from, *to)))
            {
                for limit in [1, 50] {
                    let wanted = Search {
                        words: words.map(String::from),
                        from,
                        to,
                        kind,
                        limit,
                        after: None,
                    };
                    searches.push(pages(access, wanted));
                }
            }
        }
        // Pages that begin after, or in, any entry, also one it can't read.
        for (id, created_at) in entries {
            for characters in [None, Some(2)] {
                let after = Some(Position {
                    created_at: created_at.clone(),
                    id: id.clone(),
                    characters,
                });
                let wanted = Search {
                    kind,
                    after,
                    ..search(2)
                };
                searches.push(pages(access, wanted));
            }
        }
    }
    Answers {
        stats: access.stats().unwrap(),
        entries: entries
            .iter()
            .map(|(id, _)| access.entry(id).unwrap())
            .collect(),
        searches,
    }
}

/// Two histories that differ only in what is older than today give the same
/// answer to every read of an assistant at Today only.
fn nothing_older_shows<Z: TimeZone + Clone>(name: &str, now: &str, zone: Z, hours: i64) {
    let now = utc(now);
    let (first, end) = today_bounds(now, &zone);
    assert_eq!((end - first).num_hours(), hours, "{name}");
    let last = end - TimeDelta::nanoseconds(1);
    let at = |time: DateTime<Utc>| time.to_rfc3339();
    let long = "nate ".repeat(PAGE_CHARACTERS / 5 + 100);

    let today = [
        entry_at("tx_first", &at(first), "nate at the first instant"),
        note_at("tx_last", &at(last), "nate at the last instant"),
        entry_at("tx_long", &at(first + TimeDelta::hours(2)), &long),
        from(
            note_at("tx_saved", &at(first + TimeDelta::hours(4)), "nate saved"),
            TranscriptOrigin::Assistant,
        ),
    ];
    let just_before = first - TimeDelta::milliseconds(1);
    let older = [
        entry_at("tx_before", &at(just_before), "older nate"),
        note_at("tx_note_before", &at(just_before), "older note, nate"),
        entry_at("tx_second", &at(first - TimeDelta::seconds(1)), "older"),
        entry_at("tx_hours", &at(first - TimeDelta::hours(1)), &long),
        from(
            entry_at("tx_old_joined", &at(first - TimeDelta::hours(5)), "older"),
            TranscriptOrigin::Combined,
        ),
        from(
            note_at("tx_old_saved", &at(first - TimeDelta::days(1)), "older"),
            TranscriptOrigin::Assistant,
        ),
        entry_at("tx_older", "2026-01-01T00:00:00Z", "older nate"),
        // Made today, of words that may be older.
        from(
            entry_at("tx_joined", &at(first + TimeDelta::hours(3)), "older nate"),
            TranscriptOrigin::Combined,
        ),
    ];
    let unknown = entry_at("tx_never", &at(first), "never saved");
    let entries: Vec<_> = today
        .iter()
        .chain(&older)
        .chain([&unknown])
        .map(|entry| (entry.id.clone(), entry.created_at.to_rfc3339()))
        .collect();
    let local_today = now.with_timezone(&zone).date_naive();
    let days = [
        local_today - Days::new(300),
        local_today - Days::new(1),
        local_today,
    ];

    let without = Database::in_memory().unwrap();
    let with = Database::in_memory().unwrap();
    for entry in &today {
        save(&without, entry);
        save(&with, entry);
    }
    for entry in &older {
        save(&with, entry);
    }
    let answers = |db: &Database, dictations, notes| {
        let key = connected(db, dictations, notes);
        let access = db.assistant_access(&key, now, zone.clone()).unwrap();
        every_answer(&access.unwrap(), &entries, &days)
    };
    for (dictations, notes) in [
        (Level::Today, Level::Today),
        (Level::Today, Level::Off),
        (Level::Off, Level::Today),
    ] {
        let answer = answers(&with, dictations, notes);
        assert!(
            answer == answers(&without, dictations, notes),
            "{name}: older entries show at {dictations:?} and {notes:?}"
        );
        // Today's first and last instants are in it.
        assert_eq!(answer.entries[0].is_some(), dictations != Level::Off);
        assert_eq!(answer.entries[1].is_some(), notes != Level::Off);
    }
    // The answers are ones that would show it.
    let everything = |db| answers(db, Level::Everything, Level::Everything);
    let (more, less) = (everything(&with), everything(&without));
    assert!(more.stats != less.stats, "{name}");
    assert!(more.entries != less.entries, "{name}");
    assert!(more.searches != less.searches, "{name}");
}

#[test]
fn today_only_shows_nothing_older() {
    nothing_older_shows("UTC", NOON, Utc, 24);
    nothing_older_shows("India", "2026-12-28T20:00:00Z", east(330), 24);
    nothing_older_shows("a day of 23 hours", "2026-03-08T20:00:00Z", pacific(), 23);
    nothing_older_shows("a day of 25 hours", "2026-11-01T20:00:00Z", pacific(), 25);
    // The hour that comes twice, and the day's last minute.
    nothing_older_shows("1:30, again", "2026-11-01T09:30:00Z", pacific(), 25);
    nothing_older_shows("23:59", "2026-11-02T07:59:00Z", pacific(), 25);
}

#[test]
fn a_saved_note_is_the_assistants_and_is_held_from_the_backup() {
    let db = Database::in_memory().unwrap();
    let key = connected(&db, Level::Off, Level::Today);
    let access = db.assistant_access(&key, utc(NOON), Utc).unwrap().unwrap();
    let saved = access.save_note("Site launch\n\nnotes").unwrap().unwrap();
    let note = db.get_transcript_by_id(&saved.note.id).unwrap().unwrap();
    assert_eq!(note, saved.note);
    assert!(note.is_note);
    assert_eq!(note.created_at, utc(NOON));
    assert_eq!(note.origin, Some(TranscriptOrigin::Assistant));
    assert_eq!(note.saved_by.as_deref(), Some("Claude"));
    assert_eq!(saved.backup_after, utc("2026-12-28T12:10:00Z"));
    assert_eq!(db.held_backup_times().unwrap(), [saved.backup_after]);
    // It can read back what it saved, by asking for notes.
    let notes = Search {
        kind: Kind::Notes,
        ..search(5)
    };
    let entry = &access.search(&notes).unwrap().entries[0];
    assert_eq!(entry.saved_by.as_deref(), Some("Claude"));
    assert_eq!(access.search(&search(5)).unwrap().matching, 0);
    assert_eq!(
        access.save_note(" \n").unwrap_err().code,
        "empty_transcript"
    );
}
