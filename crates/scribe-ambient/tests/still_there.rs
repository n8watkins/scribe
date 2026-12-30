//! Whether anybody is still there, with the real listener, files and
//! database: an evening with one answer is kept in full, a room nobody
//! answers from is not listened to for long, and what nobody confirmed is
//! labeled to the second.

mod common;

use std::{path::Path, time::Duration};

use common::World;
use scribe_ambient::{
    audio::{Clock, Time},
    store::{StretchKind, DATABASE_FILE},
    About, Answer, Away, MayListen, News, QuestionId, Status, Stay, Turned,
};

const MINUTE: f64 = 60.0;
const PROMPT: &str = "Scribe is still recording. Say keep listening, or I will pause.";
const KEEP: &str = "Keep listening.";
const GONE: Status = Status::Away(Away::NobodyAnswered);

fn asked(world: &World) -> Option<QuestionId> {
    let question = world.engine().question()?;
    matches!(question.about, About::StillThere { .. }).then_some(question.id)
}

fn by_voice(world: &World) -> bool {
    world.engine().question().unwrap().about == About::StillThere { by_voice: true }
}

fn answer(world: &World, answer: Answer) {
    let id = world.engine().question().expect("nothing is asked").id;
    assert!(world.engine().answer(id, answer).unwrap());
}

/// Listening, and the PC was used just now, for the last time so far.
fn listening() -> World {
    let world = World::listening();
    world.touch();
    world
}

/// The screen goes off, which asks at once instead of after 20 minutes.
fn asking() -> World {
    let mut world = listening();
    world.quiet(5.0);
    world.engine().screen(true);
    world.quiet(1.0);
    assert!(asked(&world).is_some());
    assert_eq!(world.engine().status(), Status::Listening);
    world
}

/// Nobody answered.
fn gone() -> World {
    let mut world = asking();
    world.quiet(2.0 * MINUTE);
    assert_eq!(world.engine().status(), GONE);
    world
}

/// As the voice that comes later will do it, with the speakers on.
fn ask_out_loud(world: &mut World) {
    let id = asked(world).unwrap();
    assert!(world.engine().prompt_begins(id));
    world.speak(PROMPT, 4.0);
    world.quiet(0.3);
    world.engine().prompt_ends();
}

/// Somebody says the two words, and there is text of it.
fn keep_listening(world: &mut World) {
    world.quiet(0.5);
    world.speak(KEEP, 1.2);
    world.quiet(3.5);
}

fn seconds(from: Time, to: Time) -> f64 {
    (to.0 - from.0) as f64 / 1e6
}

/// Goes on until this is so, and returns after how many seconds.
fn until(world: &mut World, what: impl Fn(&World) -> bool) -> f64 {
    let from = world.now();
    while !what(world) {
        world.quiet(0.1);
        assert!(seconds(from, world.now()) < 3_000.0, "it never happens");
    }
    seconds(from, world.now())
}

fn labels(world: &World) -> Vec<(Time, Time)> {
    world.over_talk(StretchKind::Unconfirmed)
}

/// One label, and it is this one, to the half second.
#[track_caller]
fn one_label(world: &World, from: Time, to: Time) {
    let labels = labels(world);
    assert_eq!(labels.len(), 1, "{labels:?}");
    let off = (seconds(from, labels[0].0), seconds(to, labels[0].1));
    assert!(off.0.abs() < 0.5 && off.1.abs() < 0.5, "{off:?}");
}

fn is_open(world: &World) -> bool {
    world.room().open.is_some()
}

fn looks(world: &World) -> usize {
    *world.app.looks.lock().unwrap()
}

/// Minutes without a word.
fn pass(world: &mut World, minutes: f64) {
    let busy = std::mem::replace(&mut world.busy, false);
    world.quiet(minutes * MINUTE);
    world.busy = busy;
}

