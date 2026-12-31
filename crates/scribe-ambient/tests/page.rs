//! What the Timeline page asks for, deleting, tidying up, and how the text
//! gets there.

mod common;

use std::{sync::atomic::Ordering, time::Duration};

use common::{moment, span, World, FOREVER};
use scribe_ambient::{
    audio::{Rules, Time},
    store::{audio_path, Item, Keep, KeepFor, Search},
    NoText, Said,
};

const TEN_MINUTES: Duration = Duration::from_secs(600);

/// Both crates name a file the same way, or a crash could not be put right.
#[test]
fn the_two_crates_agree_on_file_names() {
    let mut world = World::listening();
    world.say(2.0);
    world.quiet(5.0);
    let phrase = world.timeline().phrases.remove(0);
    let path = phrase.audio.unwrap();
    let id = path.rsplit_once(".opus").unwrap().0;
    let id = &id[id.len() - 36..];
    assert_eq!(audio_path(phrase.started_at, id.parse().unwrap()), path);
    assert!(world.folder.path().join(path).is_file());
}

// ---- Deleting ----

#[test]
fn deleting_hides_at_once_and_erases_after_ten_seconds() {
    let mut world = World::listening();
    let first = world.say(2.0);
    world.quiet(5.0);
    let second = world.say(2.0);
    world.quiet(5.0);
    assert_eq!(world.audio_files(), 2);
    let item = world.phrase_with(&first);
    let deletion = world.engine().delete(&[item]).unwrap().unwrap();
    assert_eq!(world.talk(), ["word2"]);
    world.quiet(8.0);
    assert_eq!(world.audio_files(), 2);
    assert!(world.engine().undo(deletion.id).unwrap());
    assert_eq!(world.talk(), [first, second.clone()]);
    world.quiet(5.0);
    let deletion = world.engine().delete(&[item]).unwrap().unwrap();
    world.quiet(11.0);
    assert_eq!(world.audio_files(), 1);
    assert!(!world.engine().undo(deletion.id).unwrap());
    assert_eq!(world.talk(), [second]);
}

#[test]
fn a_deleted_phrase_never_comes_back_after_a_crash() {
    for seconds in [0.0, 12.0] {
        let mut world = World::listening();
        let first = world.say(2.0);
        world.quiet(5.0);
        world.say(2.0);
        world.quiet(5.0);
        world.engine().delete(&[world.phrase_with(&first)]).unwrap();
        world.quiet(seconds);
        world.crash();
        world.open();
        world.catch_up();
        assert_eq!(world.talk(), ["word2"]);
        assert_eq!(world.audio_files(), 1);
    }
}

#[test]
fn the_last_ten_minutes_go_with_the_sentence_being_said() {
    let mut world = World::listening();
    let old = world.say(2.0);
    world.quiet(5.0);
    world.sleep(TEN_MINUTES);
    world.say(2.0);
    world.quiet(5.0);
    // Its first half is deleted, and what is said from now on is not.
    world.say(2.0);
    let deletion = world.engine().delete_last(TEN_MINUTES).unwrap().unwrap();
    assert_eq!(deletion.phrases, 2);
    let next = world.say(2.0);
    world.quiet(5.0);
    assert_eq!(world.talk(), [old, next]);
    // In silence too.
    let now = world.now();
    world.engine().delete_last(Duration::from_secs(20)).unwrap();
    let last = world.say(0.5);
    world.quiet(5.0);
    assert_eq!(world.talk(), ["word1".to_string(), last]);
    assert!(span(&world.timeline().phrases[1]).0 >= Time(now.0 - 500_000));
    // Nothing there.
    world.engine().toggle().unwrap();
    world.sleep(TEN_MINUTES);
    let deletion = world.engine().delete_last(Duration::from_secs(60));
    assert_eq!(deletion.unwrap().unwrap().phrases, 0);
}

#[test]
fn undoing_brings_back_a_dictation_that_was_settled_meanwhile() {
    let mut world = World::listening();
    let from = world.start_dictation("one");
    world.say(2.0);
    let to = world.now();
    world.engine().dictation_stopped("one", to);
    let deletion = world.engine().delete_last(TEN_MINUTES).unwrap().unwrap();
    world.save_dictation("one", from, to);
    assert!(world.dictations().is_empty() && world.talk().is_empty());
    assert!(world.engine().undo(deletion.id).unwrap());
    world.quiet(12.0);
    let shown = [world.talk(), world.dictations()].concat();
    assert_eq!(shown, ["word1"]);
}

