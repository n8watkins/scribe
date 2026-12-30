//! What a start after a crash does with the files it finds. A crash in the
//! middle of a deletion is in src/erase_tests.rs.

mod common;

use chrono::TimeDelta;
use common::{at, utc, Room};
use scribe_ambient_store::*;
use uuid::Uuid;

#[test]
fn a_phrase_is_known_once_it_was_stored_and_also_when_it_is_deleted() {
    let mut room = Room::new();
    let stored = room.phrase(at("09:00"), 10, Arrival::Pending);
    let deleted = room.phrase(at("09:01"), 10, Arrival::Pending);
    let mut ids = Vec::new();
    for phrase in [&stored, &deleted] {
        assert!(!room.store.knows(phrase.uuid).unwrap());
        match room.store.add_phrase(phrase).unwrap() {
            Added::Kept(id) => ids.push(id),
            Added::Deleted => panic!(),
        }
    }
    let deletion = room.delete(&[Item::Phrase(ids[1])]);
    assert!(room.store.knows(deleted.uuid).unwrap());
    let _ = room.store.erase(deletion.id).unwrap();
    let room = room.restart();
    assert!(room.store.knows(stored.uuid).unwrap());
    assert!(room.store.knows(deleted.uuid).unwrap());
    assert!(!room.store.knows(Uuid::new_v4()).unwrap());
}

#[test]
fn what_nobody_could_read_and_what_is_not_ours_stays() {
    let mut room = Room::new();
    let broken = room.record(at("09:01"), Uuid::new_v4());
    let foreign = room.path("audio/2026-12-28/shopping.txt");
    std::fs::write(&foreign, "list").unwrap();
    std::fs::create_dir_all(room.path("audio/other")).unwrap();
    let recovered = room.store.recover().unwrap();
    assert_eq!(recovered.deleted, 0);
    assert!(room.path(&broken).exists() && foreign.exists());
    assert!(room.day().phrases.is_empty());
}

#[test]
fn a_file_from_deleted_minutes_is_erased() {
    let mut room = Room::new();
    let deletion = room.delete_range("09:00", "09:10");
    let _ = room.store.erase(deletion.id).unwrap();
    // Never opened, so it may as well be a damaged one.
    let inside = room.record(at("09:05"), Uuid::new_v4());
    // It began before them and reached into them.
    let across = room.phrase(at("08:59:55"), 10, Arrival::Pending);
    let after = room.phrase(at("09:10"), 10, Arrival::Pending);
    let mut room = room.restart();
    assert_eq!(room.store.add_phrase(&across).unwrap(), Added::Deleted);
    assert!(matches!(
        room.store.add_phrase(&after).unwrap(),
        Added::Kept(_)
    ));
    let recovered = room.store.recover().unwrap();
    assert!(recovered.erased);
    assert!(!room.path(&inside).exists());
    assert!(!room.path(&across.audio.unwrap()).exists());
    assert!(room.path(&after.audio.unwrap()).exists());
    assert_eq!(room.day().phrases.len(), 1);
}

#[test]
fn a_deleted_phrase_whose_file_turns_up_again_is_erased() {
    let mut room = Room::new();
    let phrase = room.phrase(at("09:00"), 10, Arrival::Pending);
    let Added::Kept(id) = room.store.add_phrase(&phrase).unwrap() else {
        panic!()
    };
    let deletion = room.delete(&[Item::Phrase(id)]);
    let _ = room.store.erase(deletion.id).unwrap();
    // A restored backup, say.
    let path = room.record(at("09:00"), phrase.uuid);
    let recovered = room.store.recover().unwrap();
    assert_eq!(recovered.deleted, 1);
    assert!(!room.path(&path).exists());
    assert_eq!(room.store.add_phrase(&phrase).unwrap(), Added::Deleted);
}

#[test]
fn only_the_newest_three_days_are_looked_through() {
    let mut room = Room::new();
    let mut paths = Vec::new();
    for days in 0..4 {
        let phrase = room.phrase(at("09:00") - TimeDelta::days(days), 10, Arrival::Pending);
        let Added::Kept(id) = room.store.add_phrase(&phrase).unwrap() else {
            panic!()
        };
        let deletion = room.delete(&[Item::Phrase(id)]);
        let _ = room.store.erase(deletion.id).unwrap();
        paths.push(room.record(phrase.started_at, phrase.uuid));
    }
    assert_eq!(room.store.recover().unwrap().deleted, 3);
    let there: Vec<bool> = paths.iter().map(|path| room.path(path).exists()).collect();
    assert_eq!(there, [false, false, false, true]);
}