/// The same while the microphone is closed for the first minute: the sound
/// of the hour after it is not worth making up.
fn wait(world: &mut World, minutes: u64) {
    assert!(!is_open(world));
    pass(world, 1.1);
    for _ in 0..(minutes - 2) * 12 {
        world.clock.forward(Duration::from_millis(4_700));
        world.quiet(0.3);
    }
}

/// When the PC was used last, before the question that is asked now.
fn labels_from(world: &World) -> Time {
    let used = world.app.used.lock().unwrap().unwrap();
    let now = world.clock.now();
    Time(now.time.0 - (now.steady - used).as_micros() as i64)
}

fn from_one(word: &str) -> [String; 1] {
    [word.to_string()]
}

/// Whether a word is anywhere in listening's folder.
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

/// Two people on a sofa, for so many minutes. Returns what they said.
fn sofa(world: &mut World, minutes: f64) -> Vec<String> {
    let end = world.now().plus(Duration::from_secs_f64(minutes * MINUTE));
    let mut words = Vec::new();
    while world.now() < end {
        words.push(world.say(2.0));
        world.quiet(8.0);
    }
    words
}

// ---- An evening ----

#[test]
fn forty_five_minutes_of_sofa_talk_with_one_keep_listening_are_kept_in_full() {
    let mut world = listening();
    let start = world.now();
    let mut words = sofa(&mut world, 4.0);
    // The last time anybody is at the PC.
    world.touch();
    words.extend(sofa(&mut world, 20.0));
    until(&mut world, |world| asked(world).is_some());
    assert!(by_voice(&world));
    ask_out_loud(&mut world);
    keep_listening(&mut world);
    words.push(KEEP.into());
    assert_eq!(asked(&world), None);
    words.extend(sofa(&mut world, 21.0));
    // It asks a second time after those 20 minutes, and somebody is there.
    let deaf: Vec<_> = world.deaf.iter().map(|at| seconds(start, *at)).collect();
    assert!(deaf.is_empty(), "nobody listened after {deaf:?}");
    assert!(seconds(start, world.now()) > 45.0 * MINUTE);
    assert!(asked(&world).is_some());
    world.touch();
    world.quiet(5.0);
    assert_eq!(asked(&world), None);
    world.catch_up();
    assert_eq!(world.talk(), words);
    assert!(world.deaf.is_empty() && labels(&world).is_empty());
}

/// From the last touch on, one "keep listening" is worth 20 minutes, the
/// question and the time to answer it, and no more.
#[test]
fn one_keep_listening_carries_twenty_minutes_further() {
    let mut world = listening();
    let touched = world.now();
    pass(&mut world, 19.9);
    assert_eq!((asked(&world), looks(&world)), (None, 0));
    until(&mut world, |world| asked(world).is_some());
    let first = world.engine().question().unwrap().since;
    assert!((seconds(touched, first) - 20.0 * MINUTE).abs() < 0.5);
    ask_out_loud(&mut world);
    keep_listening(&mut world);
    let answered = world.now().0 - 3_500_000;
    pass(&mut world, 19.8);
    assert_eq!(asked(&world), None);
    until(&mut world, |world| asked(world).is_some());
    let second = world.engine().question().unwrap().since;
    assert!((seconds(Time(answered), second) - 20.0 * MINUTE).abs() < 1.0);
    let last = world.say(2.0);
    until(&mut world, |world| !is_open(world));
    let closed = world.now();
    assert!((seconds(second, closed) - 2.0 * MINUTE).abs() < 0.5);
    assert_eq!(world.engine().status(), GONE);
    world.quiet(1.0);
    // The phrase with the answer ends a little after its last word.
    let from = labels(&world)[0].0;
    assert!((-0.5..1.5).contains(&seconds(Time(answered), from)));
    one_label(&world, from, closed);
    assert_eq!(world.talk(), [KEEP.to_string(), last]);
}

