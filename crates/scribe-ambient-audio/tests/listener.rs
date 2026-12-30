//! A listener in a made-up room: opening and closing the microphone, what
//! can go wrong with it, and that every moment is accounted for.

mod common;

use std::{sync::atomic::Ordering, time::Duration};

use common::{
    clip, detector, likeness, noise, ByLoudness, Dice, World, EVENING, FAINT, RATE, ROOM, VOICE,
};
use scribe_ambient_audio::{EndedBy, Event, Gap, Reason, Space, State, Time};

const WINDOW: i64 = 32_000;

/// Within a detector window and a piece of sound.
#[track_caller]
fn about(time: Time, expected: Time) {
    let off = (time.0 - expected.0).abs();
    assert!(off <= WINDOW + 10_000, "{time} is not about {expected}");
}

fn seconds(seconds: f64) -> Duration {
    Duration::from_secs_f64(seconds)
}

fn states(world: &World) -> Vec<State> {
    let states = world.events.iter().filter_map(|event| match event {
        Event::State(state) => Some(*state),
        _ => None,
    });
    states.collect()
}

fn reasons(world: &World) -> Vec<Reason> {
    world.gaps().iter().map(|gap| gap.reason).collect()
}

#[test]
fn a_phrase_is_saved_with_its_times_and_its_sound() {
    for rate in [16_000, 44_100, 48_000] {
        let mut world = World::with(Box::new(detector()), rate, None);
        let speech = clip("jfk.wav");
        world.start();
        let mut dice = Dice(5);
        // A plain way up to the microphone's rate: the detector and the
        // comparison below don't mind.
        let at_rate = |sound: &[f32]| -> Vec<f32> {
            let length = sound.len() * rate as usize / RATE;
            (0..length)
                .map(|i| {
                    let at = i as f64 * RATE as f64 / f64::from(rate);
                    let (low, part) = (at as usize, at.fract() as f32);
                    let next = sound[(low + 1).min(sound.len() - 1)];
                    sound[low] * (1.0 - part) + next * part
                })
                .collect()
        };
        world.play(&at_rate(&noise(&mut dice, ROOM, 2.0)));
        let began = world.now();
        world.play(&at_rate(&speech));
        world.play(&at_rate(&noise(&mut dice, ROOM, 3.0)));

        let phrases = world.phrases();
        assert_eq!(phrases.len(), 1, "{phrases:?}");
        let phrase = &phrases[0];
        assert!(phrase.worth_text && phrase.peak > 0.9);
        assert!(phrase.voice > seconds(6.0) && phrase.voice < seconds(10.0));
        assert_eq!(phrase.ended, EndedBy::Pause);
        assert_eq!(phrase.utc_offset, -6 * 3600);
        // 21:59 in UTC is the afternoon of the same day here.
        let name = "audio/2026-12-28/20261228T2159";
        assert!(phrase.path.starts_with(name), "{}", phrase.path);
        assert!(phrase.path.ends_with(&format!("-{}.opus", phrase.id)));

        // The words are where the clock says they were, to the sample.
        let sound = world.sound(phrase);
        let lead = began.since(phrase.start).as_secs_f64() * RATE as f64;
        let lead = lead.round() as usize;
        let length = speech.len().min(sound.len() - lead);
        assert!(likeness(&sound[lead..lead + length], &speech[..length]) > 0.9);
    }
}

#[test]
fn the_day_folder_is_the_local_day() {
    let mut world = World::new();
    world.start();
    // Half past midnight in UTC, half past six in the evening here.
    world.wait(0.1);
    world.clock.forward(Duration::from_secs(150 * 60));
    world.listener.step();
    world.play(&noise(&mut Dice(1), VOICE, 1.0));
    world.play(&noise(&mut Dice(1), ROOM, 3.0));
    let path = &world.phrases()[0].path;
    assert!(path.starts_with("audio/2026-12-28/20261229T00"), "{path}");
}

