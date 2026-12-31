//! On, off, paused and away; crashes, restarts and a listening thread that
//! dies; and that every moment is heard or has a reason.

mod common;

use std::time::Duration;

use common::World;
use scribe_ambient::{
    audio::{Reason, ServiceError, Space, Time},
    store::DATABASE_FILE,
    Answer, Away, Error, MayListen, News, Problem, Status, Turned,
};

fn paused(seconds: i64) -> (String, i64) {
    ("paused".into(), seconds)
}

#[test]
fn it_is_off_until_it_is_turned_on() {
    let mut world = World::new();
    world.say(2.0);
    assert_eq!(world.engine().status(), Status::Off);
    assert!(world.room().tries.is_empty());
    assert_eq!(world.engine().toggle().unwrap(), Turned::On);
    assert_eq!(world.engine().status(), Status::Starting);
    let heard = world.say(2.0);
    assert_eq!(world.engine().status(), Status::Listening);
    world.quiet(5.0);
    assert_eq!(world.talk(), [heard]);
    // The time before it was ever used is nobody's business.
    assert!(world.stretches().is_empty());
}

#[test]
fn the_key_closes_the_microphone_before_it_returns() {
    let mut world = World::listening();
    let before = world.say(2.0);
    assert_eq!(world.engine().toggle().unwrap(), Turned::Off);
    assert!(world.room().open.is_none());
    assert_eq!(world.engine().status(), Status::Paused { until: None });
    world.say(7.0);
    assert_eq!(world.engine().toggle().unwrap(), Turned::On);
    let after = world.say(2.0);
    world.quiet(5.0);
    assert_eq!(world.talk(), [before, after]);
    assert_eq!(world.stretches(), [paused(7)]);
}

#[test]
fn the_key_works_during_a_dictation() {
    let mut world = World::listening();
    let from = world.start_dictation("one");
    world.say(2.0);
    assert_eq!(world.engine().toggle().unwrap(), Turned::Off);
    assert!(world.room().open.is_none());
    world.say(2.0);
    assert_eq!(world.engine().toggle().unwrap(), Turned::On);
    world.say(2.0);
    world.save_dictation("one", from, world.now());
    world.catch_up();
    assert_eq!(world.dictations(), ["word1 word2 word3"]);
    assert!(world.talk().is_empty());
    assert_eq!(world.stretches(), [paused(2)]);
}

#[test]
fn paused_stays_paused_over_restarts_and_crashes() {
    let mut world = World::listening();
    world.say(2.0);
    world.engine().toggle().unwrap();
    for crash in [false, true, false] {
        world.quiet(2.0);
        if crash {
            world.crash();
        } else {
            world.close();
        }
        world.quiet(3.0);
        let tries = world.room().tries.len();
        world.open();
        world.say(5.0);
        assert_eq!(world.room().tries.len(), tries, "it turned itself on");
        assert_eq!(world.engine().status(), Status::Paused { until: None });
    }
    world.engine().toggle().unwrap();
    world.quiet(1.0);
    // One pause, not one for each start.
    assert_eq!(world.stretches(), [paused(30)]);
}

/// Found by a busy day: the new listener was deaf for no time at all.
#[test]
fn a_pause_that_ends_the_moment_scribe_starts_is_kept() {
    for away in [false, true] {
        let mut world = World::listening();
        world.say(2.0);
        world.engine().toggle().unwrap();
        world.quiet(5.0);
        world.crash();
        world.quiet(5.0);
        world.open();
        world.engine().toggle().unwrap();
        if away {
            world.engine().set_away(Some(Away::Locked)).unwrap();
            world.quiet(3.0);
            world.engine().set_away(None).unwrap();
        }
        world.quiet(1.0);
        let stretches = world.stretches();
        assert_eq!(stretches[0], paused(10));
        assert_eq!(stretches.get(1).is_some(), away);
    }
}

#[test]
fn listening_goes_on_after_a_restart() {
    let mut world = World::listening();
    let first = world.say(2.0);
    world.close();
    world.quiet(20.0);
    world.open();
    let second = world.say(2.0);
    world.quiet(5.0);
    assert_eq!(world.talk(), [first, second]);
    assert_eq!(world.stretches(), [("not_running".into(), 20)]);
}

#[test]
fn it_can_be_turned_off_for_good() {
    let mut world = World::listening();
    world.say(1.0);
    world.engine().turn_off().unwrap();
    assert!(world.room().open.is_none());
    world.close();
    world.open();
    world.quiet(3.0);
    assert_eq!(world.engine().status(), Status::Off);
    // Nothing to pause.
    world.engine().pause_for(Duration::from_secs(1)).unwrap();
    world.quiet(5.0);
    assert_eq!(world.engine().status(), Status::Off);
    assert_eq!(world.engine().turn_on().unwrap(), Turned::On);
    assert_eq!(world.engine().turn_on().unwrap(), Turned::On);
    world.quiet(1.0);
    assert_eq!(world.engine().status(), Status::Listening);
}