#[test]
fn the_fourth_keep_listening_in_a_row_does_not_count() {
    let mut world = listening();
    for time in 1..=4 {
        pass(&mut world, 19.5);
        until(&mut world, |world| asked(world).is_some());
        assert_eq!(by_voice(&world), time < 4);
        ask_out_loud(&mut world);
        keep_listening(&mut world);
        assert_eq!(asked(&world).is_some(), time == 4);
    }
    until(&mut world, |world| !is_open(world));
    assert_eq!(world.engine().status(), GONE);
    // A key starts the count again.
    world.touch();
    world.quiet(2.0);
    world.engine().screen(true);
    // A phrase begins up to a second before its first word, and one that
    // began before the question is no answer.
    world.quiet(2.0);
    assert!(by_voice(&world));
    keep_listening(&mut world);
    assert_eq!(asked(&world), None);
}

// ---- No answer ----

#[test]
fn nobody_answers_and_one_touch_brings_it_back() {
    let mut world = listening();
    let before = world.say(2.0);
    world.quiet(5.0);
    world.touch();
    let touched = world.now();
    world.quiet(5.0);
    world.engine().screen(true);
    let during = world.say(2.0);
    world.quiet(1.0);
    let news = std::mem::take(&mut *world.app.news.lock().unwrap());
    assert_eq!(news, [News::StillThere(asked(&world).unwrap())]);
    until(&mut world, |world| !is_open(world));
    let closed = world.now();
    assert_eq!(world.engine().status(), GONE);
    assert_eq!(asked(&world), None);
    // Its screen comes on by itself, and talk goes on.
    world.engine().screen(false);
    world.say(3.0);
    world.quiet(30.0);
    assert!(!is_open(&world));
    world.touch();
    world.quiet(1.5);
    assert!(is_open(&world));
    let after = world.say(2.0);
    world.quiet(5.0);
    assert_eq!(world.engine().status(), Status::Listening);
    one_label(&world, touched, closed);
    assert_eq!(world.talk(), [before, during, after]);
    assert_eq!(world.stretches().last().unwrap().0, "nobody_answered");
    // It was told once, and asks again when it is time again.
    assert!(world.app.news.lock().unwrap().is_empty());
    world.engine().screen(true);
    world.quiet(1.0);
    assert!(asked(&world).is_some());
}

#[test]
fn a_touch_in_time_leaves_no_label() {
    let mut world = asking();
    world.quiet(1.9 * MINUTE);
    world.touch();
    world.quiet(1.0);
    assert_eq!(asked(&world), None);
    world.quiet(MINUTE);
    assert!(is_open(&world) && labels(&world).is_empty());
    // The button on the screen is the same, and one of before is none.
    world.engine().screen(true);
    world.quiet(1.0);
    let old = asked(&world).unwrap();
    answer(&world, Answer::StillHere);
    assert_eq!(asked(&world), None);
    assert!(!world.engine().answer(old, Answer::StillHere).unwrap());
    world.close();
    world.open();
    assert!(world.deaf.is_empty() && labels(&world).is_empty());
}

#[test]
fn paused_by_the_user_stays_paused() {
    let mut world = gone();
    assert_eq!(world.engine().toggle().unwrap(), Turned::Off);
    world.touch();
    world.quiet(5.0);
    let paused = Status::Paused { until: None };
    assert_eq!(world.engine().status(), paused);
    // Neither the time nor the screen asks then, and nothing is looked at.
    let before = looks(&world);
    pass(&mut world, 21.0);
    world.engine().screen(true);
    world.quiet(5.0);
    assert_eq!((asked(&world), looks(&world)), (None, before));
    assert_eq!(world.engine().status(), paused);
    assert_eq!(labels(&world).len(), 1);
}