#[test]
fn stopping_closes_the_microphone_at_once_and_ends_the_phrase() {
    let mut world = World::new();
    assert!(world.room().open.is_none());
    world.start();
    assert!(world.room().open.is_some());
    world.play(&noise(&mut Dice(1), VOICE, 4.0));
    assert_eq!(world.phrases(), []);
    let now = world.now();
    world.stop(Reason::Paused);
    assert!(world.room().open.is_none());
    let phrase = &world.phrases()[0];
    assert_eq!((phrase.ended, phrase.end), (EndedBy::Asked, now));
    // Nothing opens it again by itself.
    world.wait(120.0);
    assert!(world.room().open.is_none());
    assert_eq!(world.room().tries.len(), 1);
    let resumed = world.now();
    world.start();
    world.play(&noise(&mut Dice(1), ROOM, 1.0));
    let pause = Gap {
        start: now,
        end: resumed,
        reason: Reason::Paused,
    };
    assert_eq!(world.gaps(), [pause]);
    assert_eq!(
        states(&world),
        [
            State::Starting,
            State::Listening,
            State::NotHearing {
                reason: Reason::Paused,
                since: now
            },
            State::Starting,
            State::Listening
        ]
    );
}

#[test]
fn a_pause_that_turns_into_another_is_two_gaps() {
    let mut world = World::new();
    world.start();
    world.play(&noise(&mut Dice(1), ROOM, 1.0));
    world.stop(Reason::Paused);
    world.wait(5.0);
    world.stop(Reason::Away);
    world.wait(5.0);
    world.start();
    world.play(&noise(&mut Dice(1), ROOM, 1.0));
    let gaps = world.gaps();
    let last = &gaps[gaps.len() - 2..];
    assert_eq!(
        (last[0].reason, last[1].reason),
        (Reason::Paused, Reason::Away)
    );
    assert_eq!(last[0].end, last[1].start);
    assert_eq!(last[1].end.since(last[1].start), seconds(5.0));
}

#[test]
fn the_time_since_the_last_run_is_a_gap() {
    let before = Time(EVENING.0 - 3_600_000_000);
    let mut world = World::with(Box::new(ByLoudness), 16_000, Some(before));
    world.start();
    world.play(&noise(&mut Dice(1), ROOM, 1.0));
    let expected = Gap {
        start: before,
        end: EVENING,
        reason: Reason::NotRunning,
    };
    assert_eq!(world.gaps(), [expected]);
}

#[test]
fn an_unplugged_microphone_is_tried_again_at_the_planned_times() {
    let mut world = World::new();
    world.start();
    let mut dice = Dice(1);
    world.play(&noise(&mut dice, VOICE, 3.0));
    let unplugged = world.now();
    let steady = world.room().tries[0] + seconds(3.0);
    world.unplug();
    world.wait(0.1);
    // Told within 5 seconds, the plan says; here with the next step.
    let state = world.listener.state();
    let (reason, since) = (Reason::NoMicrophone, unplugged);
    assert_eq!(state, State::NotHearing { reason, since });
    let phrase = &world.phrases()[0];
    assert_eq!(phrase.end, unplugged, "what was said until then is saved");
    world.wait(140.0);
    let tries: Vec<f64> = world.room().tries[1..]
        .iter()
        .map(|at| (*at - steady).as_secs_f64())
        .collect();
    let expected = [1.0, 3.0, 8.0, 18.0, 48.0, 78.0, 108.0, 138.0];
    assert_eq!(tries.len(), expected.len(), "{tries:?}");
    for (at, expected) in tries.iter().zip(expected) {
        assert!((at - expected).abs() < 1.0, "{tries:?}");
    }
    let notices = |world: &World| {
        let notice = Event::StillNotHearing(Reason::NoMicrophone);
        world.events.iter().filter(|e| **e == notice).count()
    };
    assert_eq!(notices(&world), 1, "one notice, after a minute");

    // Plugged in again, it goes on without a click.
    world.room().unplugged = false;
    world.wait(30.0);
    assert!(world.room().open.is_some());
    let back = world.now();
    world.play(&noise(&mut dice, ROOM, 12.0));
    assert_eq!(world.listener.state(), State::Listening);
    let gap = *world.gaps().last().unwrap();
    assert_eq!((gap.start, gap.reason), (unplugged, Reason::NoMicrophone));
    assert!(gap.end >= back && gap.end.since(back) < seconds(0.1));

    // The next trouble starts with a quick try and a notice of its own.
    world.unplug();
    world.wait(65.0);
    assert_eq!(notices(&world), 2);
    world.check_order();
}