#[test]
fn what_goes_in_history_goes_here_at_once_when_asked() {
    let mut world = World::listening();
    for session in ["one", "two"] {
        let from = world.start_dictation(session);
        world.say(2.0);
        world.save_dictation(session, from, world.now());
        world.quiet(5.0);
    }
    world.say(2.0);
    world.quiet(5.0);
    let talk = world.phrase_with("word3");
    world.engine().note_made("a-note", &[talk]).unwrap();
    let files = world.audio_files();

    let ids = ["history-one", "a-note", "unknown"].map(String::from);
    let copies = world.engine().copies_of(&ids).unwrap();
    assert_eq!(copies.len(), 1);
    assert_eq!(copies[0].text, "word1");
    let its = copies[0].audio.clone();
    assert!(!its.is_empty());
    // Nothing was touched by asking.
    assert_eq!(world.dictations(), ["word1", "word2"]);

    // There is no undo in History, so nothing waits for one.
    assert_eq!(world.engine().erase_copies_of(&ids).unwrap(), 1);
    let left = files - its.len();
    assert_eq!(world.audio_files(), left);
    let gone = |file: &String| !world.folder.path().join(file).exists();
    assert!(its.iter().all(gone));
    assert_eq!(world.dictations(), ["word2"]);
    assert_eq!(world.talk(), ["word3"]);
    assert!(world.engine().copies_of(&ids).unwrap().is_empty());
    assert_eq!(world.engine().erase_copies_of(&ids).unwrap(), 0);

    // And it stays so.
    world.quiet(12.0);
    world.crash();
    world.open();
    world.catch_up();
    assert_eq!(world.dictations(), ["word2"]);
    assert_eq!(world.talk(), ["word3"]);
    assert_eq!(world.audio_files(), left);
}

// ---- Reading ----

#[test]
fn a_day_has_what_was_said_and_what_was_not_heard() {
    let mut world = World::listening();
    world.say(2.0);
    world.quiet(5.0);
    world.engine().toggle().unwrap();
    let since = world.now();
    world.quiet(5.0);
    let today = moment(world.now()).date_naive();
    let day = world.engine().read_day(today).unwrap();
    assert_eq!(day.timeline.phrases.len(), 1);
    let open = day.open.unwrap();
    assert_eq!(open.reason.as_str(), "paused");
    let late = open.since.timestamp_micros() - since.0;
    assert!(late.abs() < 100_000, "{late}");
    for other in [today.pred_opt().unwrap(), today.succ_opt().unwrap()] {
        let day = world.engine().read_day(other).unwrap();
        assert!(day.timeline.phrases.is_empty() && day.open.is_none());
    }
}

#[test]
fn private_talk_is_left_out_of_a_note_and_counted() {
    let mut world = World::listening();
    world.busy = false;
    for _ in 0..3 {
        world.say(2.0);
        world.quiet(5.0);
    }
    world.make_text();
    world.make_text();
    let behind = world.engine().behind().unwrap().unwrap();
    assert_eq!(behind.phrases, 1);
    let items: Vec<_> = world
        .timeline()
        .phrases
        .iter()
        .map(|p| Item::Phrase(p.id))
        .collect();
    world.engine().set_private(&items[..1], true).unwrap();
    let note = world.engine().note_text(&items).unwrap();
    assert_eq!(
        (&note.text[..], note.private, note.missing),
        ("word2", 1, 1)
    );
    world.catch_up();
    assert!(world.engine().behind().unwrap().is_none());

    let find = |private| {
        let search = Search {
            words: "word1",
            from: None,
            to: None,
            private,
            limit: 10,
        };
        world.engine().search(&search).unwrap().len()
    };
    assert_eq!((find(true), find(false)), (1, 0));
    let Item::Phrase(id) = items[1] else {
        unreachable!()
    };
    let sound = world.engine().sound(id).unwrap().unwrap();
    assert!(!sound.samples.is_empty());
}

// ---- Keeping ----

#[test]
fn audio_that_is_not_kept_goes_once_there_is_text() {
    let mut world = World::listening();
    *world.app.keep.lock().unwrap() = Keep {
        audio: KeepFor::Days(0),
        ..FOREVER
    };
    world.busy = false;
    world.say(2.0);
    world.quiet(5.0);
    let from = world.start_dictation("one");
    world.say(2.0);
    world.save_dictation("one", from, world.now());
    world.say(2.0);
    world.quiet(5.0);
    assert!(world.audio_files() >= 2, "gone before there was text");
    world.catch_up();
    assert_eq!(world.audio_files(), 0);
    assert_eq!(world.talk(), ["word1", "word3"]);
}

#[test]
fn on_a_drive_that_is_nearly_full_only_text_stays() {
    let mut world = World::listening();
    world.say(2.0);
    world.quiet(5.0);
    world.disk.free.store(3 << 30, Ordering::Relaxed);
    world.quiet(65.0);
    world.say(2.0);
    world.quiet(5.0);
    let from = world.start_dictation("one");
    world.say(2.0);
    world.quiet(0.5);
    world.save_dictation("one", from, world.now());
    world.quiet(2.0);
    // What was there before stays: Keep decides about that.
    assert_eq!(world.talk(), ["word1", "word2"]);
    assert_eq!(world.dictations(), ["word3"]);
    assert_eq!(world.audio_files(), 1);
}