#[test]
fn what_is_done_in_scribe_brings_it_back_as_well() {
    let mut world = gone();
    assert_eq!(world.engine().turn_on().unwrap(), Turned::On);
    assert!(is_open(&world));
    world = gone();
    world.engine().stay(Some(Stay::OneHour)).unwrap();
    assert!(is_open(&world));
    world = gone();
    world.engine().pause_for(Duration::from_secs(5)).unwrap();
    world.quiet(7.0);
    assert!(is_open(&world));
}

// ---- What is no answer ----

#[test]
fn other_words_are_no_answer() {
    for words in [
        "please keep listening to me",
        "Keep listening. Keep listening.",
        "listening",
        PROMPT,
    ] {
        let mut world = asking();
        world.quiet(1.5);
        world.speak(words, 2.0);
        world.quiet(4.0);
        assert_eq!(world.talk(), [words]);
        assert!(asked(&world).is_some(), "{words}");
        until(&mut world, |world| !is_open(world));
        assert_eq!(world.engine().status(), GONE);
    }
}

/// Even if it were heard as exactly the two words.
#[test]
fn the_prompt_is_no_answer_and_no_talk() {
    let mut world = asking();
    let before = world.say(1.5);
    let id = asked(&world).unwrap();
    assert!(world.engine().prompt_begins(id));
    let begun = world.now();
    world.speak("Keep listening", 1.0);
    // Time enough for text, and for a phrase of its own.
    world.quiet(4.0);
    let secret = world.say(1.5);
    world.quiet(0.3);
    world.engine().prompt_ends();
    let ended = world.now();
    world.quiet(5.0);
    world.catch_up();
    assert!(asked(&world).is_some());
    assert_eq!(world.talk(), from_one(&before));
    assert_eq!(world.audio_files(), 1);
    assert!(world.other_store().held().unwrap().is_empty());
    assert!(!on_disk(&world, "Keep listening") && !on_disk(&world, &secret));
    // The time has a reason.
    let played = world.over_talk(StretchKind::Playback);
    assert_eq!(played.len(), 1);
    assert!(seconds(begun, played[0].0).abs() < 0.1 && seconds(ended, played[0].1).abs() < 0.1);
    // The answer right after it counts.
    let id = asked(&world).unwrap();
    assert!(world.engine().prompt_begins(id));
    world.speak(PROMPT, 3.0);
    world.quiet(0.2);
    world.engine().prompt_ends();
    world.speak(KEEP, 1.2);
    world.quiet(3.5);
    assert_eq!(asked(&world), None);
    assert_eq!(world.talk(), [before, KEEP.to_string()]);
    assert!(!world.engine().prompt_begins(id), "it is answered");
}

#[test]
fn a_crash_while_scribe_speaks_leaves_nothing_of_it() {
    let mut world = asking();
    assert!(world.engine().prompt_begins(asked(&world).unwrap()));
    world.speak(PROMPT, 3.0);
    world.quiet(2.5);
    assert_eq!(world.audio_files(), 1);
    world.crash();
    world.open();
    world.touch();
    world.quiet(3.0);
    world.catch_up();
    assert!(world.talk().is_empty());
    assert_eq!(world.audio_files(), 0);
}

/// The phrase is there, its text comes too late: nobody answered. It opens
/// nothing afterwards.
#[test]
fn without_text_silence_wins() {
    let mut world = asking();
    world.busy = false;
    keep_listening(&mut world);
    until(&mut world, |world| !is_open(world));
    world.busy = true;
    world.quiet(10.0);
    assert_eq!(world.talk(), [KEEP]);
    assert_eq!(world.engine().status(), GONE);
}

#[test]
fn the_answer_does_not_wait_for_older_talk() {
    let mut world = listening();
    world.busy = false;
    for _ in 0..5 {
        world.say(1.0);
        world.quiet(4.0);
    }
    world.touch();
    world.quiet(1.0);
    world.engine().screen(true);
    world.quiet(2.0);
    keep_listening(&mut world);
    assert!(world.make_text());
    assert_eq!(world.talk(), [KEEP]);
    world.quiet(1.0);
    assert_eq!(asked(&world), None);
    world.catch_up();
    assert_eq!(world.talk().len(), 6);
}