#[test]
fn a_microphone_that_goes_dead_without_a_word_is_noticed() {
    let mut world = World::new();
    world.start();
    world.play(&noise(&mut Dice(1), VOICE, 2.0));
    let heard = world.now();
    world.wait(3.5);
    let since = heard;
    let reason = Reason::NoMicrophone;
    let state = State::NotHearing { reason, since };
    assert!(states(&world).contains(&state), "{:?}", states(&world));
    assert_eq!(world.phrases()[0].end, heard);
}

#[test]
fn a_loose_plug_is_not_tried_ever_faster() {
    let mut world = World::new();
    world.start();
    let mut dice = Dice(1);
    for _ in 0..200 {
        world.play(&noise(&mut dice, ROOM, 0.5));
        world.unplug();
        world.room().unplugged = false;
        world.wait(0.5);
    }
    // 200 seconds: after five tries, one every 30 seconds.
    assert!(
        world.room().tries.len() < 14,
        "{}",
        world.room().tries.len()
    );
}

#[test]
fn a_muted_microphone_is_a_gap_until_sound_returns() {
    let mut world = World::new();
    world.start();
    let mut dice = Dice(1);
    world.play(&noise(&mut dice, VOICE, 2.0));
    world.room().muted = Some(true);
    let muted = world.now();
    world.play(&vec![0.0; 60 * RATE]);
    let phrase = world.phrases()[0].clone();
    // The gap begins where the phrase ended, not inside it.
    let (reason, since) = (Reason::Muted, phrase.end);
    assert_eq!(world.listener.state(), State::NotHearing { reason, since });
    about(phrase.end, muted.plus(seconds(0.5)));
    assert!(world.room().open.is_some(), "it waits for the sound");
    world.room().muted = Some(false);
    let back = world.now();
    world.play(&noise(&mut dice, VOICE, 2.0));
    world.play(&noise(&mut dice, ROOM, 3.0));
    let (start, end) = (phrase.end, back);
    let gap = Gap { start, end, reason };
    assert_eq!(world.gaps().last(), Some(&gap));
    // The first word after it is whole, and doesn't reach into the gap.
    assert_eq!(world.phrases()[1].start, back);
    world.check_order();
}

#[test]
fn digital_silence_without_a_mute_is_told_apart() {
    let mut world = World::new();
    world.start();
    let mut dice = Dice(1);
    world.play(&noise(&mut dice, ROOM, 5.0));
    // A microphone that sends nothing in a short pause isn't broken.
    world.play(&vec![0.0; 8 * RATE]);
    world.play(&noise(&mut dice, ROOM, 2.0));
    assert_eq!(world.gaps().len(), 0);
    let silent = world.now();
    world.play(&vec![0.0; 20 * RATE]);
    let back = world.now();
    world.play(&noise(&mut dice, ROOM, 2.0));
    let gap = Gap {
        start: silent,
        end: back,
        reason: Reason::NoSound,
    };
    assert_eq!(world.gaps().last(), Some(&gap));
}

#[test]
fn sleep_ends_the_phrase_and_waking_opens_the_microphone_again() {
    let mut world = World::new();
    world.start();
    let mut dice = Dice(1);
    world.play(&noise(&mut dice, VOICE, 3.0));
    let slept = world.now();
    world.listener.sleep();
    world.collect();
    assert!(world.room().open.is_none());
    assert_eq!(world.phrases()[0].end, slept);
    world.clock.forward(Duration::from_secs(8 * 3600));
    world.listener.wake();
    world.collect();
    let woke = world.now();
    world.play(&noise(&mut dice, ROOM, 1.0));
    let gap = Gap {
        start: slept,
        end: woke,
        reason: Reason::Asleep,
    };
    assert_eq!(world.gaps().last(), Some(&gap));
    assert_eq!(world.listener.state(), State::Listening);
}

