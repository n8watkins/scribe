//! Deleting, undoing, erasing, and the Keep setting.

mod common;

use chrono::{DateTime, TimeDelta, Utc};
use common::{at, utc, Room};
use scribe_ambient_store::*;

#[test]
fn a_deleted_phrase_is_gone_at_once_and_undo_brings_it_back() {
    let mut room = Room::new();
    let one = room.say("09:00", "one");
    let two = room.say("09:01", "turnips");
    let talk = room.get(one).conversation.unwrap();
    room.store
        .set_title(talk, "Turnips", TitleBy::Scribe)
        .unwrap();
    let before = room.day();

    let deletion = room.delete(&[Item::Phrase(two)]);
    assert_eq!(deletion.phrases, 1);
    assert_eq!(room.texts(), ["one"]);
    assert!(room.find("turnips").is_empty());
    assert_eq!(room.store.phrase(two).unwrap(), None);
    assert_eq!(room.store.conversation_items(talk).unwrap().len(), 1);
    let note = room.store.note_text(&[Item::Phrase(two)]).unwrap();
    assert_eq!(note, NoteText::default());
    let shown = room.store.recent_conversation().unwrap().unwrap();
    assert_eq!((shown.title, shown.ended_at), (None, at("09:00:10")));
    assert!(matches!(
        room.store.edit(Item::Phrase(two), "x"),
        Err(Error::NotFound)
    ));

    assert!(room.store.undo(deletion.id).unwrap());
    assert_eq!(room.day(), before);
    assert_eq!(room.find("turnips"), ["turnips"]);
    assert!(!room.store.undo(deletion.id).unwrap());
}

#[test]
fn erasing_leaves_no_words_and_no_sound() {
    let mut room = Room::new();
    room.say("09:00", "one");
    let two = room.say("09:01", "turnips");
    room.store.edit(Item::Phrase(two), "parsnips").unwrap();
    let audio = room.path(&room.get(two).audio.unwrap());
    let talk = room.get(two).conversation.unwrap();
    room.store
        .set_title(talk, "Rutabaga", TitleBy::Scribe)
        .unwrap();
    let words = ["turnips", "parsnips", "rutabaga"];
    assert!(words.iter().all(|word| room.on_disk(word)));

    let deletion = room.delete(&[Item::Phrase(two)]);
    assert!(room.store.erase(deletion.id).unwrap().finished);
    assert!(!words.iter().any(|word| room.on_disk(word)));
    assert!(!audio.exists());
    assert!(!room.store.undo(deletion.id).unwrap());
    // Again is harmless.
    assert!(room.store.erase(deletion.id).unwrap().finished);
    assert_eq!(room.texts(), ["one"]);
    assert_eq!(room.find("one"), ["one"]);
}

#[test]
fn a_title_by_hand_goes_only_with_the_whole_conversation() {
    let mut room = Room::new();
    let one = room.say("09:00", "one");
    let two = room.say("09:01", "two");
    let talk = room.get(one).conversation.unwrap();
    room.store
        .set_title(talk, "Rutabaga", TitleBy::Hand)
        .unwrap();
    let first = room.delete(&[Item::Phrase(one)]);
    let _ = room.store.erase(first.id).unwrap();
    let shown = room.store.conversation(talk).unwrap().unwrap();
    assert_eq!(shown.title.as_deref(), Some("Rutabaga"));

    let second = room.delete(&[Item::Phrase(two)]);
    assert_eq!(room.store.conversation(talk).unwrap(), None);
    assert!(room.store.undo(second.id).unwrap());
    let shown = room.store.conversation(talk).unwrap().unwrap();
    assert_eq!(shown.title.as_deref(), Some("Rutabaga"));
    let third = room.delete(&[Item::Phrase(two)]);
    let _ = room.store.erase(third.id).unwrap();
    assert!(!room.on_disk("rutabaga"));
}