// ---- "I'm staying" ----

#[test]
fn staying_asks_nobody_until_its_time_is_over() {
    for (stay, minutes) in [(Stay::OneHour, 60), (Stay::TwoHours, 120)] {
        let mut world = asking();
        answer(&world, Answer::Stay(stay));
        world.quiet(1.0);
        world.engine().screen(true);
        world.quiet(10.0);
        assert_eq!(asked(&world), None);
        // It goes on through a pause, and the clock through that.
        world.engine().pause_for(Duration::from_secs(60)).unwrap();
        let before = looks(&world);
        wait(&mut world, minutes - 1);
        assert_eq!((asked(&world), looks(&world)), (None, before));
        assert!(is_open(&world));
        let over = until(&mut world, |world| asked(world).is_some());
        // 58.1 of the 60 minutes went by after the 11 seconds.
        assert!((102.0..104.0).contains(&over), "{over}");
        // Only from here on nobody confirms it.
        let since = world.now();
        until(&mut world, |world| !is_open(world));
        let closed = world.now();
        world.quiet(1.0);
        one_label(&world, since, closed);
    }
}

#[test]
fn staying_ends_with_the_lock_and_everything_like_it() {
    for how in ["lock", "sleep", "restart", "crash", "off", "taken back"] {
        let mut world = listening();
        world.engine().stay(Some(Stay::UntilLocked)).unwrap();
        world.touch();
        world.quiet(1.0);
        world.engine().screen(true);
        world.quiet(5.0);
        assert_eq!(asked(&world), None, "{how}");
        match how {
            "lock" => {
                world.engine().set_away(Some(Away::Locked)).unwrap();
                world.quiet(5.0);
                world.engine().set_away(None).unwrap();
            }
            "sleep" => world.sleep(Duration::from_secs(60)),
            "restart" => {
                world.close();
                world.open();
            }
            "crash" => {
                world.crash();
                world.open();
            }
            "off" => {
                world.engine().turn_off().unwrap();
                world.engine().stay(Some(Stay::TwoHours)).unwrap();
                world.engine().turn_on().unwrap();
            }
            _ => world.engine().stay(None).unwrap(),
        }
        world.touch();
        world.quiet(1.5);
        assert_eq!(asked(&world), None, "{how}");
        world.engine().screen(true);
        world.quiet(1.0);
        assert!(asked(&world).is_some(), "{how}");
    }
}

// ---- Beside the guest, calls, the lock, sleep and dictation ----

#[test]
fn a_call_everyone_agreed_to_is_never_interrupted() {
    let mut world = listening();
    world.app_opens("Talk");
    world.tell_users();
    world.quiet(4.0);
    answer(&world, Answer::KeepListening);
    world.touch();
    world.quiet(1.0);
    world.engine().screen(true);
    let before = looks(&world);
    pass(&mut world, 25.0);
    assert_eq!((asked(&world), looks(&world)), (None, before));
    assert!(is_open(&world));
    // The screen has been dark all along, so it asks when the call is over.
    world.app_closes("Talk");
    world.tell_users();
    world.quiet(2.0);
    assert_eq!(asked(&world), None);
    world.quiet(3.0);
    assert!(asked(&world).is_some());
    // With a screen that is on, the time begins with the end of the call.
    world.touch();
    world.quiet(1.0);
    pass(&mut world, 19.0);
    assert_eq!(asked(&world), None);
}

