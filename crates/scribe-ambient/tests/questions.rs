//! The guest check and the call question, with the real listener, files and
//! database: nothing is recorded, transcribed or left on disk that nobody
//! agreed to, and a yes loses nothing.

mod common;

use std::{path::Path, slice::from_ref, time::Duration};

use common::World;
use scribe_ambient::{
    store::{GuestChoice, DATABASE_FILE},
    About, Answer, Away, QuestionId, Status, Turned,
};

const GUEST: Status = Status::Away(Away::Guest);
const CALL: Status = Status::Away(Away::Call);

fn asked(world: &World) -> QuestionId {
    world.engine().question().expect("nothing is asked").id
}

fn answer(world: &World, answer: Answer) {
    assert!(world.engine().answer(asked(world), answer).unwrap());
}

/// The app asked about now.
fn app(world: &World) -> Option<String> {
    match world.engine().question()?.about {
        About::Call { app } => Some(app),
        other => panic!("it asks about {other:?}"),
    }
}

/// Whether a word is anywhere in listening's folder: the database, its log,
/// or anything else.
fn on_disk(world: &World, word: &str) -> bool {
    fn look(folder: &Path, word: &[u8]) -> bool {
        std::fs::read_dir(folder).unwrap().any(|entry| {
            let path = entry.unwrap().path();
            if path.is_dir() {
                return look(&path, word);
            }
            let bytes = std::fs::read(path).unwrap();
            bytes.windows(word.len()).any(|part| part == word)
        })
    }
    look(world.folder.path(), word.as_bytes())
}

fn choices(world: &World) -> Vec<String> {
    let file = world.folder.path().join(DATABASE_FILE);
    let conn = rusqlite::Connection::open(file).unwrap();
    let mut rows = conn
        .prepare("SELECT choice FROM guest_checks ORDER BY id")
        .unwrap();
    let choices = rows.query_map([], |row| row.get(0)).unwrap();
    choices.map(Result::unwrap).collect()
}

/// Listening, one word said and stored, and an app opened the microphone
/// while another word was being said. Returns the first word.
fn a_call_begins(world: &mut World, name: &str) -> String {
    let before = world.say(2.0);
    world.quiet(5.0);
    world.app_opens(name);
    // It takes a moment until Windows says so.
    world.say(0.8);
    world.tell_users();
    before
}

// ---- The guest check ----

#[test]
fn nothing_is_recorded_from_the_press_until_everyone_said_yes() {
    let mut world = World::listening();
    let before = world.say(2.0);
    world.engine().someone_is_here().unwrap();
    assert!(world.room().open.is_none());
    assert_eq!(world.engine().status(), GUEST);
    let question = world.engine().question().unwrap();
    assert_eq!(
        (question.about, question.since),
        (About::Guest, world.now())
    );
    let tries = world.room().tries.len();

    let still_waits = |world: &mut World| {
        world.say(3.0);
        assert_eq!(world.room().tries.len(), tries, "it opened the microphone");
        assert_eq!(world.engine().status(), GUEST);
    };
    still_waits(&mut world);
    // The key asks again and answers nothing.
    assert_eq!(world.engine().toggle().unwrap(), Turned::GuestCheck);
    assert_eq!(world.engine().turn_on().unwrap(), Turned::GuestCheck);
    still_waits(&mut world);
    // Stay paused puts the question away, and the key brings it back.
    answer(&world, Answer::StayPaused);
    assert_eq!(world.engine().question(), None);
    still_waits(&mut world);
    assert_eq!(world.engine().toggle().unwrap(), Turned::GuestCheck);
    assert!(world.engine().question().is_some());
    // The PC sleeps, is locked and unlocked, and has another microphone.
    world.sleep(Duration::from_secs(3600));
    still_waits(&mut world);
    world.engine().set_away(Some(Away::Locked)).unwrap();
    world.engine().set_away(None).unwrap();
    world.engine().device_changed().unwrap();
    still_waits(&mut world);
    // Scribe is closed, and crashes.
    world.close();
    world.open();
    still_waits(&mut world);
    world.crash();
    world.open();
    still_waits(&mut world);

    // "Stay paused" was the last answer, so the key asks once more.
    assert_eq!(world.engine().question(), None);
    assert_eq!(world.engine().toggle().unwrap(), Turned::GuestCheck);
    answer(&world, Answer::EveryoneSaidYes);
    let after = world.say(2.0);
    world.quiet(5.0);
    assert_eq!(world.engine().status(), Status::Listening);
    assert_eq!(world.talk(), [before, after]);
    assert_eq!(
        choices(&world),
        ["someone_is_here", "stay_paused", "everyone_said_yes"]
    );
    // And yes stays yes.
    world.crash();
    world.open();
    world.quiet(1.0);
    assert_eq!(world.engine().status(), Status::Listening);
    assert_eq!(world.engine().question(), None);
}

