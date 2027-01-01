//! Recording a call, with made-up devices, a made-up clock and the real
//! listeners, files and database: nothing is opened or written before the
//! yes, nothing is recorded after the end, the room and a call are never
//! heard at the same time (the made-up microphone refuses to be opened
//! twice), and a crash at any step leaves nothing behind that is not whole.

mod common;

use std::{path::Path, sync::atomic::Ordering, time::Duration};

use common::{moment, World};
use scribe_ambient::{
    audio::{call_sound::Captures, Reason as Why, ServiceError, Space, Time},
    store::{self, Call, CallEnd, Reason, Side, WholeCall, DATABASE_FILE},
    About, Answer, Away, CallApp, Error, Heard, MayListen, News, Problem, QuestionId, RecordedCall,
    Status, Turned,
};

const CALL: Status = Status::Away(Away::Call);
const GUEST: Status = Status::Away(Away::Guest);
const TEN_MINUTES: Duration = Duration::from_secs(600);

fn asked(world: &World) -> QuestionId {
    world.engine().question().expect("nothing is asked").id
}

fn can_record(world: &World, can: bool) {
    *world.app.records.lock().unwrap() = can;
}

/// An app has opened the microphone and is asked about.
fn a_call_is_asked_about() -> World {
    let mut world = World::listening();
    can_record(&world, true);
    world.app_opens("Talk");
    world.tell_users();
    world.quiet(4.0);
    world
}

/// The yes was given just now.
fn a_recorded_call() -> World {
    let world = a_call_is_asked_about();
    yes(&world);
    world
}

fn yes(world: &World) {
    let question = asked(world);
    let answer = Answer::RecordThisCall;
    assert!(world.engine().answer(question, answer).unwrap());
}

fn recording(world: &World) -> RecordedCall {
    world.engine().recording().expect("nothing is recorded")
}

fn nothing_is_open(world: &World) -> bool {
    world.room().open.is_none() && world.them().open.is_none()
}

fn calls(world: &World) -> Vec<Call> {
    let day = moment(world.now()).date_naive();
    world.engine().calls(day).unwrap()
}

/// The newest one.
fn whole(world: &World) -> WholeCall {
    let call = calls(world).pop().expect("no call is stored");
    world.engine().whole_call(call.uuid).unwrap().unwrap()
}

fn lines(world: &World) -> Vec<(Side, String)> {
    world.catch_up();
    let phrases = whole(world).phrases.into_iter();
    let lines = phrases.filter_map(|line| Some((line.side, line.phrase.text?)));
    lines.collect()
}

fn me(word: &str) -> (Side, String) {
    (Side::Me, word.into())
}

fn them(word: &str) -> (Side, String) {
    (Side::Them, word.into())
}

fn ended(world: &World) -> (CallEnd, Time) {
    let call = whole(world).call;
    let at = Time(call.ended_at.unwrap().timestamp_micros());
    (call.ended_by.unwrap(), at)
}

/// The database counts in milliseconds.
fn is_at(time: Time, expected: Time) -> bool {
    (time.0 - expected.0).abs() <= 1_000
}

/// The gaps of one side: why, and how many seconds, rounded.
fn gaps(world: &World, side: Side) -> Vec<(Reason, i64)> {
    let gaps = whole(world).gaps.into_iter();
    let gaps = gaps.filter(|line| line.side == side).map(|line| {
        let length = line.gap.ended_at.unwrap() - line.gap.started_at;
        let seconds = (length.num_milliseconds() as f64 / 1e3).round() as i64;
        (line.gap.reason.unwrap(), seconds)
    });
    gaps.collect()
}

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

/// Every sound of a call has a row and every row its sound, and no call
/// claims to go on.
fn nothing_is_half_done(world: &World, when: &str) {
    let mut sounds = 0;
    for call in calls(world) {
        assert!(call.ended_at.is_some(), "{when}: a call goes on");
        assert!(call.started_at <= call.ended_at.unwrap(), "{when}");
        let whole = world.engine().whole_call(call.uuid).unwrap().unwrap();
        for line in &whole.phrases {
            let sound = world.engine().sound(line.phrase.id).unwrap();
            assert!(sound.is_some(), "{when}: a phrase without its sound");
        }
        for line in &whole.gaps {
            assert!(line.gap.ended_at.is_some(), "{when}: a gap goes on");
        }
        sounds += whole.phrases.len();
    }
    assert_eq!(world.call_files(), sounds, "{when}: a sound without a row");
}

// ---- The yes ----

#[test]
fn it_is_refused_until_the_app_can_do_it() {
    let mut world = a_call_is_asked_about();
    can_record(&world, false);
    let id = asked(&world);
    let tries = world.room().tries.len();
    assert!(!world.engine().answer(id, Answer::RecordThisCall).unwrap());
    world.say(3.0);
    assert_eq!(world.engine().recording(), None);
    let question = world.engine().question().unwrap();
    assert_eq!(question.id, id);
    let others = [Answer::KeepListening, Answer::PauseForThisCall];
    assert_eq!(question.answers, others);
    assert_eq!(world.engine().status(), CALL);
    assert!(calls(&world).is_empty() && world.call_files() == 0);
    assert!(nothing_is_open(&world));
    assert_eq!(world.room().tries.len(), tries);
    assert!(world.them().tries.is_empty());
    // The other answers are as they were.
    assert!(world.engine().answer(id, Answer::KeepListening).unwrap());
    assert!(world.room().open.is_some());
}