#[test]
fn a_phrase_whose_sound_is_gone_does_not_wait_forever() {
    let mut room = Room::new();
    let lost = room.hear("09:00", Arrival::Pending);
    let fine = room.hear("09:01", Arrival::Pending);
    std::fs::remove_file(room.path(&room.get(lost).audio.unwrap())).unwrap();
    let recovered = room.store.recover().unwrap();
    assert_eq!(recovered.lost, 1);
    assert_eq!(room.get(lost).state, State::Failed);
    assert_eq!(room.store.next_pending().unwrap().unwrap().id, fine);
    assert_eq!(room.store.retry_failed().unwrap(), 0);
}

#[test]
fn sound_that_was_out_of_reach_waits_again_when_it_is_back() {
    let mut room = Room::new();
    let phrase = room.hear("09:00", Arrival::Pending);
    let path = room.get(phrase).audio.unwrap();
    let elsewhere = room.path("elsewhere.opus");
    std::fs::rename(room.path(&path), &elsewhere).unwrap();
    assert_eq!(room.store.recover().unwrap().lost, 1);

    std::fs::rename(&elsewhere, room.path(&path)).unwrap();
    let mut room = room.restart();
    let recovered = room.store.recover().unwrap();
    assert_eq!((recovered.lost, recovered.back), (0, 1));
    assert!(room.path(&path).exists());
    let found = room.get(phrase);
    assert_eq!((found.state, found.audio), (State::Pending, Some(path)));
}

#[test]
fn held_phrases_are_the_apps_to_decide() {
    let mut room = Room::new();
    let held = room.hear("09:00", Arrival::Held);
    let mut room = room.restart();
    let recovered = room.store.recover().unwrap();
    assert_eq!(recovered.held, [held]);
    assert!(room.day().phrases.is_empty());
    room.store.release(&recovered.held).unwrap();
    assert_eq!(room.day().phrases.len(), 1);
}

#[test]
fn quitting_before_the_time_to_undo_is_over_finishes_the_deletion() {
    let mut room = Room::new();
    let one = room.say("09:00", "turnips");
    room.delete(&[Item::Phrase(one)]);
    let mut room = room.restart();
    assert!(room.store.recover().unwrap().erased);
    assert!(!room.on_disk("turnips"));
    assert!(room.day().phrases.is_empty());
}

#[test]
fn a_stretch_told_twice_is_one() {
    let mut room = Room::new();
    let reason = Some(Reason::NotRunning);
    for to in ["09:05", "09:07", "09:06"] {
        room.store
            .add_stretch(StretchKind::Gap, reason, at("09:00"), utc(to))
            .unwrap();
    }
    let stretches = room.day().stretches;
    assert_eq!(stretches.len(), 1);
    assert_eq!(stretches[0].ended_at.unwrap(), utc("09:07"));
    assert!(room.store.open_stretches().unwrap().is_empty());
}

#[test]
fn what_is_remembered_survives_a_restart() {
    let mut room = Room::new();
    assert_eq!(room.store.recall("mode").unwrap(), None);
    room.store.remember("mode", Some("on")).unwrap();
    room.store.remember("mode", Some("paused")).unwrap();
    room.store.remember("other", Some("1")).unwrap();
    room.store.remember("other", None).unwrap();
    let room = room.restart();
    assert_eq!(room.store.recall("mode").unwrap().unwrap(), "paused");
    assert_eq!(room.store.recall("other").unwrap(), None);
}

#[test]
fn a_dictation_is_found_by_its_time_also_while_it_is_being_deleted() {
    let mut room = Room::new();
    let id = room.dictate("h1", "09:00", "09:02", "a letter", &[]);
    let over = |room: &Room, from, to| room.store.dictations_over(utc(from), utc(to)).unwrap();
    let found = [DictationSpan {
        id,
        started_at: utc("09:00"),
        ended_at: utc("09:02"),
    }];
    assert_eq!(over(&room, "09:01", "09:05"), found);
    assert!(over(&room, "09:02", "09:05").is_empty());
    assert!(over(&room, "08:00", "09:00").is_empty());
    let deletion = room.delete(&[Item::Dictation(id)]);
    assert_eq!(over(&room, "09:01", "09:05"), found);
    let _ = room.store.erase(deletion.id).unwrap();
    assert!(over(&room, "09:01", "09:05").is_empty());
}
