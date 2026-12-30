//! What a start after a crash does with the files it finds. A crash in the
//! middle of a deletion is in src/erase_tests.rs.

mod common;

use chrono::{NaiveDate, TimeDelta};
use common::{at, utc, Room};
use scribe_ambient_store::*;
use uuid::Uuid;

/// Every file lasted 10 seconds.
fn ten_seconds(stray: &StrayAudio) -> Option<Rescued> {
    Some(Rescued {
        ended_at: stray.started_at.to_utc() + TimeDelta::seconds(10),
        source: Source::Room,
        audio: stray.path.clone(),
    })
}

#[test]
fn a_file_without_a_phrase_is_taken_in_and_waits_for_its_text() {
    let mut room = Room::new();
    room.say("09:00", "one");
    let uuid = Uuid::new_v4();
    let path = room.record(at("09:01"), uuid);
    let mut room = room.restart();
    let recovered = room.store.recover(None, ten_seconds).unwrap();
    assert_eq!(recovered.taken_in.len(), 1);
    assert!(recovered.erased);
    let phrase = room.get(recovered.taken_in[0]);
    assert_eq!(phrase.uuid, uuid.to_string());
    assert_eq!(phrase.state, State::Pending);
    assert_eq!(phrase.started_at, at("09:01"));
    assert_eq!(phrase.audio, Some(path));
    assert_eq!(room.day().conversations.len(), 1);
    // The next start finds nothing more.
    let again = room.restart().store.recover(None, ten_seconds).unwrap();
    assert!(again.taken_in.is_empty());
}

#[test]
fn an_unfinished_file_can_be_repaired_under_another_name() {
    let mut room = Room::new();
    let uuid = Uuid::new_v4();
    let part = audio_path(at("09:01"), uuid, "opus.part");
    let whole = room.record(at("09:01"), uuid);
    std::fs::rename(room.path(&whole), room.path(&part)).unwrap();
    let folder = room.path("");
    let recovered = room
        .store
        .recover(None, |stray| {
            assert_eq!(stray.path, part);
            std::fs::rename(folder.join(&stray.path), folder.join(&whole)).unwrap();
            Some(Rescued {
                audio: whole.clone(),
                ..ten_seconds(stray)?
            })
        })
        .unwrap();
    let phrase = room.get(recovered.taken_in[0]);
    assert_eq!(phrase.audio, Some(whole));
}

#[test]
fn what_cannot_be_read_and_what_is_not_ours_stays() {
    let mut room = Room::new();
    let broken = room.record(at("09:01"), Uuid::new_v4());
    let backwards = room.record(at("09:02"), Uuid::new_v4());
    let foreign = room.path("audio/2026-12-28/shopping.txt");
    std::fs::write(&foreign, "list").unwrap();
    std::fs::create_dir_all(room.path("audio/other")).unwrap();
    let recovered = room
        .store
        .recover(None, |stray| {
            if stray.path == broken {
                return None;
            }
            Some(Rescued {
                ended_at: utc("08:00"),
                ..ten_seconds(stray)?
            })
        })
        .unwrap();
    assert_eq!(recovered.unreadable, [broken.clone(), backwards]);
    assert!(room.path(&broken).exists() && foreign.exists());
    assert!(room.day().phrases.is_empty());
}

#[test]
fn a_file_from_deleted_minutes_is_erased_and_not_taken_in() {
    let mut room = Room::new();
    let deletion = room.delete_range("09:00", "09:10");
    let _ = room.store.erase(deletion.id).unwrap();
    let inside = room.record(at("09:05"), Uuid::new_v4());
    // It began before them and reached into them.
    let across = room.record(at("08:59:55"), Uuid::new_v4());
    let after = room.record(at("09:10"), Uuid::new_v4());
    let mut room = room.restart();
    let mut asked = Vec::new();
    let recovered = room
        .store
        .recover(None, |stray| {
            asked.push(stray.path.clone());
            ten_seconds(stray)
        })
        .unwrap();
    assert_eq!((recovered.deleted, recovered.taken_in.len()), (2, 1));
    // Not even opened.
    assert!(!asked.contains(&inside));
    assert!(!room.path(&inside).exists() && !room.path(&across).exists());
    assert!(room.path(&after).exists());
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
    let recovered = room
        .store
        .recover(None, |_| panic!("it is deleted"))
        .unwrap();
    assert_eq!(recovered.deleted, 1);
    assert!(!room.path(&path).exists());
    assert_eq!(room.store.add_phrase(&phrase).unwrap(), Added::Deleted);
}