#[test]
fn a_range_takes_whole_phrases_and_what_is_still_to_come() {
    let mut room = Room::new();
    room.say("08:59:50", "until nine");
    room.say("08:59:55", "across the start");
    let waiting = room.hear("09:05", Arrival::Pending);
    room.say("09:09:55", "across the end");
    room.say("09:10", "from ten past");
    let late = room.phrase(at("09:07"), 10, Arrival::Pending);
    let later = room.phrase(at("09:08"), 10, Arrival::Pending);

    let deletion = room.delete_range("09:00", "09:10");
    assert_eq!(deletion.phrases, 3);
    assert_eq!(room.texts(), ["until nine", "from ten past"]);
    assert_eq!(room.store.behind(utc("10:00")).unwrap(), None);
    // The engine was at work on this one.
    let text = Outcome::Text("turnips".into());
    assert!(!room.store.finish_phrase(waiting, &text).unwrap());
    // One that arrives now is hidden too.
    assert!(matches!(
        room.store.add_phrase(&late).unwrap(),
        Added::Kept(_)
    ));
    assert_eq!(room.day().phrases.len(), 2);

    assert!(room.store.erase(deletion.id).unwrap().finished);
    // And one that arrives after that is not stored at all.
    assert_eq!(room.store.add_phrase(&later).unwrap(), Added::Deleted);
    for phrase in [&late, &later] {
        assert!(!room.path(phrase.audio.as_ref().unwrap()).exists());
    }
    assert_eq!(room.day().phrases.len(), 2);
}

#[test]
fn undoing_a_range_brings_back_what_arrived_meanwhile() {
    let mut room = Room::new();
    room.say("09:00", "one");
    room.say("09:04", "two");
    room.say("09:08", "three");
    let late = room.phrase(at("09:06"), 10, Arrival::Pending);
    let deletion = room.delete_range("09:03", "09:07");
    room.store.add_phrase(&late).unwrap();
    // The end of the talk moves on while it is hidden.
    assert_eq!(room.talks(), [vec!["one", "three"]]);
    assert!(room.store.undo(deletion.id).unwrap());
    assert_eq!(room.talks(), [vec!["one", "two", "three"]]);
    let next = room.store.next_pending().unwrap().unwrap();
    assert_eq!(next.started_at, at("09:06"));
    assert_eq!(room.day().conversations.len(), 1);
}

#[test]
fn a_range_never_reaches_into_the_future() {
    let mut room = Room::new();
    let what = What::Range(utc("09:00"), utc("12:00"));
    let deletion = room.store.delete(what, utc("10:00")).unwrap().unwrap();
    let _ = room.store.erase(deletion.id).unwrap();
    room.say("10:30", "later");
    assert_eq!(room.texts(), ["later"]);
    for (from, to) in [("11:00", "12:00"), ("09:30", "09:00")] {
        assert!(matches!(
            room.store
                .delete(What::Range(utc(from), utc(to)), utc("10:00")),
            Err(Error::BadTimes)
        ));
    }
}

#[test]
fn deletions_that_overlap_undo_one_by_one() {
    let mut room = Room::new();
    room.say("09:00", "one");
    room.say("09:02", "turnips");
    room.say("09:04", "parsnips");
    let first = room.delete_range("08:59", "09:03");
    let second = room.delete_range("09:01", "09:05");
    assert!(room.texts().is_empty());
    assert_eq!((first.phrases, second.phrases), (2, 1));
    assert!(room.store.undo(first.id).unwrap());
    assert_eq!(room.texts(), ["one"]);
    assert!(room.store.undo(second.id).unwrap());
    assert_eq!(room.texts(), ["one", "turnips", "parsnips"]);

    // The second is past undoing when the first is undone.
    let first = room.delete_range("08:59", "09:03");
    let second = room.delete_range("09:01", "09:05");
    let _ = room.store.erase(second.id).unwrap();
    assert!(room.store.undo(first.id).unwrap());
    assert_eq!(room.texts(), ["one"]);
    assert!(!room.on_disk("turnips") && !room.on_disk("parsnips"));
}

#[test]
fn part_of_a_dictation_takes_its_copy_whole() {
    let mut room = Room::new();
    let held = [
        room.hear("09:00", Arrival::Held),
        room.hear("09:02", Arrival::Held),
    ];
    let copy = room.dictate("h1", "08:59:55", "09:02:15", "turnips again", &held);
    for what in [
        What::Items(&[Item::Phrase(held[1])]),
        What::Items(&[Item::Dictation(copy)]),
        What::Range(utc("09:01:30"), utc("09:01:40")),
    ] {
        let deletion = room.store.delete(what, utc("23:00")).unwrap().unwrap();
        assert_eq!(deletion.phrases, 2);
        assert_eq!(
            deletion.dictations,
            [HistoryCopy {
                history_id: "h1".into(),
                saved_as: SavedAs::Text
            }]
        );
        assert!(room.day().dictations.is_empty());
        assert!(room.find("turnips").is_empty());
        assert!(room.store.undo(deletion.id).unwrap());
        assert_eq!(room.day().dictations[0].audio.len(), 2);
    }
}