#[test]
fn nothing_is_opened_or_written_before_the_yes() {
    let mut world = World::listening();
    can_record(&world, true);
    let before = world.say(2.0);
    world.quiet(5.0);
    world.app_opens("Talk");
    // It takes a moment until Windows says so.
    let held = world.say(0.8);
    world.tell_users();
    let tries = world.room().tries.len();
    let unheard = world.say(6.0);
    assert!(nothing_is_open(&world));
    assert_eq!(world.room().tries.len(), tries);
    assert!(world.them().tries.is_empty());
    assert!(calls(&world).is_empty() && world.call_files() == 0);
    assert!(!world.folder.path().join(store::CALLS_FOLDER).exists());

    let at = world.now();
    yes(&world);
    assert!(world.room().open.is_some() && world.them().open.is_some());
    let mine = world.say(2.0);
    world.quiet_call(5.0);
    let theirs = world.they_say(2.0);
    world.quiet_call(5.0);
    assert_eq!(lines(&world), [me(&mine), them(&theirs)]);
    let call = whole(&world).call;
    assert_eq!((&*call.app_key, &*call.app_name), ("Talk", "Talk"));
    for moment in [call.agreed_at, call.started_at] {
        assert!(is_at(Time(moment.timestamp_micros()), at));
    }
    for line in whole(&world).phrases {
        assert!(line.phrase.started_at >= call.started_at);
    }
    // A recording begins with the yes: what was held goes.
    assert!(!on_disk(&world, &held) && !on_disk(&world, &unheard));
    assert_eq!(world.audio_files(), 1);
    assert!(world.talk().contains(&before));
}

#[test]
fn a_late_click_starts_nothing() {
    let mut world = a_call_is_asked_about();
    let old = asked(&world);
    let refused = |world: &World, question, why: &str| {
        let answered = world.engine().answer(question, Answer::RecordThisCall);
        assert!(!answered.unwrap(), "{why}");
        assert_eq!(world.engine().recording(), None, "{why}");
        assert!(world.them().tries.is_empty(), "{why}");
        assert!(calls(world).is_empty(), "{why}");
    };
    // The app let go a moment ago, and may still come back.
    world.app_closes("Talk");
    world.tell_users();
    refused(&world, old, "it let go");
    world.quiet(5.0);
    refused(&world, old, "it is gone");
    // The next call of the same app is another question.
    world.app_opens("Talk");
    world.tell_users();
    refused(&world, old, "it is not asked yet");
    world.quiet(4.0);
    refused(&world, old, "an old one");
    // It was answered.
    let question = asked(&world);
    let answer = Answer::PauseForThisCall;
    assert!(world.engine().answer(question, answer).unwrap());
    refused(&world, question, "answered with no");
    // Somebody is here, and that is asked first.
    world.engine().toggle().unwrap();
    world.engine().toggle().unwrap();
    let question = asked(&world);
    world.engine().someone_is_here().unwrap();
    refused(&world, question, "a guest");
    let guest = asked(&world);
    refused(&world, guest, "the question about a guest");
    let answer = Answer::EveryoneSaidYes;
    assert!(world.engine().answer(guest, answer).unwrap());
    // Nobody can say yes on a locked PC.
    let question = asked(&world);
    world.engine().set_away(Some(Away::Locked)).unwrap();
    refused(&world, question, "locked");
    world.engine().set_away(None).unwrap();
    assert!(world
        .engine()
        .answer(question, Answer::RecordThisCall)
        .unwrap());
    // Twice is once.
    let answered = world.engine().answer(question, Answer::RecordThisCall);
    assert!(!answered.unwrap());
    assert_eq!(calls(&world).len(), 1);
}

#[test]
fn a_yes_to_keep_listening_records_no_call() {
    let mut world = a_call_is_asked_about();
    let question = asked(&world);
    let answer = Answer::KeepListening;
    assert!(world.engine().answer(question, answer).unwrap());
    let answered = world.engine().answer(question, Answer::RecordThisCall);
    assert!(!answered.unwrap(), "the room is heard");
    world.say(2.0);
    assert!(world.them().tries.is_empty() && calls(&world).is_empty());
}

/// Nothing of a call may be heard that is not written down.
#[test]
fn without_a_row_nothing_is_opened() {
    let mut world = a_call_is_asked_about();
    let question = asked(&world);
    let tries = world.room().tries.len();
    let file = world.folder.path().join(DATABASE_FILE);
    let holder = rusqlite::Connection::open(file).unwrap();
    holder.execute_batch("BEGIN IMMEDIATE").unwrap();
    let answered = world.engine().answer(question, Answer::RecordThisCall);
    assert!(matches!(answered, Err(Error::Store(_))));
    holder.execute_batch("ROLLBACK").unwrap();
    drop(holder);
    assert_eq!(world.engine().recording(), None);
    assert_eq!(world.room().tries.len(), tries);
    assert!(world.them().tries.is_empty() && calls(&world).is_empty());
    // The same when there is no thread to be had: that row goes too.
    *world.no_sides.lock().unwrap() = true;
    let answered = world.engine().answer(question, Answer::RecordThisCall);
    assert!(matches!(answered, Err(Error::Listening(_))));
    assert_eq!(world.engine().recording(), None);
    assert!(nothing_is_open(&world) && world.them().tries.is_empty());
    assert!(calls(&world).is_empty());
    // It is still asked, and works the next time.
    *world.no_sides.lock().unwrap() = false;
    assert_eq!(asked(&world), question);
    yes(&world);
    world.say(2.0);
    assert!(world.engine().stop_recording(recording(&world).id).unwrap());
    assert_eq!(lines(&world).len(), 1);
}

