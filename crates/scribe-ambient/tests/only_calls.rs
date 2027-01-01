//! Calls are recorded, and listening is off, paused or was never set up. Only
//! a call that got its yes is ever heard: nothing before it, nothing after it
//! and nothing beside it.

mod common;

use std::{sync::atomic::Ordering, time::Duration};

use common::{moment, World};
use scribe_ambient::{
    audio::ServiceError,
    store::{Call, CallEnd, Keep, KeepFor, Side, CALLS_FOLDER},
    About, Answer, Away, CallApp, MayListen, QuestionId, RecordedCall, Status, Turned,
};

const PAUSED: Status = Status::Paused { until: None };

fn asked(world: &World) -> QuestionId {
    world.engine().question().expect("nothing is asked").id
}

fn answer(world: &World, answer: Answer) {
    assert!(world.engine().answer(asked(world), answer).unwrap());
}

fn recording(world: &World) -> RecordedCall {
    world.engine().recording().expect("nothing is recorded")
}

fn is_silent(world: &World) -> bool {
    world.room().open.is_none() && world.them().open.is_none()
}

fn calls(world: &World) -> Vec<Call> {
    let day = moment(world.now()).date_naive();
    world.engine().calls(day).unwrap()
}

fn lines(world: &World, call: &Call) -> Vec<(Side, String)> {
    world.catch_up();
    let whole = world.engine().whole_call(call.uuid).unwrap().unwrap();
    let phrases = whole.phrases.into_iter();
    let lines = phrases.filter_map(|line| Some((line.side, line.phrase.text?)));
    lines.collect()
}

/// An app takes the microphone, and keeps it for long enough to be asked
/// about.
fn rings(world: &mut World, app: &str) {
    world.app_opens(app);
    world.tell_users();
    world.quiet(4.0);
}

fn hangs_up(world: &mut World, app: &str) {
    world.app_closes(app);
    world.tell_users();
    world.quiet(4.0);
}

fn a_recorded_call() -> World {
    let mut world = World::only_calls();
    rings(&mut world, "Talk");
    answer(&world, Answer::RecordThisCall);
    world
}

/// Listening was set up, and the user paused it.
fn paused() -> World {
    let world = World::listening();
    *world.app.records.lock().unwrap() = true;
    assert_eq!(world.engine().toggle().unwrap(), Turned::Off);
    world
}

#[test]
fn only_the_call_is_heard() {
    for world in [World::only_calls(), paused()] {
        let mut world = world;
        let status = world.engine().status();
        let tries = world.room().tries.len();
        let before = world.say(2.0);
        rings(&mut world, "Talk");
        let unanswered = world.say(2.0);
        let question = world.engine().question().unwrap();
        assert_eq!(question.about, About::Call { app: "Talk".into() });
        let offered = [Answer::RecordThisCall, Answer::PauseForThisCall];
        assert_eq!(question.answers, offered);
        assert!(!world
            .engine()
            .answer(question.id, Answer::KeepListening)
            .unwrap());
        assert_eq!(world.room().tries.len(), tries, "the microphone was opened");
        assert!(world.them().tries.is_empty());
        assert!(!world.folder.path().join(CALLS_FOLDER).exists());

        answer(&world, Answer::RecordThisCall);
        assert!(world.room().open.is_some() && world.them().open.is_some());
        assert_eq!(recording(&world).app, "Talk");
        assert_eq!(world.engine().status(), status);
        let mine = world.say(2.0);
        world.quiet_call(5.0);
        let theirs = world.they_say(2.0);
        world.quiet_call(5.0);
        let id = recording(&world).id;
        assert!(world.engine().stop_recording(id).unwrap());
        assert!(is_silent(&world));
        let after = world.say(2.0);
        hangs_up(&mut world, "Talk");
        let later = world.say(5.0);

        assert_eq!(world.engine().status(), status);
        assert!(is_silent(&world) && world.engine().question().is_none());
        let [call] = &calls(&world)[..] else {
            panic!("not one call");
        };
        assert_eq!(call.ended_by, Some(CallEnd::Stopped));
        let said = [(Side::Me, mine), (Side::Them, theirs)];
        assert_eq!(lines(&world, call), said);
        let talk = world.talk();
        for unheard in [before, unanswered, after, later] {
            assert!(!talk.contains(&unheard));
        }
        assert_eq!((world.audio_files(), world.call_files()), (0, 2));
        // Nothing looks like a day that was listened to either.
        if status == Status::Off {
            assert!(world.stretches().is_empty());
        }
    }
}