/// The 20 minutes go on while a refused call keeps the microphone closed.
/// Coming back by itself it asks at once, and only what was heard since is
/// not confirmed.
#[test]
fn the_time_runs_on_while_a_call_keeps_it_closed() {
    let mut world = listening();
    world.app_opens("Talk");
    world.tell_users();
    world.quiet(4.0);
    answer(&world, Answer::PauseForThisCall);
    pass(&mut world, 21.0);
    assert_eq!(asked(&world), None, "nothing is heard");
    world.app_closes("Talk");
    world.tell_users();
    until(&mut world, is_open);
    let back = world.now();
    world.quiet(1.0);
    assert!(asked(&world).is_some());
    until(&mut world, |world| !is_open(world));
    let closed = world.now();
    world.quiet(1.0);
    one_label(&world, back, closed);
}

#[test]
fn a_guest_or_a_call_is_asked_about_first() {
    for how in ["guest", "call"] {
        for answered in [true, false] {
            let mut world = asking();
            let sign = labels_from(&world);
            if how == "guest" {
                world.engine().someone_is_here().unwrap();
                // Pressing the button was an answer.
                assert_eq!(world.engine().question().unwrap().about, About::Guest);
                answer(&world, Answer::EveryoneSaidYes);
                world.quiet(1.0);
                assert!(asked(&world).is_none() && is_open(&world));
                continue;
            }
            world.app_opens("Talk");
            world.tell_users();
            let closed = world.now();
            world.quiet(4.0);
            let about = world.engine().question().unwrap().about;
            assert_eq!(about, About::Call { app: "Talk".into() });
            if answered {
                answer(&world, Answer::KeepListening);
                world.quiet(1.0);
                assert!(asked(&world).is_none() && is_open(&world));
                continue;
            }
            // Nobody answers either. The call ends, and nobody is there.
            pass(&mut world, 2.0);
            assert_eq!(world.engine().status(), Status::Away(Away::Call));
            world.app_closes("Talk");
            world.tell_users();
            world.quiet(5.0);
            assert_eq!(world.engine().status(), GONE);
            assert!(!is_open(&world));
            one_label(&world, sign, closed);
            world.touch();
            world.quiet(1.5);
            assert!(is_open(&world));
        }
    }
}

#[test]
fn the_lock_answers_for_nobody() {
    let mut world = asking();
    let sign = labels_from(&world);
    world.engine().set_away(Some(Away::Locked)).unwrap();
    let locked = world.now();
    assert_eq!(asked(&world), None);
    assert_eq!(world.engine().status(), Status::Away(Away::Locked));
    let before = looks(&world);
    // The keys on the lock screen are not looked at.
    world.touch();
    world.quiet(5.0);
    assert_eq!(looks(&world), before);
    assert_eq!(world.engine().status(), Status::Away(Away::Locked));
    one_label(&world, sign, locked);
    // Unlocking it is a sign of the user.
    world.engine().set_away(None).unwrap();
    assert!(is_open(&world));
    world.quiet(2.0);
    assert_eq!(asked(&world), None);

    // Windows and L at the PC: somebody was there.
    let mut world = asking();
    world.touch();
    world.engine().set_away(Some(Away::Locked)).unwrap();
    world.quiet(1.0);
    assert!(labels(&world).is_empty());
}

#[test]
fn sleep_ends_the_question_and_nobody_is_there_until_a_touch() {
    let mut world = asking();
    let sign = labels_from(&world);
    let slept = world.now();
    world.sleep(Duration::from_secs(60));
    world.quiet(2.0);
    assert!(!is_open(&world));
    assert_eq!(world.engine().status(), GONE);
    one_label(&world, sign, slept);
    world.touch();
    world.quiet(1.5);
    assert!(is_open(&world));
}