#[test]
fn a_dictation_saved_after_its_time_was_deleted_leaves_nothing() {
    let mut room = Room::new();
    let held = room.hear("09:00", Arrival::Held);
    let after = room.hear("09:06", Arrival::Held);
    let audio = room.path(&room.store.held().unwrap()[1].audio.clone().unwrap());
    let deletion = room.delete_range("08:58", "09:05");
    let _ = room.store.erase(deletion.id).unwrap();
    let dictation = NewDictation {
        history_id: "h1".into(),
        saved_as: SavedAs::Note,
        started_at: at("08:59"),
        ended_at: utc("09:07"),
        text: "turnips".into(),
    };
    assert_eq!(
        room.store.cover(&dictation, &[held, after]).unwrap(),
        Added::Deleted
    );
    assert!(!audio.exists());
    assert!(room.day().dictations.is_empty());
    assert!(!room.on_disk("turnips"));
}

#[test]
fn a_dictation_saved_while_its_time_can_be_brought_back_comes_with_it() {
    let mut room = Room::new();
    let held = room.hear("09:00", Arrival::Held);
    let deletion = room.delete_range("08:58", "09:05");
    let id = room.dictate("h1", "08:59", "09:01", "turnips", &[held]);
    assert!(room.day().dictations.is_empty());
    assert!(room.store.undo(deletion.id).unwrap());
    let day = room.day();
    assert_eq!(day.dictations[0].id, id);
    assert_eq!(day.dictations[0].audio.len(), 1);
}

#[test]
fn an_unconfirmed_call_leaves_nothing() {
    let mut room = Room::new();
    room.say("09:00", "before");
    room.say("09:02", "turnips");
    let held = room.store.hold_since(utc("09:01")).unwrap();
    let items: Vec<Item> = held.into_iter().map(Item::Phrase).collect();
    let deletion = room.delete(&items);
    assert!(room.store.erase(deletion.id).unwrap().finished);
    assert!(!room.on_disk("turnips"));
    assert_eq!(room.texts(), ["before"]);
}

#[test]
fn nothing_to_delete_is_no_deletion() {
    let mut room = Room::new();
    let one = room.say("09:00", "one");
    let gone = room.delete(&[Item::Phrase(one)]);
    let what = What::Items(&[Item::Phrase(one), Item::Phrase(PhraseId(99))]);
    assert_eq!(room.store.delete(what, utc("23:00")).unwrap(), None);
    let _ = room.store.erase(gone.id).unwrap();
}

#[test]
fn a_deletion_says_what_else_there_is() {
    let mut room = Room::new();
    let one = room.say("14:01", "one");
    let two = room.say("14:20", "two");
    let sent = Disclosure {
        at: utc("14:02"),
        recipient: "Claude".into(),
        from: utc("14:00"),
        to: utc("14:02"),
        phrases: 1,
        words: 1,
    };
    room.store.disclose(&sent).unwrap();
    room.store
        .note_made("n1", utc("14:30"), &[Item::Phrase(one)])
        .unwrap();
    let draft = room
        .store
        .add_draft(
            "Drafts/Rutabaga.md",
            "hash",
            utc("14:31"),
            &[Item::Phrase(one), Item::Phrase(two)],
        )
        .unwrap();

    let deletion = room.delete(&[Item::Phrase(two)]);
    assert!(deletion.sent.is_empty() && deletion.notes.is_empty());
    assert!(room.store.undo(deletion.id).unwrap());
    assert!(room.store.drafts_to_settle().unwrap().is_empty());

    let deletion = room.delete(&[Item::Phrase(one)]);
    assert_eq!(deletion.sent, [sent]);
    assert_eq!(deletion.notes, ["n1"]);
    let _ = room.store.erase(deletion.id).unwrap();
    let settle = room.store.drafts_to_settle().unwrap();
    assert_eq!(settle.len(), 1);
    assert_eq!(settle[0].file, "Drafts/Rutabaga.md");
    assert_eq!(settle[0].fingerprint, "hash");
    room.store.forget_draft(draft).unwrap();
    assert!(room.store.drafts_to_settle().unwrap().is_empty());
    assert!(!room.on_disk("rutabaga"));
}