#[test]
fn off_for_a_while_comes_back_by_itself() {
    let mut world = World::listening();
    world.quiet(1.0);
    world.engine().pause_for(Duration::from_secs(10)).unwrap();
    assert!(world.room().open.is_none());
    let until = Time(world.now().0 + 10_000_000);
    let status = Status::Paused { until: Some(until) };
    assert_eq!(world.engine().status(), status);
    world.quiet(3.0);
    world.crash();
    world.open();
    assert_eq!(world.engine().status(), status);
    world.quiet(5.0);
    assert!(world.room().open.is_none());
    world.quiet(4.0);
    assert_eq!(world.engine().status(), Status::Listening);
    let stretches = world.stretches();
    assert!(matches!(&stretches[..], [(why, 10..=11)] if why == "paused"));
}

/// "Start listening when Scribe starts" is off.
#[test]
fn a_start_can_leave_it_off() {
    for (crash, paused_for) in [(false, None), (true, None), (false, Some(4))] {
        let mut world = World::listening();
        world.resumes = false;
        let before = world.say(2.0);
        world.quiet(3.0);
        if let Some(seconds) = paused_for {
            let pause = Duration::from_secs(seconds);
            world.engine().pause_for(pause).unwrap();
        }
        if crash {
            world.crash();
        } else {
            world.close();
        }
        world.quiet(5.0);
        let tries = world.room().tries.len();
        world.open();
        world.say(10.0);
        assert_eq!(world.room().tries.len(), tries, "it turned itself on");
        assert_eq!(world.engine().status(), Status::Off);
        // It was turned off with that start, whatever the setting is later.
        world.close();
        world.resumes = true;
        world.open();
        world.quiet(2.0);
        assert_eq!(world.engine().status(), Status::Off);
        assert_eq!(world.engine().turn_on().unwrap(), Turned::On);
        let after = world.say(2.0);
        world.quiet(3.0);
        assert_eq!(world.talk(), [before, after]);
        // From the last moment the engine wrote down on.
        let stretches = world.stretches();
        let paused = matches!(&stretches[..], [(why, 17..=20)] if why == "paused");
        assert!(paused, "{stretches:?}");
    }
    // A pause of the user's own is the same pause as before.
    let mut world = World::listening();
    world.resumes = false;
    world.engine().toggle().unwrap();
    world.close();
    world.open();
    assert_eq!(world.engine().status(), Status::Paused { until: None });
}

/// For the sound that tells the room.
#[test]
fn it_tells_when_the_microphone_hears_the_room_again() {
    let mut world = World::new();
    let opened = |world: &World| *world.app.opened.lock().unwrap();
    world.quiet(2.0);
    assert_eq!(opened(&world), 0);
    world.engine().toggle().unwrap();
    // Not before there is sound.
    assert_eq!(opened(&world), 0);
    world.quiet(1.0);
    assert_eq!(opened(&world), 1);
    // A dictation closes nothing, and another microphone is no new start.
    world.start_dictation("one");
    world.quiet(1.0);
    world.engine().device_changed().unwrap();
    world.quiet(2.0);
    world.break_ears(Some(ServiceError::Gone));
    world.quiet(5.0);
    assert_eq!(world.engine().status(), Status::Listening);
    assert_eq!(opened(&world), 1);
    // Every way it was closed on purpose.
    world.engine().set_away(Some(Away::Locked)).unwrap();
    world.quiet(1.0);
    assert_eq!(opened(&world), 1);
    world.engine().set_away(None).unwrap();
    world.quiet(1.0);
    assert_eq!(opened(&world), 2);
    world.engine().toggle().unwrap();
    world.engine().toggle().unwrap();
    world.quiet(1.0);
    assert_eq!(opened(&world), 3);
    world.engine().someone_is_here().unwrap();
    world.quiet(1.0);
    let guest = world.engine().question().unwrap().id;
    world
        .engine()
        .answer(guest, Answer::EveryoneSaidYes)
        .unwrap();
    world.quiet(1.0);
    assert_eq!(opened(&world), 4);
    world.close();
    world.open();
    world.quiet(1.0);
    assert_eq!(opened(&world), 5);
}

#[test]
fn it_never_starts_before_setup() {
    let mut world = World::new();
    *world.app.may.lock().unwrap() = MayListen::SetupFirst;
    assert_eq!(world.engine().toggle().unwrap(), Turned::SetupFirst);
    assert_eq!(world.engine().turn_on().unwrap(), Turned::SetupFirst);
    world.say(3.0);
    assert!(world.room().tries.is_empty());
    assert_eq!(world.engine().status(), Status::Off);
    // That it is done alone does not turn it on either.
    *world.app.may.lock().unwrap() = MayListen::Yes;
    world.say(3.0);
    assert!(world.room().tries.is_empty());
    assert_eq!(world.engine().toggle().unwrap(), Turned::On);
}