#[test]
fn not_this_call_is_about_this_call() {
    let mut world = World::only_calls();
    rings(&mut world, "Talk");
    answer(&world, Answer::PauseForThisCall);
    world.say(10.0);
    assert_eq!(world.engine().question(), None);
    assert!(world.room().tries.is_empty() && calls(&world).is_empty());
    hangs_up(&mut world, "Talk");
    rings(&mut world, "Talk");
    answer(&world, Answer::RecordThisCall);
    assert!(world.room().open.is_some());
}

#[test]
fn without_the_switch_nobody_is_asked() {
    let mut world = World::only_calls();
    *world.app.records.lock().unwrap() = false;
    world.engine().records_calls_changed().unwrap();
    rings(&mut world, "Talk");
    world.say(10.0);
    assert_eq!(world.engine().question(), None);
    // Turned on during the call, it is asked about at once.
    *world.app.records.lock().unwrap() = true;
    world.engine().records_calls_changed().unwrap();
    answer(&world, Answer::RecordThisCall);
    world.say(2.0);
    // And off: that is the end.
    *world.app.records.lock().unwrap() = false;
    world.engine().records_calls_changed().unwrap();
    assert!(is_silent(&world) && world.engine().recording().is_none());
    assert_eq!(calls(&world)[0].ended_by, Some(CallEnd::Stopped));
    assert_eq!(world.engine().question(), None);
}