// ---- While it goes on ----

#[test]
fn the_page_and_the_tray_know_all_of_it() {
    let mut world = a_call_is_asked_about();
    let since = world.now();
    *world.app.captures.lock().unwrap() = Captures::Everything;
    yes(&world);
    world.quiet_call(1.0);
    let shown = recording(&world);
    assert_eq!((&*shown.app, shown.since), ("Talk", since));
    assert_eq!(shown.captures, Some(Captures::Everything));
    assert_eq!((shown.me, shown.them), (Heard::Yes, Heard::Yes));
    assert_eq!((shown.let_go, shown.not_saved), (None, false));
    // The room is not heard meanwhile, and nothing is asked.
    assert_eq!(world.engine().status(), CALL);
    assert_eq!(world.engine().question(), None);
    let stored = whole(&world).call;
    assert_eq!((stored.uuid, stored.ended_at), (shown.id, None));
    assert_eq!(stored.captures, Some(store::Captures::Everything));

    // One side is lost and the other goes on.
    world.unplug();
    let lost = world.now();
    let theirs = world.they_say(2.0);
    world.quiet_call(3.0);
    let shown = recording(&world);
    let Heard::No { reason, since } = shown.me else {
        panic!("{:?}", shown.me);
    };
    assert_eq!((reason, shown.them), (Why::NoMicrophone, Heard::Yes));
    assert!((since.0 - lost.0).abs() < 1_000_000);
    world.room().unplugged = false;
    world.quiet_call(40.0);
    assert_eq!(recording(&world).me, Heard::Yes);
    let mine = world.say(2.0);
    world.quiet_call(5.0);
    assert_eq!(lines(&world), [them(&theirs), me(&mine)]);
    let missed = gaps(&world, Side::Me);
    assert_eq!(missed.len(), 1);
    assert_eq!(missed[0].0, Reason::Unplugged);
    assert!(gaps(&world, Side::Them).is_empty());
}

#[test]
fn a_call_app_whose_sound_cannot_be_captured_leaves_me() {
    let mut world = a_call_is_asked_about();
    world.them().unplugged = true;
    yes(&world);
    let mine = world.say(2.0);
    world.quiet(5.0);
    let shown = recording(&world);
    assert_eq!((shown.me, shown.captures), (Heard::Yes, None));
    let Heard::No { reason, .. } = shown.them else {
        panic!("{:?}", shown.them);
    };
    assert_eq!(reason, Why::NoMicrophone);
    assert!(!shown.them_is_silent, "it has a reason already");
    assert!(world.engine().stop_recording(shown.id).unwrap());
    assert_eq!(lines(&world), [me(&mine)]);
    assert_eq!(gaps(&world, Side::Them), [(Reason::Unplugged, 7)]);
}

#[test]
fn it_warns_when_them_plays_nothing_for_a_minute() {
    let mut world = a_recorded_call();
    world.quiet(58.0);
    assert!(!recording(&world).them_is_silent);
    world.quiet(4.0);
    assert!(recording(&world).them_is_silent);
    // Quiet people are far louder than nothing at all.
    world.quiet_call(1.0);
    assert!(!recording(&world).them_is_silent);
    world.quiet_call(70.0);
    assert!(!recording(&world).them_is_silent);
    world.quiet(62.0);
    assert!(recording(&world).them_is_silent);
}

#[test]
fn nobody_is_asked_whether_they_are_still_there() {
    let mut world = World::listening();
    can_record(&world, true);
    world.touch();
    world.app_opens("Talk");
    world.tell_users();
    world.quiet(4.0);
    yes(&world);
    for _ in 0..40 {
        world.quiet_call(60.0);
        assert_eq!(world.engine().question(), None);
        assert!(world.engine().recording().is_some());
        assert!(world.room().open.is_some() && world.them().open.is_some());
    }
}