#[test]
fn being_away_has_its_reason() {
    let mut world = World::listening();
    world.quiet(1.0);
    for (away, name) in [
        (Away::Locked, "locked"),
        (Away::NobodyAnswered, "nobody_answered"),
    ] {
        world.engine().set_away(Some(away)).unwrap();
        assert!(world.room().open.is_none());
        assert_eq!(world.engine().status(), Status::Away(away));
        world.say(4.0);
        world.engine().set_away(None).unwrap();
        world.quiet(2.0);
        assert_eq!(world.stretches().last().unwrap(), &(name.to_string(), 4));
    }
    // Paused while away stays paused when that is over.
    world.engine().set_away(Some(Away::Locked)).unwrap();
    world.engine().toggle().unwrap();
    world.engine().set_away(None).unwrap();
    world.quiet(2.0);
    assert!(world.room().open.is_none());
    assert_eq!(world.engine().status(), Status::Paused { until: None });
}

/// Windows starts the apps again after an update and locks the PC first.
#[test]
fn a_start_on_a_locked_pc_opens_no_microphone() {
    let mut world = World::listening();
    let before = world.say(2.0);
    world.close();
    world.quiet(5.0);
    let opened = world.room().tries.len();
    world.away = Some(Away::Locked);
    world.open();
    world.say(3.0);
    assert_eq!(world.room().tries.len(), opened);
    assert_eq!(world.engine().status(), Status::Away(Away::Locked));
    world.engine().set_away(None).unwrap();
    let after = world.say(2.0);
    world.quiet(5.0);
    assert_eq!(world.talk(), [before, after]);
}

/// The key goes on working while the PC goes to sleep, and opens nothing.
#[test]
fn nothing_opens_the_microphone_while_the_pc_goes_to_sleep() {
    let mut world = World::listening();
    world.quiet(1.0);
    world.engine().toggle().unwrap();
    world.engine().sleep().unwrap();
    world.engine().toggle().unwrap();
    world.engine().set_away(Some(Away::Locked)).unwrap();
    world.engine().set_away(None).unwrap();
    world.engine().device_changed().unwrap();
    world.quiet(1.0);
    assert!(world.room().open.is_none());
    world.engine().wake().unwrap();
    assert!(world.room().open.is_some());
}

#[test]
fn a_microphone_that_is_gone_is_a_problem_with_a_name() {
    let mut world = World::listening();
    let before = world.say(2.0);
    world.unplug();
    world.quiet(70.0);
    let gone = Reason::NoMicrophone;
    assert_eq!(
        world.engine().status(),
        Status::Problem(Problem::NotHearing(gone))
    );
    assert_eq!(*world.app.news.lock().unwrap(), [News::NotHearing(gone)]);
    // The app says another one was chosen: no waiting for the next try.
    world.room().unplugged = false;
    world.engine().device_changed().unwrap();
    let after = world.say(2.0);
    world.quiet(5.0);
    assert_eq!(world.talk(), [before, after]);
    let whys: Vec<_> = world.stretches().into_iter().map(|(why, _)| why).collect();
    assert!(whys.iter().all(|why| why == "unplugged"));
}

#[test]
fn the_pc_sleeps() {
    let mut world = World::listening();
    let before = world.say(2.0);
    world.sleep(Duration::from_secs(3600));
    let after = world.say(2.0);
    world.quiet(5.0);
    assert_eq!(world.talk(), [before, after]);
    assert_eq!(world.stretches(), [("asleep".into(), 3600)]);
}

/// Everything heard and not stored, a phrase in the middle of its file, and
/// an open gap: a crash at any tenth of a second loses none of it.
#[test]
fn a_crash_becomes_a_gap_and_loses_no_phrase() {
    for tenths in [3, 11, 20, 24, 31, 47, 60] {
        let mut world = World::listening();
        world.say(1.5);
        world.quiet(3.0);
        world.say(tenths as f64 / 10.0);
        world.crash();
        let crashed = world.now();
        world.quiet(30.0);
        world.open();
        world.say(1.0);
        world.quiet(5.0);
        world.catch_up();
        let talk = world.talk();
        assert_eq!(talk.first().unwrap(), "word1", "{tenths}");
        assert_eq!(talk.last().unwrap(), "word3");
        let stretches = world.timeline().stretches;
        assert_eq!(stretches.len(), 1);
        // It begins where the file ends: what the crash took is in it.
        let from = stretches[0].started_at.timestamp_micros();
        let lost = crashed.0 - from;
        assert!((0..5_000_000).contains(&lost), "{lost} for {tenths}");
        let words = talk.join(" ");
        assert!(words.contains("word2") || lost * 2 >= tenths * 100_000);
    }
}

