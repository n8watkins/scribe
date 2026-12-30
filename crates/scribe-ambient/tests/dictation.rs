//! Dictation goes first, and the Timeline shows it once.

mod common;

use std::{thread, time::Duration};

use common::World;
use scribe_ambient::{
    audio::Time,
    store::{NewDictation, SavedAs},
    Dictated, Status,
};

#[test]
fn a_saved_dictation_stands_for_what_was_said_during_it() {
    for saved_as in [SavedAs::Text, SavedAs::Note, SavedAs::Audio] {
        let mut world = World::listening();
        let before = world.say(3.0);
        // No pause: the key goes down in the middle of the talk.
        let from = world.start_dictation("one");
        world.say(4.0);
        world.quiet(5.0);
        world.say(2.0);
        let to = world.now();
        world.engine().dictation_stopped("one", to);
        let after = world.say(3.0);
        world.quiet(5.0);
        // It is still being saved: the Timeline shows neither.
        assert!(world.dictations().is_empty());
        assert!(!world.talk().join(" ").contains("word2"));
        let saved = NewDictation {
            saved_as,
            ..world.dictated("one", from, to)
        };
        world.engine().dictation_saved("one", saved);
        world.catch_up();
        assert_eq!(world.dictations(), ["word2 word3"], "{saved_as:?}");
        assert_eq!(world.talk(), [before, after]);
        assert!(world.stretches().iter().all(|(why, _)| why == "paused"));
    }
}

#[test]
fn a_cancelled_dictation_is_ordinary_talk() {
    let mut world = World::listening();
    world.quiet(1.0);
    world.start_dictation("one");
    let said = world.say(3.0);
    world.quiet(1.0);
    // Escape: there is no "stopped" before it.
    world.cancel_dictation("one");
    let after = world.say(2.0);
    world.quiet(5.0);
    world.catch_up();
    assert_eq!(world.talk(), [said, after]);
    assert!(world.dictations().is_empty());
}

#[test]
fn a_very_short_dictation_after_silence_is_shown_once() {
    let mut world = World::listening();
    let before = world.say(2.0);
    world.quiet(6.0);
    let from = world.start_dictation("one");
    world.say(0.4);
    let to = world.now();
    world.engine().dictation_stopped("one", to);
    world.save_dictation("one", from, to);
    world.quiet(6.0);
    world.catch_up();
    assert_eq!(world.talk(), [before]);
    assert_eq!(world.dictations(), ["word2"]);
}

/// The next one starts while the last is still being saved, three times over,
/// and they are saved in any order.
#[test]
fn dictations_in_quick_succession_each_get_their_own_words() {
    for order in [[0, 1, 2], [2, 1, 0], [1, 0, 2], [2, 0, 1]] {
        let mut world = World::listening();
        let mut times = Vec::new();
        for session in ["zero", "one", "two"] {
            let from = world.start_dictation(session);
            world.say(1.5);
            let to = world.now();
            world.engine().dictation_stopped(session, to);
            times.push((session, from, to));
        }
        let after = world.say(1.5);
        world.quiet(4.0);
        for at in order {
            let (session, from, to) = times[at];
            world.save_dictation(session, from, to);
        }
        world.catch_up();
        assert_eq!(world.dictations(), ["word1", "word2", "word3"], "{order:?}");
        assert_eq!(world.talk(), [after]);
    }
}

/// The next recording begins before Scribe says that the last one ended, and
/// its start is reported late.
#[test]
fn a_start_that_is_reported_late_counts_from_when_it_was() {
    let mut world = World::listening();
    let from = world.start_dictation("one");
    world.say(2.0);
    let to = world.now();
    world.engine().dictation_stopped("one", to);
    // The second one has begun, and is over before anyone says so.
    world.say(2.0);
    world.quiet(3.0);
    let end = world.now();
    world.say(2.5);
    world.save_dictation("one", from, to);
    let mut dictations = world.app.dictations.lock().unwrap();
    dictations.insert("two".into(), Dictated::Underway);
    drop(dictations);
    world.engine().dictation_started("two", to);
    world.engine().dictation_stopped("two", end);
    world.save_dictation("two", to, end);
    world.quiet(4.0);
    world.catch_up();
    assert_eq!(world.dictations(), ["word1", "word2"]);
    assert_eq!(world.talk(), ["word3"]);
}