#[test]
fn only_the_days_asked_for_are_looked_through() {
    let mut room = Room::new();
    let old = room.record(at("09:00") - TimeDelta::days(3), Uuid::new_v4());
    room.record(at("09:00"), Uuid::new_v4());
    let since = NaiveDate::from_ymd_opt(2026, 12, 27);
    let recovered = room.store.recover(since, ten_seconds).unwrap();
    assert_eq!(recovered.taken_in.len(), 1);
    assert!(room.path(&old).exists());
}

#[test]
fn a_phrase_whose_sound_is_gone_does_not_wait_forever() {
    let mut room = Room::new();
    let lost = room.hear("09:00", Arrival::Pending);
    let fine = room.hear("09:01", Arrival::Pending);
    std::fs::remove_file(room.path(&room.get(lost).audio.unwrap())).unwrap();
    let recovered = room.store.recover(None, ten_seconds).unwrap();
    assert_eq!(recovered.lost, 1);
    assert_eq!(room.get(lost).state, State::Failed);
    assert_eq!(room.store.next_pending().unwrap().unwrap().id, fine);
    assert_eq!(room.store.retry_failed().unwrap(), 0);
}

#[test]
fn sound_that_was_out_of_reach_is_kept_and_waits_again() {
    let mut room = Room::new();
    let phrase = room.hear("09:00", Arrival::Pending);
    let path = room.get(phrase).audio.unwrap();
    let elsewhere = room.path("elsewhere.opus");
    std::fs::rename(room.path(&path), &elsewhere).unwrap();
    assert_eq!(room.store.recover(None, ten_seconds).unwrap().lost, 1);

    std::fs::rename(&elsewhere, room.path(&path)).unwrap();
    let mut room = room.restart();
    let recovered = room.store.recover(None, |_| panic!("it is known")).unwrap();
    assert_eq!(recovered.lost, 0);
    assert!(room.path(&path).exists());
    let found = room.get(phrase);
    assert_eq!((found.state, found.audio), (State::Pending, Some(path)));
}

#[test]
fn a_renamed_file_is_found_and_a_second_one_is_removed() {
    let mut room = Room::new();
    let one = room.phrase(at("09:00"), 10, Arrival::Pending);
    let two = room.phrase(at("09:01"), 10, Arrival::Pending);
    for phrase in [&one, &two] {
        room.store.add_phrase(phrase).unwrap();
    }
    let renamed = audio_path(at("09:00"), one.uuid, "ogg");
    std::fs::rename(room.path(one.audio.as_ref().unwrap()), room.path(&renamed)).unwrap();
    let second = audio_path(at("09:01"), two.uuid, "part");
    std::fs::write(room.path(&second), "half").unwrap();
    let recovered = room
        .store
        .recover(None, |_| panic!("both are known"))
        .unwrap();
    assert_eq!(recovered.lost, 0);
    assert_eq!(room.day().phrases[0].audio, Some(renamed));
    assert_eq!(room.day().phrases[1].audio, two.audio);
    assert!(!room.path(&second).exists());
}

#[test]
fn held_phrases_are_the_apps_to_decide() {
    let mut room = Room::new();
    let held = room.hear("09:00", Arrival::Held);
    let mut room = room.restart();
    let recovered = room.store.recover(None, ten_seconds).unwrap();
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
    assert!(room.store.recover(None, ten_seconds).unwrap().erased);
    assert!(!room.on_disk("turnips"));
    assert!(room.day().phrases.is_empty());
}