#[test]
fn deleting_in_history_can_take_the_copy_here_when_asked() {
    let mut room = Room::new();
    let held = room.hear("09:00", Arrival::Held);
    let copy = room.dictate("h1", "08:59", "09:01", "turnips", &[held]);
    let one = room.say("10:00", "parsnips");
    let two = room.say("10:01", "leeks");
    let made_from = [Item::Phrase(one), Item::Phrase(two)];
    room.store
        .note_made("n1", utc("11:00"), &made_from)
        .unwrap();

    assert_eq!(room.store.copy_of("h1").unwrap(), [Item::Dictation(copy)]);
    assert_eq!(room.store.copy_of("n1").unwrap(), made_from);
    assert!(room.store.copy_of("h2").unwrap().is_empty());
    // Asking changes nothing.
    assert_eq!(room.day().dictations.len(), 1);
    assert_eq!(room.texts(), ["parsnips", "leeks"]);

    for (history_id, word) in [("h1", "turnips"), ("n1", "leeks")] {
        let items = room.store.copy_of(history_id).unwrap();
        let deletion = room.delete(&items);
        assert!(room.store.copy_of(history_id).unwrap().is_empty());
        assert!(room.store.erase(deletion.id).unwrap().finished);
        assert!(!room.on_disk(word));
    }
    // Saved again under the same id, it does not come back.
    let again = NewDictation {
        history_id: "h1".into(),
        saved_as: SavedAs::Text,
        started_at: at("08:59"),
        ended_at: utc("09:01"),
        text: "turnips".into(),
    };
    assert_eq!(room.store.cover(&again, &[]).unwrap(), Added::Deleted);
    assert!(!room.on_disk("turnips"));
}

#[test]
fn only_the_copies_of_what_goes_in_history_go() {
    let mut room = Room::new();
    let before = room.say("08:50", "parsnips");
    let mut covered = Vec::new();
    for (id, time, word) in [("h1", "09:00", "turnips"), ("h2", "09:10", "leeks")] {
        let held = room.hear(time, Arrival::Held);
        let to = format!("{time}:30");
        room.dictate(id, time, &to, word, &[held]);
        covered.push(held);
    }
    let after = room.say("09:20", "carrots");
    // A note made of the talk is no copy of it.
    let talk = [Item::Phrase(before), Item::Phrase(after)];
    room.store.note_made("n1", utc("11:00"), &talk).unwrap();
    let talks = room.talks();

    let ids = ["h1", "n1", "unknown"].map(String::from);
    let copies = room.store.copies_of(&ids).unwrap();
    assert_eq!(copies.len(), 1);
    assert_eq!(copies[0].history_id, "h1");
    assert_eq!(copies[0].text, "turnips");
    assert_eq!(copies[0].audio.len(), 1);
    assert!(room.store.copies_of(&[]).unwrap().is_empty());

    let audio = room.path(&copies[0].audio[0]);
    let deletion = room.delete(&[Item::Dictation(copies[0].id)]);
    assert!(room.store.copies_of(&ids).unwrap().is_empty());
    assert!(room.store.erase(deletion.id).unwrap().finished);
    assert!(!room.on_disk("turnips") && !audio.exists());
    assert!(room.find("turnips").is_empty());

    // Everything else is as it was: the talk, its audio, the other one.
    assert_eq!(room.texts(), ["parsnips", "carrots"]);
    assert_eq!(room.talks(), talks);
    assert_eq!(room.find("parsnips").len(), 1);
    assert_eq!(room.day().dictations[0].text, "leeks");
    assert_eq!(room.store.copies_of(&["h2".into()]).unwrap().len(), 1);
    for phrase in [before, after, covered[1]] {
        assert!(room.path(&room.get(phrase).audio.unwrap()).exists());
    }
}

/// Keeps a file from being removed, as a player or a virus scanner does.
struct Held {
    #[cfg(windows)]
    _file: std::fs::File,
    #[cfg(unix)]
    folder: std::path::PathBuf,
}

impl Held {
    #[cfg(windows)]
    fn new(path: &std::path::Path) -> Self {
        use std::os::windows::fs::OpenOptionsExt;
        let file = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(path)
            .unwrap();
        Self { _file: file }
    }

    #[cfg(unix)]
    fn new(path: &std::path::Path) -> Self {
        use std::os::unix::fs::PermissionsExt;
        let folder = path.parent().unwrap().to_path_buf();
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o555)).unwrap();
        Self { folder }
    }
}