#[test]
fn stay_paused_is_remembered_with_the_question_put_away() {
    let mut world = World::listening();
    world.engine().someone_is_here().unwrap();
    let pressed = world.now();
    answer(&world, Answer::StayPaused);
    world.crash();
    let tries = world.room().tries.len();
    world.open();
    world.say(3.0);
    assert_eq!(world.engine().question(), None);
    assert_eq!(world.engine().status(), GUEST);
    assert_eq!(world.room().tries.len(), tries);
    let (choice, at) = world.other_store().last_guest_check().unwrap().unwrap();
    assert_eq!(choice, GuestChoice::StayPaused);
    let late = at.timestamp_millis() - pressed.millis();
    assert!((-1..=1).contains(&late));
}

#[test]
fn a_yes_ends_the_check_and_no_pause() {
    let mut world = World::listening();
    world.engine().toggle().unwrap();
    world.engine().someone_is_here().unwrap();
    assert_eq!(world.engine().toggle().unwrap(), Turned::GuestCheck);
    answer(&world, Answer::EveryoneSaidYes);
    world.say(2.0);
    assert!(world.room().open.is_none());
    assert_eq!(world.engine().status(), Status::Paused { until: None });
    // A pause that ends by itself does not end the check.
    world.engine().toggle().unwrap();
    world.engine().pause_for(Duration::from_secs(5)).unwrap();
    world.engine().someone_is_here().unwrap();
    world.say(8.0);
    assert!(world.room().open.is_none());
    assert_eq!(world.engine().status(), GUEST);
}

#[test]
fn turned_off_nobody_is_asked_and_the_check_still_waits() {
    let mut world = World::listening();
    world.engine().someone_is_here().unwrap();
    world.engine().turn_off().unwrap();
    for _ in 0..2 {
        assert_eq!(world.engine().question(), None);
        assert_eq!(world.engine().status(), Status::Off);
        world.crash();
        world.open();
    }
    assert_eq!(world.engine().turn_on().unwrap(), Turned::GuestCheck);
    world.quiet(2.0);
    assert!(world.room().open.is_none());
    answer(&world, Answer::EveryoneSaidYes);
    assert_eq!(world.engine().turn_on().unwrap(), Turned::On);
}

/// Another program holds the database: the microphone is closed all the
/// same, and the choice is written down as soon as it can be.
#[test]
fn a_guest_does_not_wait_for_the_database() {
    let mut world = World::listening();
    world.busy = false;
    world.quiet(0.3);
    let file = world.folder.path().join(DATABASE_FILE);
    let holder = rusqlite::Connection::open(file).unwrap();
    holder.execute_batch("BEGIN IMMEDIATE").unwrap();
    let _ = world.engine().someone_is_here();
    assert!(world.room().open.is_none());
    assert_eq!(world.engine().status(), GUEST);
    holder.execute_batch("ROLLBACK").unwrap();
    drop(holder);
    world.engine().work();
    assert_eq!(choices(&world), ["someone_is_here"]);
}

// ---- Calls ----