/// Windows wakes and starts by itself at night: not even a moment is heard.
#[test]
fn a_pc_that_wakes_or_starts_by_itself_does_not_listen() {
    for how in ["sleep", "no word of the end", "restart", "crash"] {
        let mut world = listening();
        world.quiet(5.0);
        let tries = world.room().tries.len();
        let hours = Duration::from_secs(3 * 3600);
        match how {
            "sleep" => world.sleep(hours),
            "no word of the end" => {
                world.engine().sleep().unwrap();
                world.clock.forward(hours);
                world.quiet(70.0);
            }
            _ => {
                if how == "crash" {
                    world.crash();
                } else {
                    world.close();
                }
                world.clock.forward(hours);
                world.open();
            }
        }
        world.quiet(5.0);
        assert_eq!(world.room().tries.len(), tries, "{how}");
        assert_eq!(world.engine().status(), GONE, "{how}");
        // Nobody was asked, so there is nothing to keep or delete.
        assert!(asked(&world).is_none() && labels(&world).is_empty());
        world.touch();
        world.quiet(1.5);
        assert!(is_open(&world), "{how}");
        // The user was there a moment ago.
        world.sleep(Duration::from_secs(300));
        world.quiet(1.0);
        assert!(is_open(&world) && asked(&world).is_none());
    }
}

#[test]
fn a_restart_does_not_answer() {
    for how in ["close", "crash"] {
        let mut world = asking();
        let sign = labels_from(&world);
        let said = world.say(2.0);
        world.quiet(4.0);
        let ended = world.now();
        for _ in 0..2 {
            if how == "close" {
                world.close();
            } else {
                world.crash();
            }
            world.quiet(3.0);
            world.open();
            world.quiet(2.0);
            assert_eq!(world.engine().status(), GONE, "{how}");
            assert!(asked(&world).is_none() && !is_open(&world));
        }
        let label = labels(&world);
        assert_eq!(label.len(), 1, "{how}");
        // After a crash up to the last thing that was heard for sure.
        assert!(seconds(sign, label[0].0).abs() < 0.5);
        let late = seconds(label[0].1, ended);
        let slack = if how == "crash" { 4.5 } else { 0.5 };
        assert!((-0.5..slack).contains(&late), "{how}: {late}");
        assert_eq!(world.talk(), from_one(&said));
        // The touch that started Scribe again counts.
        world.close();
        world.touch();
        world.quiet(1.0);
        world.open();
        world.quiet(1.0);
        assert!(is_open(&world), "{how}");
    }
}

#[test]
fn a_dictation_counts_as_touching_the_pc() {
    for state in ["asking", "gone", "staying"] {
        let mut world = match state {
            "asking" => asking(),
            "gone" => gone(),
            _ => {
                let world = listening();
                world.engine().stay(Some(Stay::UntilLocked)).unwrap();
                world
            }
        };
        let from = world.start_dictation("one");
        assert_eq!(asked(&world), None);
        let word = world.say(2.0);
        world.quiet(1.0);
        assert!(is_open(&world), "{state}");
        // It is recorded for long, and nobody is asked in the middle of it.
        world.engine().screen(true);
        pass(&mut world, 21.0);
        assert!(asked(&world).is_none() && is_open(&world), "{state}");
        let to = world.now();
        world.engine().dictation_stopped("one", to);
        world.save_dictation("one", from, to);
        world.quiet(2.0);
        // Its end is no sign of the user.
        assert_eq!(asked(&world).is_some(), state != "staying");
        assert_eq!(world.dictations(), [word]);
        assert_eq!(labels(&world).len(), usize::from(state == "gone"));
    }
}

/// Nobody told that Scribe is silent again. It is over after 30 seconds, also
/// for somebody who talks at that moment.
#[test]
fn a_prompt_that_never_ends_costs_half_a_minute() {
    let mut world = asking();
    assert!(world.engine().prompt_begins(asked(&world).unwrap()));
    world.speak(PROMPT, 3.0);
    world.quiet(24.0);
    let during = world.say(3.0);
    let after = [world.say(3.0), world.say(2.0)];
    world.quiet(5.0);
    world.catch_up();
    assert_eq!(world.talk(), [after.join(" ")]);
    assert!(!on_disk(&world, &during));
}

