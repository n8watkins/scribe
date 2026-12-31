//! What a start makes of a call that a crash cut off: real files and a real
//! database, made-up devices and sound.

mod common;

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use common::{noise, ByLoudness, Dice, Room, SmallDisk, TestClock, TestInput, OFFSET, ROOM, VOICE};
use scribe_ambient::{
    audio::{self, Agreed, Clock, Disk, Listener, Rules, Sides, Time, Track},
    recover_calls,
    store::{AmbientStore, CallEnd, Captures, NewCall, Reason, Side, State, Uuid, What, WholeCall},
};

const RATE: usize = 16_000;

/// A PC on which a call is recorded.
struct Pc {
    /// Before the folder: Windows removes no file that is open.
    store: AmbientStore,
    folder: tempfile::TempDir,
    clock: Arc<TestClock>,
    dice: Dice,
}

/// A call under way.
struct Recording {
    id: Uuid,
    rooms: [Arc<Mutex<Room>>; 2],
    sides: Sides,
}

impl Pc {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        Self {
            store: AmbientStore::open(folder.path()).unwrap(),
            folder,
            clock: TestClock::new(OFFSET),
            dice: Dice(5),
        }
    }

    fn now(&self) -> Time {
        self.clock.now().time
    }

    /// Writes the call down and then records it, as the engine will.
    fn call(&mut self) -> Recording {
        let id = Uuid::new_v4();
        let now = self.now();
        self.store
            .begin_call(&NewCall {
                uuid: id,
                app_key: "chatter",
                app_name: "Chatter",
                agreed_at: moment(now).to_utc(),
                started_at: moment(now),
            })
            .unwrap();
        let rooms = [(); 2].map(|()| {
            Arc::new(Mutex::new(Room {
                rate: RATE as u32,
                ..Room::default()
            }))
        });
        let disk = SmallDisk::new();
        let side = |room: &Arc<Mutex<Room>>| audio::Side {
            input: Box::new(TestInput(Arc::clone(room), Arc::clone(&self.clock))),
            scorer: Box::new(ByLoudness),
        };
        let mut sides = Sides::new(
            Agreed::everyone(now),
            self.folder.path(),
            id,
            [side(&rooms[0]), side(&rooms[1])],
            &Rules::default(),
            &(disk as Arc<dyn Disk>),
            &(Arc::clone(&self.clock) as Arc<dyn Clock>),
        );
        sides.me.start();
        sides.them.start();
        Recording { id, rooms, sides }
    }

    /// Both sides hear something this loud for some seconds.
    fn play(&mut self, call: &mut Recording, loud: [f32; 2], seconds: f64) {
        let sounds = loud.map(|loud| noise(&mut self.dice, loud, seconds));
        let steps = sounds[0].len().div_ceil(RATE / 10);
        for step in 0..steps {
            self.clock.forward(Duration::from_millis(100));
            for (room, sound) in call.rooms.iter().zip(&sounds) {
                let part = sound.chunks(RATE / 10).nth(step).unwrap().to_vec();
                let sink = room.lock().unwrap().open.clone();
                sink.unwrap().sound(part, Duration::ZERO);
            }
            for side in [&mut call.sides.me, &mut call.sides.them] {
                Listener::step(side);
            }
        }
    }

    /// Nothing gets to finish, and the PC starts again.
    fn crash(self, calls: Vec<Recording>) -> Self {
        for call in calls {
            std::mem::forget(call.sides);
        }
        let Self {
            store,
            folder,
            clock,
            dice,
        } = self;
        drop(store);
        clock.forward(Duration::from_secs(60));
        Self {
            store: AmbientStore::open(folder.path()).unwrap(),
            folder,
            clock,
            dice,
        }
    }

    fn recover(&mut self) -> usize {
        let clock = Arc::clone(&self.clock);
        let rules = Rules::default();
        let found = recover_calls(&mut self.store, &*clock, &rules, &mut ByLoudness).unwrap();
        // As a start does after it.
        assert!(self.store.recover().unwrap().erased);
        found
    }

    fn whole(&self, call: Uuid) -> WholeCall {
        self.store.whole_call(call).unwrap().unwrap()
    }

    fn folder(&self, call: Uuid) -> PathBuf {
        self.folder.path().join("calls").join(call.to_string())
    }
}

fn moment(time: Time) -> scribe_ambient::store::Moment {
    let zone = chrono::FixedOffset::east_opt(OFFSET).unwrap();
    chrono::DateTime::from_timestamp_micros(time.0)
        .unwrap()
        .with_timezone(&zone)
}