#[test]
fn a_sleep_nobody_told_about_is_noticed_afterwards() {
    let mut world = World::new();
    world.start();
    let mut dice = Dice(1);
    world.play(&noise(&mut dice, VOICE, 3.0));
    let slept = world.now();
    world.clock.forward(Duration::from_secs(8 * 3600));
    let woke = world.now();
    world.play(&noise(&mut dice, ROOM, 2.0));
    assert_eq!(world.phrases()[0].end, slept);
    let gap = *world.gaps().last().unwrap();
    assert_eq!((gap.start, gap.reason), (slept, Reason::Asleep));
    assert!(gap.end.since(woke) < seconds(0.3));
    assert_eq!(world.room().tries.len(), 2, "opened afresh");
}

#[test]
fn a_sleep_that_never_came_does_not_leave_it_deaf() {
    let mut world = World::new();
    world.start();
    world.play(&noise(&mut Dice(1), ROOM, 3.0));
    world.listener.sleep();
    world.wait(59.0);
    assert!(world.room().open.is_none());
    world.wait(2.0);
    assert!(world.room().open.is_some());
}

/// The time asleep is no time awake: the PC may be locked, and says so a
/// moment after it woke.
#[test]
fn a_pc_that_just_woke_waits_to_be_told() {
    let mut world = World::new();
    world.start();
    world.play(&noise(&mut Dice(1), ROOM, 3.0));
    world.listener.sleep();
    world.wait(1.0);
    world.clock.forward(Duration::from_secs(8 * 3600));
    world.wait(59.0);
    assert!(world.room().open.is_none());
    world.wait(2.0);
    assert!(world.room().open.is_some(), "nobody told it");
}

/// The key, or another microphone, in the moment before the PC sleeps.
#[test]
fn a_start_while_the_pc_goes_to_sleep_waits_until_it_wakes() {
    let mut world = World::new();
    world.start();
    world.play(&noise(&mut Dice(1), ROOM, 3.0));
    world.listener.sleep();
    world.stop(Reason::Paused);
    world.listener.start();
    world.wait(1.0);
    assert!(world.room().open.is_none());
    let state = world.listener.state();
    assert!(matches!(
        state,
        State::NotHearing {
            reason: Reason::Asleep,
            ..
        }
    ));
    world.listener.wake();
    assert!(world.room().open.is_some());
}

#[test]
fn a_paused_listener_stays_paused_over_a_sleep() {
    let mut world = World::new();
    world.start();
    world.play(&noise(&mut Dice(1), ROOM, 3.0));
    world.stop(Reason::Paused);
    world.listener.sleep();
    world.clock.forward(Duration::from_secs(3600));
    world.listener.wake();
    world.wait(100.0);
    assert!(world.room().open.is_none());
    let state = world.listener.state();
    assert!(matches!(
        state,
        State::NotHearing {
            reason: Reason::Paused,
            ..
        }
    ));
}

#[test]
fn sound_lost_on_the_way_is_a_gap_and_the_times_stay_right() {
    let mut world = World::new();
    world.start();
    let mut dice = Dice(1);
    world.play(&noise(&mut dice, ROOM, 5.0));
    // Two seconds never arrive.
    let lost = world.now();
    world.clock.forward(seconds(2.0));
    world.play(&noise(&mut dice, ROOM, 5.0));
    let gap = *world.gaps().last().unwrap();
    assert_eq!(gap.reason, Reason::Lost);
    assert_eq!(gap.end.since(gap.start), seconds(2.0));
    assert!(gap.start.since(lost) < seconds(2.1));
    let spoke = world.now();
    world.play(&noise(&mut dice, VOICE, 2.0));
    world.play(&noise(&mut dice, ROOM, 3.0));
    about(world.phrases()[0].start, Time(spoke.0 - 1_000_000));
    world.check_order();
}

#[test]
fn a_clock_that_was_set_counts_from_the_next_phrase() {
    let mut world = World::new();
    world.start();
    let mut dice = Dice(1);
    world.play(&noise(&mut dice, VOICE, 3.0));
    let set = world.now();
    world.clock.set(-3600);
    world.play(&noise(&mut dice, VOICE, 3.0));
    world.play(&noise(&mut dice, ROOM, 5.0));
    let phrases = world.phrases();
    assert_eq!(phrases.len(), 2);
    assert_eq!(phrases[0].start, EVENING);
    assert!(phrases[0].end.since(set) < seconds(1.1));
    let spoken = phrases[1].end.0 - phrases[1].start.0 + phrases[0].end.0 - phrases[0].start.0;
    assert!((spoken - 6_500_000).abs() <= WINDOW + 1_000);
    about(phrases[1].end, Time(EVENING.0 - 3_600_000_000 + 6_500_000));
    // Nothing went unheard.
    assert_eq!(reasons(&world).len(), 0);
}