/// A dictation begins while Scribe speaks: it is over with that, and the
/// dictation has all its words.
#[test]
fn a_dictation_ends_the_prompt() {
    let mut world = asking();
    assert!(world.engine().prompt_begins(asked(&world).unwrap()));
    world.speak("Scribe is still", 1.0);
    let from = world.start_dictation("one");
    let word = world.say(2.0);
    let to = world.now();
    world.engine().dictation_stopped("one", to);
    world.save_dictation("one", from, to);
    world.engine().prompt_ends();
    world.quiet(5.0);
    world.catch_up();
    assert!(world.talk().is_empty());
    assert_eq!(world.dictations(), [word]);
    assert_eq!(world.timeline().dictations[0].audio.len(), 1);
}

// ---- The setting, and listening that is off ----

#[test]
fn kept_to_the_lock_nothing_asks_and_nothing_looks() {
    let mut world = World::new();
    world.close();
    world.asks = false;
    world.open();
    world.engine().toggle().unwrap();
    world.touch();
    world.engine().screen(true);
    pass(&mut world, 23.0);
    world.sleep(Duration::from_secs(3 * 3600));
    world.quiet(5.0);
    assert!(is_open(&world) && asked(&world).is_none());
    world.crash();
    world.open();
    world.quiet(5.0);
    assert!(is_open(&world));
    assert_eq!(looks(&world), 0);
    // The lock still works.
    world.engine().set_away(Some(Away::Locked)).unwrap();
    assert!(!is_open(&world));
    world.engine().set_away(None).unwrap();
    assert!(is_open(&world));
    assert!(labels(&world).is_empty());
}

#[test]
fn the_setting_works_at_once() {
    let mut world = asking();
    world.engine().set_asks_when_away(false).unwrap();
    assert_eq!(asked(&world), None);
    world.quiet(2.5 * MINUTE);
    assert!(is_open(&world));
    // Changing it is a sign of the user as well.
    world.engine().set_asks_when_away(true).unwrap();
    world.quiet(1.0);
    assert_eq!(asked(&world), None);
    world.engine().screen(true);
    world.quiet(1.0);
    assert!(asked(&world).is_some());
    let mut world = gone();
    world.engine().set_asks_when_away(false).unwrap();
    assert!(is_open(&world));
    world.quiet(1.0);
    assert_eq!(world.engine().status(), Status::Listening);
}

#[test]
fn listening_that_is_off_looks_at_nothing() {
    for how in ["never used", "off", "paused", "no setup"] {
        let mut world = World::new();
        if how != "never used" {
            world.engine().toggle().unwrap();
        }
        match how {
            "off" => world.engine().turn_off().unwrap(),
            "paused" => drop(world.engine().toggle().unwrap()),
            "no setup" => {
                *world.app.may.lock().unwrap() = MayListen::SetupFirst;
                world.quiet(2.0);
            }
            _ => {}
        }
        world.touch();
        *world.app.looks.lock().unwrap() = 0;
        world.engine().screen(true);
        pass(&mut world, 21.0);
        world.sleep(Duration::from_secs(3600));
        world.crash();
        world.open();
        world.quiet(2.0);
        assert_eq!((asked(&world), looks(&world)), (None, 0), "{how}");
    }
}

/// Another program holds the database: the microphone is closed all the
/// same, and the label is written as soon as it can be.
#[test]
fn it_does_not_wait_for_the_database() {
    let mut world = asking();
    let sign = labels_from(&world);
    world.busy = false;
    world.quiet(119.0);
    let file = world.folder.path().join(DATABASE_FILE);
    let holder = rusqlite::Connection::open(file).unwrap();
    holder.execute_batch("BEGIN IMMEDIATE").unwrap();
    world.clock.forward(Duration::from_secs(2));
    world.engine().work();
    assert!(!is_open(&world));
    let closed = world.now();
    assert_eq!(world.engine().status(), GONE);
    holder.execute_batch("ROLLBACK").unwrap();
    drop(holder);
    world.engine().work();
    one_label(&world, sign, closed);
}