#[test]
fn a_crash_during_a_gap_keeps_its_reason() {
    let mut world = World::listening();
    world.quiet(1.0);
    world.unplug();
    world.quiet(100.0);
    world.crash();
    world.quiet(50.0);
    world.room().unplugged = false;
    world.open();
    world.quiet(2.0);
    let stretches = world.stretches();
    let [(gone, seconds), (down, rest)] = &stretches[..] else {
        panic!("{stretches:?}");
    };
    assert_eq!((&gone[..], &down[..]), ("unplugged", "not_running"));
    // It was looked at once a minute.
    assert!((40..=100).contains(seconds));
    assert_eq!(seconds + rest, 150);
}

#[test]
fn a_listening_thread_that_dies_is_noticed_and_replaced() {
    let mut world = World::listening();
    let before = world.say(2.0);
    world.quiet(4.0);
    world.break_ears(Some(ServiceError::Gone));
    world.quiet(3.0);
    let after = world.say(2.0);
    world.quiet(5.0);
    assert_eq!(world.engine().status(), Status::Listening);
    assert_eq!(world.talk(), [before, after]);
    let news = [News::Broken(ServiceError::Gone)];
    assert_eq!(*world.app.news.lock().unwrap(), news);
    // Again within the minute: not at once, and it says so.
    world.break_ears(Some(ServiceError::Gone));
    world.quiet(5.0);
    assert_eq!(world.engine().status(), Status::Problem(Problem::Died));
    // Off is off, and the next one does not listen.
    world.engine().toggle().unwrap();
    world.quiet(60.0);
    assert_eq!(world.engine().status(), Status::Paused { until: None });
    assert!(world.room().open.is_none());
    world.engine().toggle().unwrap();
    world.quiet(2.0);
    assert_eq!(world.engine().status(), Status::Listening);
}

#[test]
fn a_microphone_that_may_still_be_open_is_never_called_off() {
    let mut world = World::listening();
    world.say(2.0);
    world.break_ears(Some(ServiceError::Stuck));
    let off = world.engine().toggle();
    assert!(matches!(off, Err(Error::StillOpen)));
    assert_eq!(world.engine().status(), Status::Problem(Problem::Stuck));
    // A dictation does not wait for it.
    world.start_dictation("one");
    world.cancel_dictation("one");
    // It wakes up, and does what was asked for then.
    world.break_ears(None);
    world.quiet(2.0);
    assert!(world.room().open.is_none());
    assert_eq!(world.engine().status(), Status::Paused { until: None });
    let news = [News::Broken(ServiceError::Stuck)];
    assert_eq!(*world.app.news.lock().unwrap(), news);
}

#[test]
fn a_full_drive_is_told_once_and_stops_it() {
    let mut world = World::listening();
    let set = |world: &World, gigabytes: u64| {
        let free = &world.disk.free;
        free.store(gigabytes << 30, std::sync::atomic::Ordering::Relaxed);
    };
    world.say(2.0);
    set(&world, 10);
    world.quiet(90.0);
    set(&world, 0);
    world.quiet(90.0);
    assert_eq!(world.engine().space(), Space::Full);
    let full = Problem::NotHearing(Reason::DiskFull);
    assert_eq!(world.engine().status(), Status::Problem(full));
    let news = world.app.news.lock().unwrap().clone();
    assert!(news.contains(&News::Space(Space::Low)));
    assert!(news.contains(&News::Space(Space::Full)));
    let spaces = news.iter().filter(|one| matches!(one, News::Space(_)));
    assert_eq!(spaces.count(), 2);
}

/// Another program holds the database: what is heard waits in line, and the
/// key still closes the microphone first.
#[test]
fn a_database_that_is_held_loses_nothing() {
    let mut world = World::listening();
    world.busy = false;
    world.quiet(0.3);
    let file = world.folder.path().join(DATABASE_FILE);
    let holder = rusqlite::Connection::open(file).unwrap();
    holder.execute_batch("BEGIN IMMEDIATE").unwrap();
    world.say(0.8);
    world.engine().work();
    let status = world.engine().status();
    assert_eq!(status, Status::Listening, "nothing to store yet");
    assert_eq!(world.engine().toggle().unwrap(), Turned::Off);
    assert!(world.room().open.is_none());
    assert!(world.timeline().phrases.is_empty());
    holder.execute_batch("ROLLBACK").unwrap();
    drop(holder);
    world.engine().work();
    world.crash();
    let tries = world.room().tries.len();
    world.open();
    world.quiet(1.0);
    assert_eq!(world.room().tries.len(), tries, "it forgot that it is off");
    world.catch_up();
    assert_eq!(world.talk(), ["word1"]);
}