#[test]
fn a_dictation_is_left_out_of_me_and_never_touches_them() {
    for saved in [true, false] {
        let mut world = a_recorded_call();
        let before = world.say(2.0);
        world.quiet_call(5.0);
        let from = world.start_dictation("one");
        // Both talk at once.
        let word = "dictated";
        let to = Time(from.0 + 2_000_000);
        let said = |word: &str| common::Word {
            word: word.into(),
            from,
            to,
        };
        world.speech.said.lock().unwrap().push(said(word));
        world.speech.them_said.lock().unwrap().push(said("theirs"));
        let mine = common::noise(&mut world.dice, common::VOICE, 2.0);
        let theirs = common::noise(&mut world.dice, common::VOICE, 2.0);
        world.play_both(&mine, &theirs);
        world.engine().dictation_stopped("one", world.now());
        world.quiet_call(5.0);
        let after = world.say(2.0);
        world.quiet_call(5.0);
        let mut expected = vec![me(&before), them("theirs"), me(&after)];
        // Mine waits to see what becomes of the dictation. Theirs does not.
        let middle = Time(from.0 + 1_000_000);
        let phrases = whole(&world).phrases.into_iter();
        let then = phrases.filter(|line| {
            let (from, to) = common::span(&line.phrase);
            (from..to).contains(&middle)
        });
        let then: Vec<_> = then.map(|line| line.side).collect();
        assert_eq!(then, [Side::Them]);
        if saved {
            world.save_dictation("one", from, to);
        } else {
            world.cancel_dictation("one");
            expected.insert(1, me(word));
        }
        world.quiet_call(12.0);
        let mut heard = lines(&world);
        // The two begin at the same moment.
        heard.sort_by_key(|(_, word)| expected.iter().position(|(_, one)| one == word));
        assert_eq!(heard, expected, "saved: {saved}");
        let dictations = world.dictations();
        assert_eq!(dictations.len(), usize::from(saved));
        assert!(world.engine().recording().is_some());
        assert!(world.engine().stop_recording(recording(&world).id).unwrap());
        if !saved {
            nothing_is_half_done(&world, "after a dictation");
        }
    }
}

#[test]
fn another_app_with_the_microphone_closes_both_sides_until_it_is_answered() {
    let mut world = a_recorded_call();
    let first = world.say(2.0);
    world.quiet_call(5.0);
    world.app_opens("Other");
    world.tell_users();
    assert!(nothing_is_open(&world));
    let unheard = world.say(5.0);
    let Heard::No { reason, .. } = recording(&world).me else {
        panic!("it is heard");
    };
    assert_eq!(reason, Why::Away);
    let question = world.engine().question().unwrap();
    assert!(matches!(question.about, About::Call { app } if app == "Other"));
    // One call at a time.
    let answered = world.engine().answer(question.id, Answer::RecordThisCall);
    assert!(!answered.unwrap());
    let answer = Answer::KeepListening;
    assert!(world.engine().answer(question.id, answer).unwrap());
    assert!(world.room().open.is_some() && world.them().open.is_some());
    let second = world.they_say(2.0);
    world.quiet_call(5.0);
    assert!(world.engine().stop_recording(recording(&world).id).unwrap());
    assert_eq!(lines(&world), [me(&first), them(&second)]);
    assert!(!on_disk(&world, &unheard));
    for side in Side::BOTH {
        assert_eq!(gaps(&world, side), [(Reason::Call, 5)]);
    }
    assert_eq!(calls(&world).len(), 1);
}

#[test]
fn sleep_is_a_gap_and_the_call_goes_on() {
    let mut world = a_recorded_call();
    let first = world.say(2.0);
    world.quiet_call(5.0);
    world.engine().sleep().unwrap();
    assert!(nothing_is_open(&world));
    world.clock.forward(Duration::from_secs(60));
    world.engine().wake().unwrap();
    world.quiet_call(3.0);
    let second = world.they_say(2.0);
    world.quiet_call(5.0);
    assert!(world.engine().stop_recording(recording(&world).id).unwrap());
    assert_eq!(lines(&world), [me(&first), them(&second)]);
    for side in Side::BOTH {
        let missed = gaps(&world, side);
        assert_eq!(missed.len(), 1, "{side:?}");
        assert_eq!(missed[0].0, Reason::Asleep);
    }
}

#[test]
fn another_microphone_is_a_matter_of_me_alone() {
    let mut world = a_recorded_call();
    world.quiet_call(2.0);
    let (mine, theirs) = (world.room().tries.len(), world.them().tries.len());
    world.engine().device_changed().unwrap();
    world.quiet_call(2.0);
    assert_eq!(world.room().tries.len(), mine + 1);
    assert_eq!(world.them().tries.len(), theirs);
    assert_eq!(recording(&world).me, Heard::Yes);
}

#[test]
fn deleting_the_last_minutes_takes_the_newest_words_of_both() {
    let mut world = a_recorded_call();
    let first = world.say(2.0);
    world.quiet_call(700.0);
    let mine = world.say(2.0);
    world.quiet_call(5.0);
    // They are in the middle of a word.
    let theirs = world.they_say(2.0);
    let deletion = world.engine().delete_last(TEN_MINUTES).unwrap().unwrap();
    assert_eq!(deletion.phrases, 2);
    let last = world.they_say(2.0);
    world.quiet_call(5.0);
    assert_eq!(lines(&world), [me(&first), them(&last)]);
    assert!(world.engine().recording().is_some(), "it goes on");
    // It can be undone.
    assert!(world.engine().undo(deletion.id).unwrap());
    let all = [me(&first), me(&mine), them(&theirs), them(&last)];
    assert_eq!(lines(&world), all);
}

/// The last half second is spared when nothing was said in it, and a word that
/// begins with the yes is not even that long.
#[test]
fn deleting_the_last_minutes_takes_a_word_said_just_now() {
    for side in Side::BOTH {
        let mut world = a_recorded_call();
        match side {
            Side::Me => world.say(0.4),
            Side::Them => world.they_say(0.4),
        };
        let deletion = world.engine().delete_last(TEN_MINUTES).unwrap().unwrap();
        assert_eq!(deletion.phrases, 1, "{side:?}");
        assert!(lines(&world).is_empty(), "{side:?}");
    }
}