#[test]
fn no_text_is_made_from_the_key_until_the_dictation_is_saved() {
    let mut world = World::listening();
    world.busy = false;
    world.say(2.0);
    world.quiet(5.0);
    let from = world.start_dictation("one");
    assert_eq!(*world.speech.stepped_aside.lock().unwrap(), 1);
    assert!(!world.make_text());
    world.say(2.0);
    let to = world.now();
    world.engine().dictation_stopped("one", to);
    assert!(!world.make_text());
    // Another one starts before that one is saved.
    world.start_dictation("two");
    world.save_dictation("one", from, to);
    assert!(!world.make_text());
    world.cancel_dictation("two");
    assert_eq!(*world.speech.asked.lock().unwrap(), 0);
    world.catch_up();
    assert_eq!(world.talk(), ["word1"]);
}

#[test]
fn a_phrase_being_transcribed_steps_aside_and_waits() {
    let mut world = World::listening();
    world.busy = false;
    world.say(2.0);
    world.quiet(5.0);
    // More often than what would pause the text for ten minutes.
    for round in 0..5 {
        *world.speech.slow.lock().unwrap() = true;
        let session = format!("round {round}");
        thread::scope(|scope| {
            let text = scope.spawn(|| world.engine().make_text());
            while !*world.speech.busy.lock().unwrap() {
                thread::yield_now();
            }
            world.start_dictation(&session);
            assert!(!text.join().unwrap());
        });
        world.cancel_dictation(&session);
    }
    *world.speech.slow.lock().unwrap() = false;
    // It was no failure, so it is the next one at once.
    assert!(world.make_text());
    assert_eq!(world.talk(), ["word1"]);
}

/// Its event got lost: the engine asks, so nothing waits for good.
#[test]
fn a_dictation_nobody_reports_is_asked_about() {
    let mut world = World::listening();
    let from = world.start_dictation("one");
    world.say(2.0);
    let to = world.now();
    world.engine().dictation_stopped("one", to);
    world.save_in_history("one", from, to);
    world.quiet(50.0);
    assert!(world.dictations().is_empty());
    world.quiet(12.0);
    assert_eq!(world.dictations(), ["word1"]);
}

/// One that takes very long to be saved no longer keeps text waiting; its own
/// phrases stay held.
#[test]
fn text_does_not_wait_for_ever_for_a_dictation() {
    let mut world = World::listening();
    let from = world.start_dictation("one");
    world.say(2.0);
    let to = world.now();
    world.engine().dictation_stopped("one", to);
    let after = world.say(2.0);
    world.quiet(5.0);
    world.sleep(Duration::from_secs(590));
    world.quiet(1.0);
    assert!(world.talk().is_empty());
    world.quiet(10.0);
    assert_eq!(world.talk(), ["word2"]);
    world.save_dictation("one", from, to);
    assert_eq!(world.dictations(), ["word1"]);
    assert_eq!(world.talk(), [after]);
}

#[test]
fn a_dictation_while_listening_is_off_is_not_on_the_timeline() {
    let mut world = World::listening();
    world.say(1.0);
    world.engine().toggle().unwrap();
    world.catch_up();
    let from = world.start_dictation("one");
    world.say(2.0);
    let to = world.now();
    world.engine().dictation_stopped("one", to);
    world.save_dictation("one", from, to);
    assert!(world.dictations().is_empty());
    // Turned on when it is over and still being saved.
    let from = world.start_dictation("saving");
    world.say(2.0);
    let to = world.now();
    world.engine().dictation_stopped("saving", to);
    world.engine().toggle().unwrap();
    world.save_dictation("saving", from, to);
    assert!(world.dictations().is_empty());
    world.engine().toggle().unwrap();
    // Turned on in the middle, and off in the middle.
    let from = world.start_dictation("two");
    world.say(2.0);
    world.engine().toggle().unwrap();
    world.say(2.0);
    world.save_dictation("two", from, world.now());
    let from = world.start_dictation("three");
    world.say(2.0);
    world.engine().toggle().unwrap();
    world.say(2.0);
    world.save_dictation("three", from, world.now());
    world.catch_up();
    assert_eq!(world.dictations(), ["word4 word5", "word6 word7"]);
    assert_eq!(world.talk(), ["word1"]);
}