#[test]
fn what_is_older_than_keep_goes_at_the_start_and_daily() {
    let mut world = World::listening();
    *world.app.keep.lock().unwrap() = Keep {
        text: KeepFor::Days(30),
        audio: KeepFor::Days(30),
    };
    world.say(2.0);
    world.quiet(5.0);
    world.sleep(Duration::from_secs(29 * 86_400));
    world.say(2.0);
    world.quiet(5.0);
    assert_eq!(world.talk(), ["word1", "word2"]);
    world.sleep(Duration::from_secs(2 * 86_400));
    world.quiet(3.0);
    assert_eq!(world.talk(), ["word2"]);
    assert_eq!(world.audio_files(), 1);
    world.close();
    world.clock.forward(Duration::from_secs(40 * 86_400));
    world.open();
    world.quiet(3.0);
    assert!(world.talk().is_empty());
    assert_eq!(world.audio_files(), 0);
}

/// The setting works at once, and not only at the next daily look.
#[test]
fn another_keep_setting_works_at_once() {
    let mut world = World::listening();
    world.say(2.0);
    world.quiet(5.0);
    world.sleep(Duration::from_secs(40 * 86_400));
    world.say(2.0);
    world.quiet(5.0);
    assert_eq!(world.audio_files(), 2);
    let keep = |world: &World, keep| {
        *world.app.keep.lock().unwrap() = keep;
        world.engine().keep_changed();
    };
    let days = KeepFor::Days(30);
    keep(
        &world,
        Keep {
            text: days,
            audio: days,
        },
    );
    world.quiet(3.0);
    assert_eq!(world.talk(), ["word2"]);
    assert_eq!(world.audio_files(), 1);
    keep(
        &world,
        Keep {
            text: days,
            audio: KeepFor::Days(0),
        },
    );
    world.quiet(3.0);
    assert_eq!(world.talk(), ["word2"]);
    assert_eq!(world.audio_files(), 0);
}

// ---- Text ----

#[test]
fn three_failures_in_a_row_pause_the_text_and_get_another_try() {
    let mut world = World::listening();
    world.busy = false;
    for _ in 0..5 {
        world.say(1.0);
        world.quiet(4.0);
    }
    let failed = || Err(NoText::Failed("no".into()));
    world
        .speech
        .instead
        .lock()
        .unwrap()
        .extend([failed(), failed(), failed()]);
    world.catch_up();
    assert_eq!(*world.speech.asked.lock().unwrap(), 3);
    assert!(world.talk().is_empty());
    world.sleep(Duration::from_secs(590));
    assert!(!world.make_text());
    world.sleep(Duration::from_secs(11));
    world.catch_up();
    assert_eq!(world.talk(), ["word1", "word2", "word3", "word4", "word5"]);
}

#[test]
fn without_a_model_everything_waits() {
    let mut world = World::listening();
    world.busy = false;
    world.say(1.0);
    world.quiet(4.0);
    for _ in 0..5 {
        world
            .speech
            .instead
            .lock()
            .unwrap()
            .push_back(Err(NoText::NotNow));
        assert!(!world.make_text());
        world.clock.forward(Duration::from_secs(31));
    }
    assert!(world.make_text());
    assert_eq!(world.talk(), ["word1"]);
}

#[test]
fn made_up_and_empty_text_is_not_shown() {
    let mut world = World::listening();
    world.busy = false;
    for _ in 0..3 {
        world.say(1.0);
        world.quiet(4.0);
    }
    world.speech.instead.lock().unwrap().extend([
        Ok(Said::MadeUp("Thank you.".into())),
        Ok(Said::Text("  ".into())),
        Ok(Said::Nothing),
    ]);
    world.catch_up();
    let phrases = world.timeline().phrases;
    assert!(phrases.iter().all(|phrase| phrase.text.is_none()));
    // The recording stays whatever the text is.
    assert_eq!(world.audio_files(), 3);
    assert!(Rules::default() == world.parts().rules);
}

/// A file that can't be read is not deleted, and says nothing about the
/// speech engine.
#[test]
fn a_damaged_recording_stays_and_does_not_pause_the_text() {
    let mut world = World::listening();
    world.busy = false;
    for _ in 0..4 {
        world.say(1.0);
        world.quiet(4.0);
    }
    for phrase in &world.timeline().phrases[..3] {
        let path = world.folder.path().join(phrase.audio.as_ref().unwrap());
        std::fs::write(path, "not a recording").unwrap();
    }
    world.catch_up();
    assert_eq!(world.talk(), ["word4"]);
    world.crash();
    world.open();
    world.quiet(5.0);
    assert_eq!(world.audio_files(), 4);
}