#[test]
fn a_call_nobody_agreed_to_leaves_nothing_on_disk() {
    for how in ["no", "no answer", "paused", "closed", "crash", "a guest"] {
        let mut world = World::listening();
        let before = a_call_begins(&mut world, "Talk");
        assert!(world.room().open.is_none(), "{how}");
        assert_eq!(world.engine().status(), CALL);
        // The phrase that was cut is saved, held, and never transcribed.
        assert_eq!(world.audio_files(), 2);
        assert_eq!(world.other_store().held().unwrap().len(), 1);
        world.catch_up();
        assert_eq!(world.talk(), from_ref(&before));
        world.quiet(4.0);
        assert_eq!(app(&world).unwrap(), "Talk");
        world.say(2.0);
        match how {
            "no" => answer(&world, Answer::PauseForThisCall),
            "no answer" => {}
            "paused" => assert_eq!(world.engine().toggle().unwrap(), Turned::Off),
            "a guest" => world.engine().someone_is_here().unwrap(),
            "closed" => {
                world.close();
                assert_eq!(world.audio_files(), 1);
                world.open();
            }
            _ => {
                world.crash();
                assert_eq!(world.audio_files(), 2);
                world.open();
            }
        }
        world.app_closes("Talk");
        world.tell_users();
        world.quiet(4.0);
        world.catch_up();
        assert_eq!(world.audio_files(), 1, "{how}");
        assert!(world.other_store().held().unwrap().is_empty());
        assert!(on_disk(&world, &before));
        assert!(!on_disk(&world, "word2") && !on_disk(&world, "word3"));
        // It comes back by itself, if nothing else keeps it.
        let status = match how {
            "paused" => Status::Paused { until: None },
            "a guest" => GUEST,
            _ => Status::Listening,
        };
        assert_eq!(world.engine().status(), status, "{how}");
        assert_eq!(world.engine().question().is_some(), how == "a guest");
    }
}

/// What has its text already is erased as well when it turns out that the app
/// had the microphone by then.
#[test]
fn text_that_was_made_too_early_is_erased() {
    let mut world = World::listening();
    let before = world.say(2.0);
    world.quiet(5.0);
    world.app_opens("Talk");
    let during = world.say(2.0);
    world.quiet(5.0);
    assert_eq!(world.talk(), [before.clone(), during.clone()]);
    assert!(on_disk(&world, &during));
    world.tell_users();
    assert_eq!(world.talk(), from_ref(&before));
    world.quiet(4.0);
    answer(&world, Answer::PauseForThisCall);
    world.quiet(1.0);
    assert_eq!(world.talk(), [before]);
    assert!(!on_disk(&world, &during));
    assert_eq!(world.audio_files(), 1);
}

#[test]
fn a_yes_keeps_what_was_held_once_and_in_order() {
    let mut world = World::listening();
    let first = world.say(2.0);
    world.quiet(5.0);
    world.app_opens("Talk");
    let second = world.say(2.0);
    world.quiet(5.0);
    let third = world.say(0.8);
    world.tell_users();
    assert_eq!(world.talk(), from_ref(&first));
    world.quiet(4.0);
    let unheard = world.say(2.0);
    answer(&world, Answer::KeepListening);
    let fourth = world.say(2.0);
    world.quiet(5.0);
    world.catch_up();
    let all = [first, second, third, fourth];
    assert_eq!(world.talk(), all);
    assert_eq!(world.audio_files(), 4);
    assert!(!on_disk(&world, &unheard));
    // Neither a restart nor the end of the call changes that.
    world.app_closes("Talk");
    world.tell_users();
    world.quiet(5.0);
    world.crash();
    world.open();
    world.quiet(2.0);
    assert_eq!(world.talk(), all);
    let calls = world
        .stretches()
        .into_iter()
        .filter(|(why, _)| why == "call");
    assert_eq!(calls.count(), 1);
}

#[test]
fn a_yes_can_be_taken_back_and_keeps_what_was_agreed_to() {
    let mut world = World::listening();
    let before = a_call_begins(&mut world, "Talk");
    world.quiet(4.0);
    let id = asked(&world);
    answer(&world, Answer::KeepListening);
    let agreed = world.say(2.0);
    world.quiet(5.0);
    assert!(world.engine().answer(id, Answer::PauseForThisCall).unwrap());
    assert!(world.room().open.is_none());
    world.say(2.0);
    world.app_closes("Talk");
    world.tell_users();
    world.quiet(4.0);
    assert_eq!(world.engine().status(), Status::Listening);
    assert_eq!(world.talk(), [before, "word2".into(), agreed]);
}