#[cfg(unix)]
impl Drop for Held {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&self.folder, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

#[test]
fn a_file_someone_holds_is_erased_later_and_not_taken_in_again() {
    let mut room = Room::new();
    let one = room.say("09:00", "turnips");
    let audio = room.path(&room.get(one).audio.unwrap());
    let deletion = room.delete(&[Item::Phrase(one)]);
    let held = Held::new(&audio);
    let erased = room.store.erase(deletion.id).unwrap();
    assert_eq!((erased.finished, erased.files_held), (false, 1));
    assert!(!erased.log_held && audio.exists());

    let mut room = room.restart();
    let recovered = room.store.recover().unwrap();
    assert!(!recovered.erased && audio.exists());
    drop(held);
    assert!(!room.on_disk("turnips"));
    assert!(room.store.finish_erasing().unwrap().finished);
    assert!(!audio.exists());
}

#[test]
fn words_in_the_log_go_when_its_reader_is_done() {
    let mut room = Room::new();
    room.say("09:00", "one");
    let two = room.say("09:01", "turnips");
    let reader = rusqlite::Connection::open(room.path(DATABASE_FILE)).unwrap();
    reader.execute_batch("BEGIN").unwrap();
    let count: i64 = reader
        .query_row("SELECT count(*) FROM segments", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 2);

    let deletion = room.delete(&[Item::Phrase(two)]);
    let erased = room.store.erase(deletion.id).unwrap();
    assert!(erased.log_held && !erased.finished);
    assert!(room.find("turnips").is_empty());
    assert!(room.on_disk("turnips"));
    reader.execute_batch("COMMIT").unwrap();
    assert!(room.store.finish_erasing().unwrap().finished);
    assert!(!room.on_disk("turnips"));
}

fn days_later(days: i64) -> DateTime<Utc> {
    utc("12:00") + TimeDelta::days(days)
}

#[test]
fn kept_forever_nothing_goes() {
    let mut room = Room::new();
    room.say("09:00", "one");
    let before = room.day();
    let keep = Keep {
        text: KeepFor::Forever,
        audio: KeepFor::Forever,
    };
    assert!(room.store.keep(keep, days_later(9999)).unwrap().finished);
    assert_eq!(room.day(), before);
}

#[test]
fn old_text_goes_with_its_audio_and_old_audio_goes_alone() {
    let mut room = Room::new();
    let one = room.say("09:00", "turnips");
    room.hear("09:01", Arrival::Pending);
    let held = room.hear("10:00", Arrival::Held);
    room.dictate("h1", "10:00", "10:01", "parsnips", &[held]);
    let draft = room
        .store
        .add_draft("a.md", "", utc("11:00"), &[Item::Phrase(one)])
        .unwrap();
    let keep = |text, audio| Keep { text, audio };

    let month = KeepFor::Days(30);
    let audio_only = keep(KeepFor::Forever, month);
    let _ = room.store.keep(audio_only, days_later(29)).unwrap();
    assert!(room.day().phrases[0].audio.is_some());
    assert!(
        room.store
            .keep(audio_only, days_later(31))
            .unwrap()
            .finished
    );
    let day = room.day();
    assert_eq!(day.phrases[0].audio, None);
    assert_eq!(day.phrases[0].text.as_deref(), Some("turnips"));
    assert!(day.dictations[0].audio.is_empty());
    // This one still needs it.
    assert!(day.phrases[1].audio.is_some());

    let text_too = keep(month, KeepFor::Forever);
    let _ = room.store.keep(text_too, days_later(29)).unwrap();
    assert_eq!(room.day().phrases.len(), 2);
    assert!(room.store.keep(text_too, days_later(31)).unwrap().finished);
    assert_eq!(room.day(), Timeline::default());
    assert!(!room.on_disk("turnips") && !room.on_disk("parsnips"));
    let files = std::fs::read_dir(room.path("audio/2026-12-28")).unwrap();
    assert_eq!(files.count(), 0);
    // The draft was asked for, and stays.
    assert!(room.store.drafts_to_settle().unwrap().is_empty());
    room.store.forget_draft(draft).unwrap();
}

#[test]
fn keeping_a_month_of_months_leaves_exactly_the_month() {
    let mut room = Room::new();
    for day in 0..100 {
        let phrase = room.phrase(at("09:00") - TimeDelta::days(day), 10, Arrival::Pending);
        let Added::Kept(id) = room.store.add_phrase(&phrase).unwrap() else {
            panic!()
        };
        let text = if day <= 30 { "leeks" } else { "turnips" };
        let text = Outcome::Text(text.into());
        room.store.finish_phrase(id, &text).unwrap();
    }
    let keep = Keep {
        text: KeepFor::Days(30),
        audio: KeepFor::Forever,
    };
    assert!(room.store.keep(keep, utc("09:00")).unwrap().finished);
    assert_eq!(room.find("leeks").len(), 31);
    assert!(room.find("turnips").is_empty() && !room.on_disk("turnips"));
}

#[test]
fn with_audio_off_each_file_goes_once_its_text_exists() {
    let mut room = Room::new();
    let done = room.say("09:00", "one");
    let waiting = room.hear("09:01", Arrival::Pending);
    let failed = room.hear("09:02", Arrival::Pending);
    room.store.finish_phrase(failed, &Outcome::Failed).unwrap();
    let off = Keep {
        text: KeepFor::Forever,
        audio: KeepFor::Days(0),
    };
    let now = utc("09:02:10");
    assert!(room.store.keep(off, now).unwrap().finished);
    assert_eq!(room.get(done).audio, None);
    assert!(room.get(waiting).audio.is_some() && room.get(failed).audio.is_some());
    room.store.finish_phrase(waiting, &Outcome::NoText).unwrap();
    let audio = room.path(&room.get(waiting).audio.unwrap());
    let _ = room.store.keep(off, now).unwrap();
    assert!(!audio.exists());
}

#[test]
fn on_a_full_drive_only_sound_that_has_its_text_goes() {
    let mut room = Room::new();
    let done = room.say("09:00", "one");
    let waiting = room.hear("09:01", Arrival::Pending);
    let faint = room.hear("09:02", Arrival::Faint);
    let noise = room.hear("09:03", Arrival::Pending);
    room.store.finish_phrase(noise, &Outcome::NoText).unwrap();
    let made_up = room.hear("09:04", Arrival::Pending);
    let outcome = Outcome::Filtered("thank you for watching".into());
    room.store.finish_phrase(made_up, &outcome).unwrap();
    let dictated = room.hear("09:05", Arrival::Held);
    room.dictate("h1", "09:05", "09:06", "a letter", &[dictated]);
    let old = room.say("08:00", "not asked for");

    let paths = [done, waiting, faint, noise, made_up, dictated, old]
        .map(|phrase| room.path(&room.get(phrase).audio.unwrap()));
    room.store
        .drop_audio(&[done, waiting, faint, noise, made_up, dictated])
        .unwrap();
    let there = paths.map(|path| path.exists());
    assert_eq!(there, [false, true, true, true, true, false, true]);
    assert_eq!(room.get(done).audio, None);
    assert_eq!(room.get(done).text.as_deref(), Some("one"));
}

/// A Scribe that listens to nothing opens the store only for what is in it.
#[test]
fn a_store_is_empty_when_there_is_nothing_to_show_keep_or_erase() {
    let mut room = Room::new();
    assert!(room.store.is_empty().unwrap());

    // A call that goes on, before anybody said anything.
    let call = room.call("09:00");
    assert!(!room.store.is_empty().unwrap());
    room.tell(call, Side::Me, "09:00:05", 5, "hi");
    room.store
        .end_call(call, utc("09:10"), CallEnd::Stopped)
        .unwrap();
    assert!(!room.store.is_empty().unwrap());
    let what = What::Call(call);
    let deletion = room.store.delete(what, utc("10:00")).unwrap().unwrap();
    assert!(!room.store.is_empty().unwrap(), "it can be undone");
    assert!(room.store.erase(deletion.id).unwrap().finished);
    assert!(room.store.is_empty().unwrap());

    let said = room.say("11:00", "in the room");
    assert!(!room.store.is_empty().unwrap());
    let what = What::Items(&[Item::Phrase(said)]);
    let deletion = room.store.delete(what, utc("11:30")).unwrap().unwrap();
    assert!(room.store.erase(deletion.id).unwrap().finished);
    assert!(room.store.is_empty().unwrap());

    room.dictate("a", "12:00", "12:01", "a dictation", &[]);
    assert!(!room.store.is_empty().unwrap());
}