/// Microphones count their own seconds, and not quite ours.
#[test]
fn the_times_of_a_fast_microphone_do_not_drift() {
    let mut world = World::new();
    world.start();
    let mut dice = Dice(1);
    let quiet = noise(&mut dice, ROOM, 0.1);
    // 0.05 percent fast: 1.8 seconds an hour.
    for _ in 0..36_000 {
        world.play(&quiet);
        world.clock.forward(Duration::from_micros(50));
    }
    let spoke = world.now();
    world.play(&noise(&mut dice, VOICE, 2.0));
    world.play(&noise(&mut dice, ROOM, 3.0));
    about(world.phrases()[0].start, Time(spoke.0 - 1_000_000));
    assert_eq!(world.gaps().len(), 0);
}

#[test]
fn asking_for_the_open_phrase_does_not_stop_the_sentence() {
    let mut world = World::new();
    world.start();
    let mut dice = Dice(1);
    world.play(&noise(&mut dice, VOICE, 5.0));
    world.listener.cut();
    world.collect();
    assert_eq!(world.phrases().len(), 1);
    world.play(&noise(&mut dice, VOICE, 5.0));
    world.play(&noise(&mut dice, ROOM, 3.0));
    let phrases = world.phrases();
    assert_eq!(phrases.len(), 2);
    assert_eq!(phrases[0].ended, EndedBy::Asked);
    assert_eq!(phrases[1].start, phrases[0].end);
    assert_eq!(world.gaps().len(), 0);
}

#[test]
fn faint_sound_is_saved_without_being_worth_text() {
    let mut world = World::new();
    world.start();
    let mut dice = Dice(1);
    world.play(&noise(&mut dice, ROOM, 2.0));
    world.play(&noise(&mut dice, FAINT, 2.0));
    world.play(&noise(&mut dice, ROOM, 3.0));
    let phrase = &world.phrases()[0];
    assert!(!phrase.worth_text);
    assert_eq!((phrase.peak, phrase.voice), (0.4, Duration::ZERO));
    assert!(world.sound(phrase).len() > 3 * RATE);
}

#[test]
fn a_sample_that_is_no_number_does_no_harm() {
    let mut world = World::with(Box::new(detector()), 16_000, None);
    world.start();
    let bad = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1e30];
    world.play(&bad.repeat(400));
    let mut dice = Dice(1);
    world.play(&noise(&mut dice, ROOM, 3.0));
    world.play(&clip("jfk.wav"));
    world.play(&noise(&mut dice, ROOM, 3.0));
    let last = world.phrases().pop().unwrap();
    assert!(last.worth_text && last.voice > seconds(6.0));
}

/// Everything the listener says it heard adds up: phrases joined back
/// together are the talk, over cuts at the longest length too.
#[test]
fn a_long_talk_comes_out_whole() {
    let mut world = World::new();
    world.start();
    let mut dice = Dice(4);
    let talk = noise(&mut dice, VOICE, 95.0);
    world.play(&talk);
    world.play(&noise(&mut dice, ROOM, 3.0));
    let phrases = world.phrases();
    assert!(phrases.len() >= 4);
    let mut joined = Vec::new();
    for (at, phrase) in phrases.iter().enumerate() {
        if at > 0 {
            assert_eq!(phrase.start, phrases[at - 1].end);
            assert_eq!(phrases[at - 1].ended, EndedBy::Longest);
        }
        joined.extend(world.sound(phrase));
    }
    assert!(joined.len() >= talk.len());
    // Noise is hard on Opus, but each second is still most like itself.
    for second in 0..95 {
        let range = second * RATE..(second + 1) * RATE;
        let own = likeness(&joined[range.clone()], &talk[range.clone()]);
        let later = likeness(&joined[range.clone()][1..], &talk[range][..RATE - 1]);
        assert!(
            own > 0.5 && own > later.abs() * 2.0,
            "{second}: {own} {later}"
        );
    }
}