/// How it ends, what the call says about it, and whether the rest of the call
/// is asked about when that is over.
type End = (&'static str, fn(&mut World), CallEnd, bool);

const ENDS: [End; 8] = [
    (
        "the app closed",
        |world| {
            *world.app.call_app.lock().unwrap() = CallApp::Closed;
            world.quiet_call(1.5);
        },
        CallEnd::AppClosed,
        false,
    ),
    (
        "locked",
        |world| {
            world.engine().set_away(Some(Away::Locked)).unwrap();
            assert!(is_silent(world));
            world.say(2.0);
            world.engine().set_away(None).unwrap();
        },
        CallEnd::Locked,
        true,
    ),
    (
        "a guest who agrees",
        |world| {
            world.engine().someone_is_here().unwrap();
            assert!(is_silent(world));
            assert_eq!(world.engine().question().unwrap().about, About::Guest);
            answer(world, Answer::EveryoneSaidYes);
        },
        CallEnd::Stopped,
        true,
    ),
    (
        "a guest who does not",
        |world| {
            world.engine().someone_is_here().unwrap();
            answer(world, Answer::StayPaused);
        },
        CallEnd::Stopped,
        false,
    ),
    (
        "the key",
        |world| {
            let turned = world.engine().toggle().unwrap();
            assert_eq!(turned, Turned::CallStopped);
        },
        CallEnd::Stopped,
        false,
    ),
    (
        "a full drive",
        |world| {
            world.disk.free.store(0, Ordering::Relaxed);
            world.quiet_call(65.0);
        },
        CallEnd::DiskFull,
        false,
    ),
    (
        "the app let go",
        |world| {
            world.app_closes("Talk");
            world.tell_users();
            world.quiet_call(185.0);
        },
        CallEnd::AppLetGo,
        false,
    ),
    (
        "both threads died",
        |world| {
            for side in Side::BOTH {
                world.break_side(side, Some(ServiceError::Gone));
            }
            world.quiet_call(1.5);
        },
        CallEnd::Problem,
        false,
    ),
];

#[test]
fn it_ends_as_with_listening_on() {
    for (how, end, by, asks) in ENDS {
        let mut world = a_recorded_call();
        world.say(2.0);
        world.quiet_call(3.0);
        end(&mut world);
        assert!(is_silent(&world), "{how}");
        assert_eq!(world.engine().recording(), None, "{how}");
        let tries = world.room().tries.len();
        world.say(5.0);
        assert_eq!(world.room().tries.len(), tries, "{how}");
        assert_eq!(world.engine().status(), Status::Off, "{how}");
        assert_eq!(world.engine().question().is_some(), asks, "{how}");
        let [call] = &calls(&world)[..] else {
            panic!("{how}: not one call");
        };
        assert_eq!(call.ended_by, Some(by), "{how}");
        assert_eq!(lines(&world, call).len(), 1, "{how}");
    }
    // Scribe closes.
    let mut world = a_recorded_call();
    world.say(2.0);
    world.close();
    world.open();
    assert_eq!(calls(&world)[0].ended_by, Some(CallEnd::Quit));
    assert!(is_silent(&world) && world.engine().recording().is_none());
}

#[test]
fn during_a_recording_the_key_only_ever_stops() {
    let mut world = paused();
    rings(&mut world, "Talk");
    answer(&world, Answer::RecordThisCall);
    let tries = world.room().tries.len();
    assert_eq!(world.engine().toggle().unwrap(), Turned::CallStopped);
    world.say(3.0);
    assert!(is_silent(&world) && world.room().tries.len() == tries);
    assert_eq!(world.engine().status(), PAUSED);
    assert_eq!(world.engine().question(), None);
    // Once more is what it always was, and the call is asked about again.
    assert_eq!(world.engine().toggle().unwrap(), Turned::On);
    assert_eq!(world.engine().status(), Status::Away(Away::Call));
    assert_eq!(world.engine().question().unwrap().answers.len(), 3);
    answer(&world, Answer::RecordThisCall);
    // This one began with listening on: the key turns off both.
    assert_eq!(world.engine().toggle().unwrap(), Turned::Off);
    assert!(is_silent(&world) && world.engine().recording().is_none());
    assert_eq!(world.engine().status(), PAUSED);
}

#[test]
fn listening_turned_on_waits_for_the_end_of_the_call() {
    let turns: [fn(&mut World); 2] = [
        |world| assert_eq!(world.engine().turn_on().unwrap(), Turned::On),
        // A pause until a time is over.
        |world| world.quiet_call(20.0),
    ];
    for turn_on in turns {
        let mut world = World::listening();
        *world.app.records.lock().unwrap() = true;
        world.engine().pause_for(Duration::from_secs(20)).unwrap();
        rings(&mut world, "Talk");
        answer(&world, Answer::RecordThisCall);
        let id = recording(&world).id;
        turn_on(&mut world);
        assert_eq!(world.engine().status(), Status::Away(Away::Call));
        let mine = world.say(2.0);
        world.quiet_call(3.0);
        assert_eq!(recording(&world).id, id);
        *world.app.call_app.lock().unwrap() = CallApp::Closed;
        hangs_up(&mut world, "Talk");
        world.quiet(2.0);
        assert_eq!(world.engine().status(), Status::Listening);
        let after = world.say(2.0);
        world.quiet(5.0);
        let call = &calls(&world)[0];
        assert_eq!(lines(&world, call), [(Side::Me, mine)]);
        assert!(world.talk().contains(&after));
    }
}

/// Neither during a call nor without one.
#[test]
fn nobody_is_asked_whether_they_are_still_there() {
    let mut world = a_recorded_call();
    world.touch();
    world.busy = false;
    let looks = *world.app.looks.lock().unwrap();
    for _ in 0..30 {
        world.quiet_call(60.0);
        assert_eq!(world.engine().question(), None);
    }
    assert!(recording(&world).let_go.is_none());
    hangs_up(&mut world, "Talk");
    world.quiet(300.0);
    world.quiet(1_500.0);
    assert_eq!(world.engine().question(), None);
    assert_eq!(*world.app.looks.lock().unwrap(), looks);
    assert!(is_silent(&world));
}

#[test]
fn a_dictation_is_on_the_timeline_only_from_within_a_call() {
    let mut world = World::only_calls();
    let dictate = |world: &mut World, session: &str| {
        let from = world.start_dictation(session);
        let words = world.say(2.0);
        let to = world.now();
        world.engine().dictation_stopped(session, to);
        world.save_dictation(session, from, to);
        world.quiet_call(3.0);
        words
    };
    dictate(&mut world, "before");
    rings(&mut world, "Talk");
    answer(&world, Answer::RecordThisCall);
    let inside = dictate(&mut world, "inside");
    let id = recording(&world).id;
    assert!(world.engine().stop_recording(id).unwrap());
    dictate(&mut world, "after");
    assert_eq!(world.dictations(), [inside]);
}

#[test]
fn what_is_kept_no_longer_goes_and_so_do_the_last_minutes() {
    let mut world = a_recorded_call();
    world.say(2.0);
    world.quiet_call(5.0);
    let id = recording(&world).id;
    assert!(world.engine().stop_recording(id).unwrap());
    world.catch_up();
    hangs_up(&mut world, "Talk");
    let files = world.call_files();
    assert!(files > 0);
    world.engine().work();
    world.clock.forward(Duration::from_secs(2 * 24 * 3600));
    *world.app.keep.lock().unwrap() = Keep {
        text: KeepFor::Days(1),
        audio: KeepFor::Days(1),
    };
    world.engine().keep_changed();
    world.quiet(3.0);
    assert_eq!(world.call_files(), 0);
    assert!(world.timeline().phrases.is_empty());

    rings(&mut world, "Talk");
    answer(&world, Answer::RecordThisCall);
    world.say(2.0);
    world.quiet_call(2.0);
    let ten = Duration::from_secs(600);
    let deleted = world.engine().delete_last(ten).unwrap();
    assert_eq!(deleted.map(|deleted| deleted.phrases), Some(1));
    assert!(world.timeline().phrases.is_empty());
}

#[test]
fn a_crash_ends_the_call_and_loses_nothing_that_was_said() {
    let mut world = a_recorded_call();
    let mine = world.say(2.0);
    world.quiet_call(5.0);
    let theirs = world.they_say(2.0);
    world.crash();
    world.open();
    assert!(is_silent(&world) && world.engine().recording().is_none());
    assert_eq!(world.engine().status(), Status::Off);
    let call = calls(&world).pop().unwrap();
    assert!(call.ended_at.is_some());
    let said = [(Side::Me, mine), (Side::Them, theirs)];
    assert_eq!(lines(&world, &call), said);
    // The app is still on it: a new yes is needed.
    world.quiet(4.0);
    assert!(is_silent(&world));
    answer(&world, Answer::RecordThisCall);
    assert_eq!(calls(&world).len(), 2);
}

#[test]
fn a_call_that_began_with_listening_ends_with_it() {
    let ends: [fn(&World); 4] = [
        |world| world.engine().turn_off().unwrap(),
        |world| assert_eq!(world.engine().toggle().unwrap(), Turned::Off),
        |world| world.engine().pause_for(Duration::from_secs(60)).unwrap(),
        |world| {
            *world.app.may.lock().unwrap() = MayListen::SetupFirst;
            assert_eq!(world.engine().turn_on().unwrap(), Turned::On);
        },
    ];
    for (at, end) in ends.into_iter().enumerate() {
        let mut world = World::listening();
        *world.app.records.lock().unwrap() = true;
        rings(&mut world, "Talk");
        answer(&world, Answer::RecordThisCall);
        world.say(2.0);
        end(&world);
        world.quiet_call(1.5);
        assert!(is_silent(&world), "{at}");
        assert_eq!(calls(&world)[0].ended_by, Some(CallEnd::Stopped), "{at}");
        // And it is not asked about again: this call had its answer.
        assert_eq!(world.engine().question(), None, "{at}");
    }
}