#[test]
fn a_quick_look_at_the_microphone_is_no_question() {
    let mut world = World::listening();
    a_call_begins(&mut world, "Browser");
    world.quiet(1.0);
    world.app_closes("Browser");
    world.tell_users();
    for _ in 0..6 {
        world.quiet(1.0);
        assert_eq!(world.engine().question(), None);
    }
    assert_eq!(world.engine().status(), Status::Listening);
    assert_eq!(world.audio_files(), 1);
    assert!(!on_disk(&world, "word2"));
}

#[test]
fn several_apps_are_asked_about_one_by_one() {
    let mut world = World::listening();
    let before = a_call_begins(&mut world, "One");
    world.app_opens("Two");
    world.tell_users();
    world.quiet(4.0);
    assert_eq!(app(&world).unwrap(), "One");
    answer(&world, Answer::KeepListening);
    assert!(world.room().open.is_none(), "the other one is not settled");
    assert_eq!(app(&world).unwrap(), "Two");
    // It leaves without an answer: what both could hear goes with it.
    world.app_closes("Two");
    world.tell_users();
    world.quiet(4.0);
    assert_eq!(world.engine().status(), Status::Listening);
    assert_eq!(world.engine().question(), None);
    let after = world.say(2.0);
    world.quiet(5.0);
    assert_eq!(world.talk(), [before, after]);
    // A third one comes while the first is agreed to.
    world.app_opens("Three");
    world.tell_users();
    assert!(world.room().open.is_none());
    world.quiet(4.0);
    assert_eq!(app(&world).unwrap(), "Three");
}

#[test]
fn an_app_that_had_the_microphone_first_is_asked_about_before_anything_is_heard() {
    let mut world = World::new();
    world.app_opens("Talk");
    world.tell_users();
    world.quiet(5.0);
    assert_eq!(world.engine().question(), None, "listening is not used");
    assert_eq!(world.engine().toggle().unwrap(), Turned::On);
    assert_eq!(app(&world).unwrap(), "Talk");
    world.say(2.0);
    assert!(world.room().tries.is_empty());
    // The same at the start of Scribe.
    world.close();
    world.open();
    world.say(4.0);
    assert!(world.room().tries.is_empty());
    assert_eq!(app(&world).unwrap(), "Talk");
    answer(&world, Answer::KeepListening);
    let heard = world.say(2.0);
    world.quiet(5.0);
    assert_eq!(world.talk(), [heard]);
}

#[test]
fn paused_by_the_user_stays_paused_through_a_call() {
    let mut world = World::listening();
    world.engine().toggle().unwrap();
    let tries = world.room().tries.len();
    world.app_opens("Talk");
    world.tell_users();
    world.quiet(5.0);
    assert_eq!(world.engine().question(), None);
    world.app_closes("Talk");
    world.tell_users();
    world.quiet(5.0);
    assert_eq!(world.engine().status(), Status::Paused { until: None });
    assert_eq!(world.room().tries.len(), tries);
    // Turned on during a call that was refused, it asks again.
    world.engine().toggle().unwrap();
    world.app_opens("Talk");
    world.tell_users();
    world.quiet(4.0);
    answer(&world, Answer::PauseForThisCall);
    assert_eq!(world.engine().question(), None);
    world.engine().toggle().unwrap();
    assert_eq!(world.engine().toggle().unwrap(), Turned::On);
    assert_eq!(app(&world).unwrap(), "Talk");
    assert!(world.room().open.is_none());
}