/// "Transcribe anyway", hours later: History saves it with the first times
/// under another session.
#[test]
fn text_that_comes_later_takes_the_place_of_the_talk() {
    let mut world = World::listening();
    let from = world.start_dictation("one");
    world.say(2.0);
    let to = world.now();
    world.engine().dictation_stopped("one", to);
    world.engine().dictation_gone("one");
    world.quiet(5.0);
    assert_eq!(world.talk(), ["word1"]);
    let saved = world.dictated("one", from, to);
    world.engine().dictation_saved("another", saved.clone());
    assert_eq!(world.dictations(), ["word1"]);
    assert!(world.talk().is_empty());
    // Transcribed again: still one, with the new text.
    let again = NewDictation {
        text: "better".into(),
        ..saved
    };
    world.engine().dictation_saved("a third", again);
    assert_eq!(world.dictations(), ["better"]);
}

/// The crash comes at each point of a dictation; the app knows afterwards
/// what became of it.
#[test]
fn a_crash_during_a_dictation_is_settled_at_the_next_start() {
    for (point, dictations, talk) in [
        // While recording: the recording is lost, the talk is not.
        ("recording", vec![], vec!["word1", "word2"]),
        // Over, and never saved.
        ("stopped", vec![], vec!["word1", "word2"]),
        // Saved in History, and the engine never heard of it.
        ("saved", vec!["word2"], vec!["word1"]),
        ("told", vec!["word2"], vec!["word1"]),
    ] {
        let mut world = World::listening();
        world.busy = false;
        world.say(3.0);
        let from = world.start_dictation("one");
        world.say(3.0);
        world.quiet(4.0);
        let to = world.now();
        if point != "recording" {
            world.engine().dictation_stopped("one", to);
        }
        if point == "saved" {
            world.save_in_history("one", from, to);
        }
        if point == "told" {
            world.save_dictation("one", from, to);
        }
        world.crash();
        world.clock.forward(Duration::from_secs(60));
        world.open();
        world.catch_up();
        assert_eq!(world.dictations(), dictations, "{point}");
        assert_eq!(world.talk(), talk, "{point}");
        // A second start changes nothing.
        world.close();
        world.open();
        world.catch_up();
        assert_eq!(world.dictations(), dictations, "{point}");
        assert_eq!(world.talk(), talk, "{point}");
    }
}

/// Found by a busy day: settling the lost dictation at the start is no reason
/// to think that the listening thread died.
#[test]
fn a_dictation_right_after_a_crash_in_another_one_is_cut_off_cleanly() {
    let mut world = World::listening();
    world.start_dictation("lost");
    world.say(2.0);
    world.crash();
    world.quiet(3.0);
    world.open();
    assert_eq!(world.engine().status(), Status::Starting);
    let before = world.say(0.8);
    let from = world.start_dictation("one");
    world.say(3.0);
    world.save_dictation("one", from, world.now());
    world.quiet(5.0);
    world.catch_up();
    assert_eq!(world.talk(), ["word1".to_string(), before]);
    assert_eq!(world.dictations(), ["word3"]);
    assert!(world.app.news.lock().unwrap().is_empty());
}

/// A phrase whose row was lost in the crash is found as a file after its
/// dictation was stored.
#[test]
fn a_phrase_found_after_its_dictation_was_stored_joins_it() {
    let mut world = World::listening();
    let from = world.start_dictation("one");
    world.say(3.0);
    let to = world.now();
    // The engine stored the dictation, but not the phrase.
    world.break_ears(Some(scribe_ambient::audio::ServiceError::Stuck));
    world.save_dictation("one", from, to);
    assert_eq!(world.dictations(), ["word1"]);
    world.crash();
    world.open();
    world.catch_up();
    assert_eq!(world.dictations(), ["word1"]);
    assert!(world.talk().is_empty());
    assert_eq!(world.audio_files(), 1);
}

#[test]
fn impossible_times_leave_the_talk_alone() {
    let mut world = World::listening();
    let from = world.start_dictation("one");
    world.say(2.0);
    let before = Time(from.0 - 5_000_000);
    world.save_dictation("one", from, before);
    world.quiet(5.0);
    world.catch_up();
    assert_eq!(world.talk(), ["word1"]);
    assert!(world.dictations().is_empty());
}