#[test]
fn a_disk_that_fills_up_costs_only_what_did_not_fit() {
    let mut world = World::new();
    world.start();
    let mut dice = Dice(1);
    world.play(&noise(&mut dice, VOICE, 2.0));
    world.disk.room.store(10_000, Ordering::Relaxed);
    let talk = noise(&mut dice, VOICE, 10.0);
    world.play(&talk);
    assert!(world.room().open.is_none(), "it doesn't pretend to listen");
    let phrase = world.phrases()[0].clone();
    assert_eq!(phrase.ended, EndedBy::Disk);
    let saved = world.sound(&phrase);
    assert!(saved.len() > 3 * RATE, "{}", saved.len());
    let State::NotHearing { reason, since } = world.listener.state() else {
        panic!("{:?}", world.listener.state())
    };
    assert_eq!((reason, since), (Reason::NotSaved, phrase.end));

    // Still full: the microphone stays closed, whatever the schedule says.
    world.wait(70.0);
    assert!(world.room().open.is_none());
    assert_eq!(world.room().tries.len(), 1);
    let notice = Event::StillNotHearing(Reason::NotSaved);
    assert!(world.events.contains(&notice));

    world.disk.room.store(u64::MAX, Ordering::Relaxed);
    world.play(&noise(&mut dice, ROOM, 31.0));
    world.play(&noise(&mut dice, VOICE, 2.0));
    world.play(&noise(&mut dice, ROOM, 3.0));
    let gap = *world.gaps().last().unwrap();
    assert_eq!((gap.start, gap.reason), (phrase.end, Reason::NotSaved));
    assert_eq!(world.phrases().len(), 2);
    world.check_order();
    // No litter from trying.
    let day = world.folder.path().join("audio/2026-12-28");
    assert_eq!(std::fs::read_dir(day).unwrap().count(), 2);
    assert_eq!(std::fs::read_dir(world.folder.path()).unwrap().count(), 1);
}

/// Wherever the disk fills up, the phrases that are reported are whole, and
/// the rest is in a gap.
#[test]
fn a_disk_can_fill_up_at_any_byte() {
    for room in (0..60_000).step_by(1_709) {
        let mut world = World::new();
        world.start();
        world.disk.room.store(room, Ordering::Relaxed);
        let mut dice = Dice(room);
        world.play(&noise(&mut dice, VOICE, 40.0));
        world.play(&noise(&mut dice, ROOM, 3.0));
        world.stop(Reason::Off);
        world.start();
        world.disk.room.store(u64::MAX, Ordering::Relaxed);
        world.play(&noise(&mut dice, ROOM, 1.0));
        let mut end = EVENING;
        for phrase in world.phrases() {
            assert_eq!(phrase.start, end);
            assert!(!world.sound(&phrase).is_empty());
            end = phrase.end;
        }
        let gap = world.gaps()[0];
        assert_eq!((gap.start, gap.reason), (end, Reason::NotSaved), "{room}");
        world.check_order();
    }
}

#[test]
fn little_room_is_told_and_very_little_pauses() {
    let mut world = World::new();
    world.start();
    let mut dice = Dice(1);
    let mut spaces = Vec::new();
    for gigabytes in [100, 19, 4, 50] {
        world
            .disk
            .free
            .store(gigabytes * 1_000_000_000, Ordering::Relaxed);
        world.play(&noise(&mut dice, ROOM, 31.0));
    }
    world.disk.free.store(999_999_999, Ordering::Relaxed);
    world.play(&noise(&mut dice, ROOM, 31.0));
    assert!(world.room().open.is_none());
    let state = world.listener.state();
    assert!(matches!(
        state,
        State::NotHearing {
            reason: Reason::DiskFull,
            ..
        }
    ));
    world.disk.free.store(100_000_000_000, Ordering::Relaxed);
    world.play(&noise(&mut dice, ROOM, 31.0));
    assert!(world.room().open.is_some());
    for event in &world.events {
        if let Event::Space(space) = event {
            spaces.push(*space);
        }
    }
    use Space::*;
    assert_eq!(spaces, [Low, TextOnly, Enough, Full, Enough]);
}