#[test]
fn neither_the_lock_nor_sleep_answers_for_a_call() {
    let mut world = World::listening();
    a_call_begins(&mut world, "Talk");
    world.quiet(4.0);
    let id = asked(&world);
    world.engine().set_away(Some(Away::Locked)).unwrap();
    assert_eq!(world.engine().status(), Status::Away(Away::Locked));
    world.engine().set_away(None).unwrap();
    world.sleep(Duration::from_secs(600));
    world.quiet(2.0);
    assert_eq!(world.engine().status(), CALL);
    assert_eq!(asked(&world), id);
    assert!(world.room().open.is_none());
    // The guest check goes first, and leaves the call unanswered.
    world.engine().someone_is_here().unwrap();
    assert_eq!(world.engine().status(), GUEST);
    answer(&world, Answer::EveryoneSaidYes);
    assert!(world.room().open.is_none());
    assert_eq!(asked(&world), id);
}

/// Dictation has its own microphone, so it goes on whatever is asked.
#[test]
fn a_dictation_works_in_every_state_and_changes_none() {
    for state in ["guest", "stay paused", "call", "refused", "paused"] {
        let mut world = World::listening();
        world.say(1.0);
        match state {
            "guest" | "stay paused" => {
                world.engine().someone_is_here().unwrap();
                if state == "stay paused" {
                    answer(&world, Answer::StayPaused);
                }
            }
            "paused" => drop(world.engine().toggle().unwrap()),
            _ => {
                world.app_opens("Talk");
                world.tell_users();
                world.quiet(4.0);
                if state == "refused" {
                    answer(&world, Answer::PauseForThisCall);
                }
            }
        }
        world.quiet(1.0);
        let engine = world.engine();
        let was = (engine.status(), engine.question());
        let tries = world.room().tries.len();
        let from = world.start_dictation("one");
        world.say(2.0);
        let to = world.now();
        world.engine().dictation_stopped("one", to);
        world.save_dictation("one", from, to);
        world.quiet(3.0);
        let engine = world.engine();
        assert_eq!((engine.status(), engine.question()), was, "{state}");
        assert_eq!(world.room().tries.len(), tries, "{state}");
        // Listening did not hear it, so it is in History only.
        assert!(world.dictations().is_empty());
    }
}

/// The microphone closes the moment the app opens it, so nothing was heard of
/// the call, and the dictation that begins there is the user's own.
#[test]
fn a_call_that_was_never_heard_erases_nothing() {
    let mut world = World::listening();
    let before = world.say(2.0);
    world.quiet(5.0);
    world.app_opens("Talk");
    let from = world.start_dictation("one");
    world.tell_users();
    world.quiet(3.5);
    let word = world.say(2.0);
    world.app_closes("Talk");
    world.tell_users();
    world.quiet(4.0);
    let to = world.now();
    world.engine().dictation_stopped("one", to);
    world.save_dictation("one", from, to);
    world.quiet(3.0);
    world.catch_up();
    assert_eq!(world.dictations(), [word]);
    assert_eq!(world.talk(), [before]);
}

/// A call begins in the middle of a dictation: the dictation goes on, and
/// what the room microphone heard of it is held for both.
#[test]
fn a_call_during_a_dictation_keeps_or_erases_it_once() {
    for yes in [true, false] {
        let mut world = World::listening();
        world.quiet(2.0);
        let from = world.start_dictation("one");
        let first = world.say(1.5);
        world.app_opens("Talk");
        world.say(0.5);
        world.tell_users();
        let last = world.say(1.0);
        let to = world.now();
        world.engine().dictation_stopped("one", to);
        world.save_dictation("one", from, to);
        world.quiet(4.0);
        let reply = match yes {
            true => Answer::KeepListening,
            false => Answer::PauseForThisCall,
        };
        answer(&world, reply);
        world.quiet(3.0);
        world.catch_up();
        assert!(world.talk().is_empty(), "it was a dictation");
        assert!(world.other_store().held().unwrap().is_empty());
        let on_timeline = world.dictations();
        if yes {
            assert_eq!(on_timeline, [format!("{first} word2 {last}")]);
        } else {
            assert!(on_timeline.is_empty());
            assert_eq!(world.audio_files(), 0);
            for word in [&first, "word2", &last] {
                assert!(!on_disk(&world, word));
            }
        }
    }
}
