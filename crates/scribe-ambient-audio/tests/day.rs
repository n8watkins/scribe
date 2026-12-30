//! A whole day in one go: 24 hours of a microphone whose clock is a little
//! fast, with talk, mutes, pauses, a sleep and a loose plug. The memory in
//! use must not grow, and every second must be accounted for.
//!
//! In a file of its own because it counts every byte the program holds.

mod common;

use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};

use common::{noise, Dice, World, EVENING, FAINT, RATE, ROOM, VOICE};
use scribe_ambient_audio::{Event, Phrase, Reason, Time};

struct Counting;

static HELD: AtomicUsize = AtomicUsize::new(0);
static MOST: AtomicUsize = AtomicUsize::new(0);

// SAFETY: hands everything to the system's allocator and only counts.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let held = HELD.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
        MOST.fetch_max(held, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        HELD.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// What came out of an hour, without keeping its events.
#[derive(Default)]
struct Tally {
    phrases: usize,
    phrase_time: Duration,
    gaps: Vec<(Reason, Duration)>,
    last: Option<Time>,
    /// The longest stretch between two things that were told.
    longest_unknown: Duration,
}

impl Tally {
    fn take(&mut self, world: &mut World) {
        for event in world.events.drain(..) {
            let (start, end) = match event {
                Event::Phrase(Phrase { start, end, .. }) => {
                    self.phrases += 1;
                    self.phrase_time += end.since(start);
                    (start, end)
                }
                Event::Gap(gap) => {
                    self.gaps.push((gap.reason, gap.end.since(gap.start)));
                    (gap.start, gap.end)
                }
                Event::HeardUntil(time) => (time, time),
                _ => continue,
            };
            if let Some(last) = self.last {
                assert!(start >= last, "{start} comes after {last}");
                self.longest_unknown = self.longest_unknown.max(start.since(last));
            }
            self.last = Some(end);
        }
    }
}

#[test]
fn a_day_of_listening_holds_no_more_memory_than_its_first_hours() {
    let mut world = World::new();
    let mut tally = Tally::default();
    let mut dice = Dice(24);
    world.start();
    let quiet = noise(&mut dice, ROOM, 1.0);
    let zeros = vec![0.0; RATE];
    // A pause of its own after each part, so that nothing depends on the hour.
    let mut play = |world: &mut World, sound: &[f32], seconds: usize| {
        for _ in 0..seconds {
            world.play(sound);
            // 0.01 percent fast: 8.6 seconds a day.
            world.clock.forward(Duration::from_micros(100));
            tally.take(world);
        }
    };
    let (mut most, mut at_rest) = (Vec::new(), Vec::new());
    for _ in 0..24 {
        MOST.store(HELD.load(Ordering::Relaxed), Ordering::Relaxed);
        let begins = world.now();
        // A talk without a pause, a remark, something faint.
        for (level, seconds) in [(VOICE, 60), (VOICE, 2), (FAINT, 3)] {
            for _ in 0..seconds {
                world.play(&noise(&mut dice, level, 1.0));
            }
            play(&mut world, &quiet, 120);
        }
        // Muted for five minutes.
        world.room().muted = Some(true);
        play(&mut world, &zeros, 300);
        world.room().muted = Some(false);
        play(&mut world, &quiet, 60);
        // Paused for ten.
        world.stop(Reason::Paused);
        world.wait(600.0);
        world.start();
        play(&mut world, &quiet, 60);
        // Unplugged for a few seconds.
        world.unplug();
        world.wait(5.0);
        world.room().unplugged = false;
        while world.room().open.is_none() {
            world.wait(0.1);
        }
        play(&mut world, &quiet, 60);
        // Asleep for five minutes.
        world.listener.sleep();
        world.clock.forward(Duration::from_secs(300));
        world.listener.wake();
        // The rest of the hour is quiet.
        let left = Duration::from_secs(3600).saturating_sub(world.now().since(begins));
        play(&mut world, &quiet, left.as_secs() as usize);
        most.push(MOST.load(Ordering::Relaxed));
        at_rest.push(HELD.load(Ordering::Relaxed));
    }
    world.stop(Reason::Off);
    tally.take(&mut world);

    let day = tally.last.unwrap().since(EVENING);
    assert!(day > Duration::from_secs(86_300), "{day:?}");
    println!(
        "{} phrases, {:?} of sound",
        tally.phrases, tally.phrase_time
    );
    // Each hour: three phrases and more for the long talk.
    assert!(tally.phrases >= 24 * 5);
    let talk = Duration::from_secs(24 * 65);
    assert!(tally.phrase_time > talk && tally.phrase_time < talk + Duration::from_secs(24 * 8));
    for (reason, count, each) in [
        (Reason::Muted, 24, 300.0),
        (Reason::Paused, 24, 600.0),
        (Reason::NoMicrophone, 24, 8.0),
        (Reason::Asleep, 24, 300.0),
    ] {
        let found = tally.gaps.iter().filter(|(own, _)| *own == reason);
        let lengths: Vec<f64> = found.map(|(_, length)| length.as_secs_f64()).collect();
        assert_eq!(lengths.len(), count, "{reason:?}");
        for length in lengths {
            assert!((length - each).abs() < 1.0, "{reason:?}: {length}");
        }
    }
    assert_eq!(tally.gaps.len(), 24 * 4, "{:?}", tally.gaps);
    // Never more than a minute or so without a word on where it is.
    assert!(
        tally.longest_unknown < Duration::from_secs(62),
        "{:?}",
        tally.longest_unknown
    );

    println!("held at the end of each hour: {at_rest:?}");
    println!("the most held in each hour: {most:?}");
    // At rest nothing depends on what was said, so any growth is a leak.
    let (second, last) = (at_rest[1], *at_rest[2..].iter().max().unwrap());
    assert!(last < second + 64 * 1024, "{at_rest:?}");
    // The most it holds depends on where a long talk is cut, within bounds.
    assert!(*most.iter().max().unwrap() < 8 * 1024 * 1024, "{most:?}");
}