#[test]
fn a_call_that_a_crash_cut_off_is_whole_again() {
    let mut pc = Pc::new();
    let mut call = pc.call();
    pc.store.set_captures(call.id, Captures::App).unwrap();
    let began = pc.now();
    pc.play(&mut call, [ROOM, ROOM], 3.0);
    // They talk at the same time.
    pc.play(&mut call, [VOICE, VOICE], 5.0);
    let gap = moment(pc.now());
    pc.play(&mut call, [ROOM, VOICE], 4.0);
    pc.store
        .add_call_gap(call.id, Side::Me, Reason::Unplugged, gap, None)
        .unwrap();
    let (id, crashed) = (call.id, pc.now());
    let mut pc = pc.crash(vec![call]);
    assert_eq!(pc.store.call(id).unwrap().unwrap().ended_at, None);

    assert_eq!(pc.recover(), 2);
    let whole = pc.whole(id);
    assert_eq!(whole.call.ended_by, Some(CallEnd::Crashed));
    let end = whole.call.ended_at.unwrap();
    // At most the last second was not on disk yet.
    assert!(end <= moment(crashed) && end > moment(crashed) - chrono::TimeDelta::seconds(2));
    assert!(
        end >= whole
            .phrases
            .iter()
            .map(|l| l.phrase.ended_at)
            .max()
            .unwrap()
    );
    assert_eq!(whole.gaps[0].gap.ended_at, Some(end));
    let mut sides: Vec<Side> = whole.phrases.iter().map(|line| line.side).collect();
    sides.sort_unstable();
    assert_eq!(sides, Side::BOTH);
    for line in &whole.phrases {
        let phrase = &line.phrase;
        assert_eq!(phrase.state, State::Pending);
        assert_eq!(phrase.conversation, whole.call.conversation);
        assert!(phrase.started_at > moment(began));
        assert_eq!(phrase.started_at.offset().local_minus_utc(), OFFSET);
        // Its sound is where the text queue will look for it.
        let path = pc.folder.path().join(phrase.audio.as_ref().unwrap());
        let sound = audio::read_phrase(&path, audio::For::Text).unwrap();
        assert!(sound.samples.len() > 4 * RATE);
    }
    let first = pc.store.next_pending().unwrap().unwrap();
    assert_eq!(first.id, whole.phrases[0].phrase.id);

    // Another start finds nothing new and changes nothing.
    let mut pc = pc.crash(Vec::new());
    assert_eq!(pc.recover(), 0);
    assert_eq!(pc.whole(id), whole);
}

#[test]
fn what_was_stored_before_the_crash_is_there_once() {
    let mut pc = Pc::new();
    let mut call = pc.call();
    pc.play(&mut call, [ROOM, ROOM], 3.0);
    pc.play(&mut call, [ROOM, VOICE], 3.0);
    // A long pause, so that this one is finished and told.
    pc.play(&mut call, [ROOM, ROOM], 10.0);
    pc.play(&mut call, [VOICE, ROOM], 3.0);
    let id = call.id;
    let told: Vec<_> = call.sides.them.events().into_iter().collect();
    let phrases = told.into_iter().filter_map(|event| match event {
        audio::Event::Phrase(phrase) => Some(phrase),
        _ => None,
    });
    let phrases: Vec<audio::Phrase> = phrases.collect();
    let [phrase] = &phrases[..] else { panic!() };
    let new = scribe_ambient::store::NewPhrase {
        uuid: phrase.id,
        source: scribe_ambient::store::Source::Call,
        started_at: moment(phrase.start),
        ended_at: moment(phrase.end).to_utc(),
        arrives: scribe_ambient::store::Arrival::Pending,
        audio: Some(format!("calls/{id}/{}/{}", Track::Them, phrase.path)),
    };
    pc.store.add_call_phrase(id, Side::Them, &new).unwrap();

    let mut pc = pc.crash(vec![call]);
    assert_eq!(pc.recover(), 1);
    let sides: Vec<Side> = pc.whole(id).phrases.iter().map(|line| line.side).collect();
    assert_eq!(sides, [Side::Them, Side::Me]);
}

#[test]
fn a_deleted_call_stays_deleted_through_a_crash() {
    let mut pc = Pc::new();
    let mut deleted = pc.call();
    pc.play(&mut deleted, [ROOM, ROOM], 3.0);
    pc.play(&mut deleted, [VOICE, VOICE], 3.0);
    let now = moment(pc.now()).to_utc();
    // It could still be undone, but nobody will.
    let what = What::Call(deleted.id);
    assert!(pc.store.delete(what, now).unwrap().is_some());
    let mut silent = pc.call();
    pc.play(&mut silent, [ROOM, ROOM], 3.0);

    let (deleted_id, silent_id) = (deleted.id, silent.id);
    assert!(pc.folder(deleted_id).exists());
    let mut pc = pc.crash(vec![deleted, silent]);
    assert_eq!(pc.recover(), 0);
    // And of a call nobody spoke in nothing is kept.
    for id in [deleted_id, silent_id] {
        assert_eq!(pc.store.call(id).unwrap(), None);
        assert!(!pc.folder(id).exists());
    }
    assert!(pc.store.next_pending().unwrap().is_none());
}

#[test]
fn what_was_said_in_deleted_minutes_is_not_found_again() {
    let mut pc = Pc::new();
    let mut call = pc.call();
    pc.play(&mut call, [ROOM, ROOM], 3.0);
    pc.play(&mut call, [VOICE, VOICE], 3.0);
    let now = moment(pc.now()).to_utc();
    let what = What::Range(now - chrono::TimeDelta::minutes(10), now);
    let deletion = pc.store.delete(what, now).unwrap().unwrap();
    assert!(pc.store.erase(deletion.id).unwrap().finished);
    let id = call.id;
    let mut pc = pc.crash(vec![call]);
    assert_eq!(pc.recover(), 0);
    assert_eq!(pc.store.call(id).unwrap(), None);
    assert!(!pc.folder(id).exists());
}

#[test]
fn one_damaged_file_keeps_nothing_else_from_being_found() {
    let mut pc = Pc::new();
    let mut call = pc.call();
    pc.play(&mut call, [ROOM, ROOM], 3.0);
    pc.play(&mut call, [VOICE, ROOM], 3.0);
    let id = call.id;
    let day = pc.folder(id).join("them/audio/2026-12-28");
    std::fs::create_dir_all(&day).unwrap();
    let damaged = day.join(format!("20261228T215901000Z-{}.opus", Uuid::new_v4()));
    std::fs::write(&damaged, "no sound at all").unwrap();
    let mut pc = pc.crash(vec![call]);
    assert_eq!(pc.recover(), 1);
    assert_eq!(pc.whole(id).phrases[0].side, Side::Me);
}