/// Another program holds the database: what is told waits in line, in order.
#[test]
fn a_database_that_is_held_loses_nothing() {
    let mut world = a_recorded_call();
    world.busy = false;
    world.quiet_call(0.3);
    let file = world.folder.path().join(DATABASE_FILE);
    let holder = rusqlite::Connection::open(file).unwrap();
    holder.execute_batch("BEGIN IMMEDIATE").unwrap();
    let mine = world.say(0.8);
    let call = recording(&world).id;
    assert!(world.engine().stop_recording(call).unwrap());
    let at = world.now();
    assert!(nothing_is_open(&world));
    assert_eq!(world.engine().recording(), None);
    holder.execute_batch("ROLLBACK").unwrap();
    drop(holder);
    world.engine().work();
    assert_eq!(lines(&world), [me(&mine)]);
    let (by, stored) = ended(&world);
    assert!(by == CallEnd::Stopped && is_at(stored, at));
}

// ---- The ends ----

/// Everything that ends a call at once: how, what the call says about it, and
/// whether listening asks about the rest of the call, the app still being on
/// it, or `None` when something else keeps the microphone closed.
type End = (&'static str, fn(&mut World), CallEnd, Status);

const PAUSED: Status = Status::Paused { until: None };

const ENDS: [End; 10] = [
    (
        "Stop",
        |world| {
            let id = recording(world).id;
            assert!(world.engine().stop_recording(id).unwrap());
            assert!(!world.engine().stop_recording(id).unwrap());
        },
        CallEnd::Stopped,
        CALL,
    ),
    (
        "the app closed",
        |world| {
            *world.app.call_app.lock().unwrap() = CallApp::Closed;
            world.quiet_call(1.5);
        },
        CallEnd::AppClosed,
        CALL,
    ),
    (
        "locked",
        |world| world.engine().set_away(Some(Away::Locked)).unwrap(),
        CallEnd::Locked,
        Status::Away(Away::Locked),
    ),
    (
        "a guest",
        |world| world.engine().someone_is_here().unwrap(),
        CallEnd::Stopped,
        GUEST,
    ),
    (
        "the key",
        |world| assert_eq!(world.engine().toggle().unwrap(), Turned::Off),
        CallEnd::Stopped,
        PAUSED,
    ),
    (
        "turned off",
        |world| world.engine().turn_off().unwrap(),
        CallEnd::Stopped,
        Status::Off,
    ),
    (
        "setup is gone",
        |world| {
            *world.app.may.lock().unwrap() = MayListen::SetupFirst;
            world.quiet_call(3.0);
        },
        CallEnd::Stopped,
        CALL,
    ),
    (
        "Scribe may not record any more",
        |world| {
            can_record(world, false);
            world.quiet_call(1.5);
        },
        CallEnd::Stopped,
        CALL,
    ),
    (
        "a full drive",
        |world| {
            world.disk.free.store(0, Ordering::Relaxed);
            world.quiet_call(65.0);
            let news = world.app.news.lock().unwrap();
            let full = News::Space(Space::Full);
            assert_eq!(news.iter().filter(|one| **one == full).count(), 1);
        },
        CallEnd::DiskFull,
        CALL,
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
        CALL,
    ),
];

#[test]
fn nothing_is_recorded_after_any_end() {
    for (how, end, by, status) in ENDS {
        let mut world = a_recorded_call();
        let mine = world.say(2.0);
        world.quiet_call(5.0);
        let theirs = world.they_say(2.0);
        world.quiet_call(5.0);
        let before = world.now();
        end(&mut world);
        let after = world.now();
        assert!(nothing_is_open(&world), "{how}: something is open");
        assert_eq!(world.engine().recording(), None, "{how}");
        let files = world.call_files();
        let (mine_tries, their_tries) = (world.room().tries.len(), world.them().tries.len());
        let unheard = world.say(6.0);
        let unheard_too = world.they_say(6.0);
        assert_eq!(world.engine().status(), status, "{how}");
        assert_eq!(world.room().tries.len(), mine_tries, "{how}");
        assert_eq!(world.them().tries.len(), their_tries, "{how}");
        assert_eq!(world.call_files(), files, "{how}");
        assert_eq!(lines(&world), [me(&mine), them(&theirs)], "{how}");
        assert!(!on_disk(&world, &unheard) && !on_disk(&world, &unheard_too));
        let (stored, at) = ended(&world);
        assert_eq!(stored, by, "{how}");
        assert!(before.0 - 1_000 <= at.0 && at.0 <= after.0 + 1_000, "{how}");
        nothing_is_half_done(&world, how);
        // And it never goes on by itself.
        assert!(world.engine().recording().is_none(), "{how}");
        assert_eq!(calls(&world).len(), 1, "{how}");
    }
}

#[test]
fn the_room_comes_back_as_it_was() {
    // After Stop it stays closed for the rest of this call, and only that.
    let mut world = a_recorded_call();
    world.say(2.0);
    world.engine().stop_recording(recording(&world).id).unwrap();
    world.say(5.0);
    assert_eq!(world.engine().question(), None);
    assert!(nothing_is_open(&world));
    world.app_closes("Talk");
    world.tell_users();
    world.quiet(4.0);
    assert_eq!(world.engine().status(), Status::Listening);
    let after = world.say(2.0);
    world.quiet(5.0);
    assert!(world.talk().contains(&after));

    // The app is gone: it comes back at once.
    let mut world = a_recorded_call();
    world.say(2.0);
    *world.app.call_app.lock().unwrap() = CallApp::Closed;
    world.app_closes("Talk");
    world.tell_users();
    world.quiet(5.0);
    assert_eq!(world.engine().status(), Status::Listening);

    // Locked: nothing until it is unlocked, and then the call is asked about.
    let mut world = a_recorded_call();
    world.say(2.0);
    world.engine().set_away(Some(Away::Locked)).unwrap();
    world.say(2.0);
    world.engine().set_away(None).unwrap();
    world.say(2.0);
    assert!(nothing_is_open(&world), "unlocking is no yes");
    assert_eq!(world.engine().status(), CALL);
    yes(&world);
    world.say(2.0);
    assert!(world.engine().recording().is_some());
    assert_eq!(calls(&world).len(), 2);

    // Paused during the call, it stays so after it.
    let mut world = a_recorded_call();
    world.say(2.0);
    world.engine().toggle().unwrap();
    world.app_closes("Talk");
    world.tell_users();
    world.quiet(10.0);
    assert_eq!(world.engine().status(), PAUSED);
    assert!(nothing_is_open(&world));

    // A guest came: that is asked first, and then the call again.
    let mut world = a_recorded_call();
    world.say(2.0);
    world.engine().someone_is_here().unwrap();
    let answer = Answer::EveryoneSaidYes;
    assert!(world.engine().answer(asked(&world), answer).unwrap());
    world.say(2.0);
    assert!(nothing_is_open(&world));
    let question = world.engine().question().unwrap();
    assert!(matches!(question.about, About::Call { .. }));
}

#[test]
fn an_app_that_let_go_for_three_minutes_ended_the_call_then() {
    let mut world = a_recorded_call();
    let mine = world.say(2.0);
    world.quiet_call(5.0);
    let let_go = world.now();
    world.app_closes("Talk");
    world.tell_users();
    // Muted, some apps do that: both sides are heard on.
    let unsure = world.say(2.0);
    world.quiet_call(100.0);
    let shown = recording(&world).let_go.unwrap();
    assert_eq!(shown.since, let_go);
    assert_eq!(shown.ends, Time(let_go.0 + 180_000_000));
    assert_eq!(lines(&world), [me(&mine), me(&unsure)]);
    world.quiet_call(80.0);
    assert_eq!(world.engine().recording(), None);
    let (by, at) = ended(&world);
    assert_eq!(by, CallEnd::AppLetGo);
    assert!(is_at(at, let_go));
    assert_eq!(lines(&world), [me(&mine)]);
    assert!(!on_disk(&world, &unsure));
    nothing_is_half_done(&world, "it let go");
    // The room is back, and nothing keeps it.
    assert_eq!(world.engine().status(), Status::Listening);
}

#[test]
fn an_app_that_comes_back_in_time_is_still_on_the_call() {
    let mut world = a_recorded_call();
    world.say(2.0);
    world.app_closes("Talk");
    world.tell_users();
    world.quiet_call(170.0);
    let during = world.they_say(2.0);
    world.app_opens("Talk");
    world.tell_users();
    assert_eq!(recording(&world).let_go, None);
    world.quiet_call(200.0);
    assert!(lines(&world).contains(&them(&during)));
    assert!(world.engine().recording().is_some());
}

#[test]
fn still_on_the_call_keeps_it_going() {
    let mut world = a_recorded_call();
    let id = recording(&world).id;
    world.say(2.0);
    assert!(!world.engine().still_on_the_call(id), "it has not let go");
    world.app_closes("Talk");
    world.tell_users();
    world.quiet_call(100.0);
    assert!(world.engine().still_on_the_call(id));
    assert_eq!(recording(&world).let_go, None);
    world.quiet_call(400.0);
    let late = world.they_say(2.0);
    world.quiet_call(5.0);
    assert!(world.engine().recording().is_some());
    // Taken again and let go once more, it is asked anew.
    world.app_opens("Talk");
    world.tell_users();
    world.quiet_call(5.0);
    world.app_closes("Talk");
    let let_go = world.now();
    world.tell_users();
    world.quiet_call(181.0);
    let (by, at) = ended(&world);
    assert!(by == CallEnd::AppLetGo && is_at(at, let_go));
    assert!(lines(&world).contains(&them(&late)));
    assert!(!world.engine().still_on_the_call(id), "too late");
}

/// Whatever ends it later, it was over when the app let go. Only Stop says
/// something about the call itself.
#[test]
fn an_end_after_the_app_let_go_reaches_back() {
    type How = fn(&mut World);
    let ways: [(How, CallEnd, bool); 3] = [
        (
            |world| world.engine().set_away(Some(Away::Locked)).unwrap(),
            CallEnd::Locked,
            true,
        ),
        (|world| world.close(), CallEnd::Quit, true),
        (
            |world| {
                let id = recording(world).id;
                assert!(world.engine().stop_recording(id).unwrap());
            },
            CallEnd::Stopped,
            false,
        ),
    ];
    for (end, by, reaches_back) in ways {
        let mut world = a_recorded_call();
        let mine = world.say(2.0);
        world.quiet_call(5.0);
        world.app_closes("Talk");
        let let_go = world.now();
        world.tell_users();
        let unsure = world.say(2.0);
        world.quiet_call(60.0);
        let now = world.now();
        end(&mut world);
        if !world.is_open() {
            world.open();
        }
        let (stored, at) = ended(&world);
        assert_eq!(stored, by);
        let expected = if reaches_back { let_go } else { now };
        assert!(is_at(at, expected), "{by:?}");
        assert_eq!(lines(&world).contains(&me(&unsure)), !reaches_back);
        assert!(lines(&world).contains(&me(&mine)));
    }
}

#[test]
fn scribe_closing_ends_it_and_the_next_start_records_nothing() {
    let mut world = a_recorded_call();
    let mine = world.say(2.0);
    // In the middle of a word of theirs.
    let theirs = world.they_say(2.0);
    let at = world.now();
    world.close();
    let tries = world.them().tries.len();
    world.open();
    world.say(3.0);
    assert_eq!(lines(&world), [me(&mine), them(&theirs)]);
    let (by, stored) = ended(&world);
    assert!(by == CallEnd::Quit && is_at(stored, at));
    assert_eq!(world.engine().recording(), None);
    assert_eq!(world.them().tries.len(), tries);
    nothing_is_half_done(&world, "closed");
}

#[test]
fn deleting_the_call_that_is_recorded_stops_it() {
    let mut world = a_recorded_call();
    let mine = world.say(2.0);
    world.quiet_call(5.0);
    let theirs = world.they_say(2.0);
    let id = recording(&world).id;
    let deletion = world.engine().delete_call(id).unwrap().unwrap();
    assert_eq!(deletion.phrases, 2);
    assert!(nothing_is_open(&world));
    assert_eq!(world.engine().recording(), None);
    assert!(calls(&world).is_empty());
    world.say(6.0);
    assert!(nothing_is_open(&world), "it does not go on");
    // Undone, it is there as it was, and still over.
    assert!(world.engine().undo(deletion.id).unwrap());
    assert_eq!(lines(&world), [me(&mine), them(&theirs)]);
    assert_eq!(ended(&world).0, CallEnd::Stopped);
    // For good.
    world.engine().delete_call(id).unwrap().unwrap();
    world.quiet(30.0);
    world.crash();
    world.open();
    world.quiet(5.0);
    assert_eq!(world.call_files(), 0);
    assert!(calls(&world).is_empty());
    assert!(!on_disk(&world, &mine) && !on_disk(&world, &theirs));
}

#[test]
fn the_buttons_of_a_call_that_is_over_do_nothing_to_the_next() {
    let mut world = a_recorded_call();
    world.say(2.0);
    let first = recording(&world).id;
    world.engine().stop_recording(first).unwrap();
    world.app_closes("Talk");
    world.tell_users();
    world.quiet(5.0);
    world.app_opens("Talk");
    world.tell_users();
    world.quiet(4.0);
    yes(&world);
    world.say(2.0);
    assert!(!world.engine().stop_recording(first).unwrap());
    assert!(!world.engine().still_on_the_call(first));
    world.engine().delete_call(first).unwrap().unwrap();
    assert_ne!(recording(&world).id, first);
    assert!(world.room().open.is_some() && world.them().open.is_some());
}

// ---- When something breaks ----

#[test]
fn one_side_that_dies_leaves_the_other() {
    let mut world = a_recorded_call();
    world.say(2.0);
    world.quiet_call(5.0);
    world.break_side(Side::Them, Some(ServiceError::Gone));
    let mine = world.say(3.0);
    world.quiet(5.0);
    let shown = recording(&world);
    assert_eq!(shown.them, Heard::Broken(ServiceError::Gone));
    assert_eq!(shown.me, Heard::Yes);
    assert!(world.engine().stop_recording(shown.id).unwrap());
    assert_eq!(lines(&world).last().unwrap(), &me(&mine));
    let missed = gaps(&world, Side::Them);
    assert_eq!(missed.len(), 1);
    assert!(gaps(&world, Side::Me).is_empty());
}

/// Its microphone may be open, so the room must not be, and nothing may say
/// that all is well.
#[test]
fn a_side_that_does_not_close_keeps_the_room_closed() {
    let mut world = a_recorded_call();
    world.say(2.0);
    world.quiet_call(5.0);
    world.break_side(Side::Me, Some(ServiceError::Stuck));
    let id = recording(&world).id;
    let stopped = world.engine().stop_recording(id);
    assert!(matches!(stopped, Err(Error::StillOpen)));
    let stuck = Status::Problem(Problem::Stuck);
    assert_eq!(world.engine().status(), stuck);
    assert!(world.them().open.is_none(), "the other one is closed");
    // Nothing that promises a closed microphone may say that it is.
    let stopped = world.engine().stop_recording(id);
    assert!(matches!(stopped, Err(Error::StillOpen)));
    let paused = world.engine().toggle();
    assert!(matches!(paused, Err(Error::StillOpen)));
    assert_eq!(world.engine().status(), stuck);
    let _ = world.engine().toggle();
    world.app_closes("Talk");
    let _ = world.engine().microphone_users(&world.users);
    world.quiet(10.0);
    // The made-up microphone would refuse a second one.
    assert_eq!(world.engine().status(), stuck);
    assert_eq!(world.engine().recording(), None);
    // The next call can't be recorded either.
    world.app_opens("Other");
    let _ = world.engine().microphone_users(&world.users);
    world.quiet(4.0);
    let question = asked(&world);
    let answered = world.engine().answer(question, Answer::RecordThisCall);
    assert!(!answered.unwrap());
    world.app_closes("Other");
    let _ = world.engine().microphone_users(&world.users);
    // It answers again, and has closed with that.
    world.break_side(Side::Me, None);
    {
        let sides = world.sides.lock().unwrap();
        let mut bench = sides[Side::Me as usize].lock().unwrap();
        bench.listener.as_mut().unwrap().stop(Why::Off);
    }
    world.quiet(8.0);
    assert_eq!(world.engine().status(), Status::Listening);
    assert!(world.room().open.is_some());
}

// ---- A crash ----

#[test]
fn a_crash_at_any_step_leaves_nothing_half_done_and_records_nothing_on() {
    let mut world = a_call_is_asked_about();
    let copy = tempfile::tempdir().unwrap();
    let folder = world.folder.path().to_path_buf();
    let to = copy.path().to_path_buf();
    *world.app.copy_at_the_yes.lock().unwrap() = Some((folder.clone(), to));
    yes(&world);
    *world.app.copy_at_the_yes.lock().unwrap() = None;

    let check = |world: &World, folder: &Path, when: &str| -> usize {
        let mut after = world.after_a_crash(folder);
        nothing_is_half_done(&after, when);
        assert_eq!(after.engine().recording(), None, "{when}");
        after.say(4.0);
        if !after.users.is_empty() {
            assert!(nothing_is_open(&after), "{when}: nobody said yes again");
        }
        assert!(after.them().tries.is_empty(), "{when}: it records again");
        // The sound is all there, and becomes text.
        after.catch_up();
        nothing_is_half_done(&after, when);
        let phrases = calls(&after)
            .into_iter()
            .map(|call| after.engine().whole_call(call.uuid).unwrap().unwrap())
            .map(|call| call.phrases.len());
        phrases.sum()
    };
    // Written down, and nothing opened yet.
    assert_eq!(check(&world, copy.path(), "right after the yes"), 0);

    let mut found = 0;
    for step in 0..60 {
        let mine = common::noise(&mut world.dice, common::VOICE, 0.3);
        let quiet = common::noise(&mut world.dice, common::ROOM, 0.3);
        // Me, both, them, nobody.
        let me = if step % 20 < 8 { &mine } else { &quiet };
        let them = if (4..12).contains(&(step % 20)) {
            &mine
        } else {
            &quiet
        };
        // No text here: which phrase is which is another test's matter.
        world.busy = false;
        world.play_both(me, them);
        match step {
            30 => {
                world.app_closes("Talk");
                world.tell_users();
            }
            40 => {
                world.app_opens("Talk");
                world.tell_users();
            }
            50 => drop(world.engine().sleep()),
            51 => world.engine().wake().unwrap(),
            _ => {}
        }
        // A start that makes text would need the words.
        let folder = world.folder.path().to_path_buf();
        found = found.max(check(&world, &folder, &format!("step {step}")));
    }
    assert!(found >= 6, "only {found} phrases");
    world.engine().stop_recording(recording(&world).id).unwrap();
    check(&world, &folder, "right after the end");
}

/// A crash is no "still on the call".
#[test]
fn a_crash_after_the_app_let_go_ends_the_call_there() {
    for still_on in [false, true] {
        let mut world = a_recorded_call();
        let mine = world.say(2.0);
        world.quiet_call(5.0);
        world.app_closes("Talk");
        let let_go = world.now();
        world.tell_users();
        let unsure = world.say(2.0);
        world.quiet_call(5.0);
        if still_on {
            assert!(world.engine().still_on_the_call(recording(&world).id));
            world.quiet_call(1.0);
        }
        world.crash();
        world.open();
        let (by, at) = ended(&world);
        if still_on {
            assert_eq!(by, CallEnd::Crashed);
            assert_eq!(lines(&world), [me(&mine), me(&unsure)]);
        } else {
            assert!(by == CallEnd::AppLetGo && is_at(at, let_go));
            assert_eq!(lines(&world), [me(&mine)]);
            assert!(!on_disk(&world, &unsure));
        }
        nothing_is_half_done(&world, "let go");
    }
}

// ---- Reading ----

#[test]
fn a_page_reads_a_call_and_whose_words_they_are() {
    let mut world = a_recorded_call();
    let mine = world.say(2.0);
    world.quiet_call(5.0);
    let theirs = world.they_say(2.0);
    let id = recording(&world).id;
    world.engine().stop_recording(id).unwrap();
    assert_eq!(lines(&world), [me(&mine), them(&theirs)]);
    let engine = world.engine();
    let call = engine.whole_call(id).unwrap().unwrap();
    let conversation = call.conversation.unwrap().id;
    assert_eq!(engine.call_of(conversation).unwrap().unwrap().uuid, id);
    for line in call.phrases {
        let side = engine.side_of(line.phrase.id).unwrap();
        assert_eq!(side, Some((id, line.side)));
    }
    let day = moment(world.now()).date_naive();
    assert_eq!(engine.calls(day).unwrap().len(), 1);
    assert!(engine.calls(day.pred_opt().unwrap()).unwrap().is_empty());
}
