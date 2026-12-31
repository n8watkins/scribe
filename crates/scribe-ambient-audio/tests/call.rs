//! Both sides of a call, with made-up devices. No sound device is needed.

mod common;

use std::{
    path::Path,
    sync::{mpsc, Arc, Mutex},
    thread::{self, sleep},
    time::Duration,
};

use common::{noise, ByLoudness, Dice, Room, SmallDisk, TestClock, EVENING, RATE, ROOM, VOICE};
use scribe_ambient_audio::{
    read_phrase, recover_call, side_folder, Agreed, Call, Clock, Disk, EndedBy, Event, Filler, For,
    Input, InputError, Listener, OpenInput, Phrase, RealDisk, Reason, Rules, Side, Sides, Sink,
    State, SystemClock, Time, Track,
};
use uuid::Uuid;

/// What Windows would say of the call app's sound: opened like a microphone,
/// and quiet when nothing plays.
struct App(common::TestInput);

impl Input for App {
    fn open(&mut self, sink: Sink) -> Result<OpenInput, InputError> {
        self.0.open(sink)
    }

    fn silence_is_real(&self) -> bool {
        true
    }
}

/// A call between made-up devices, stepped by hand.
struct TestCall {
    folder: tempfile::TempDir,
    id: Uuid,
    clock: Arc<TestClock>,
    disk: Arc<SmallDisk>,
    rooms: [Arc<Mutex<Room>>; 2],
    sides: Sides,
    events: Vec<(Track, Event)>,
}

fn room(rate: u32) -> Arc<Mutex<Room>> {
    Arc::new(Mutex::new(Room {
        rate,
        ..Room::default()
    }))
}

fn side(input: impl Input + 'static) -> Side {
    Side {
        input: Box::new(input),
        scorer: Box::new(ByLoudness),
    }
}

impl TestCall {
    fn new(rates: [u32; 2]) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let id = Uuid::new_v4();
        let clock = TestClock::new(-6 * 3600);
        let disk = SmallDisk::new();
        let rooms = rates.map(room);
        let [me, them] = &rooms;
        let input = |room: &Arc<Mutex<Room>>| common::TestInput(Arc::clone(room), clock.clone());
        let sides = Sides::new(
            Agreed::everyone(EVENING),
            folder.path(),
            id,
            [side(input(me)), side(App(input(them)))],
            &Rules::default(),
            &(Arc::clone(&disk) as Arc<dyn Disk>),
            &(Arc::clone(&clock) as Arc<dyn Clock>),
        );
        Self {
            folder,
            id,
            clock,
            disk,
            rooms,
            sides,
            events: Vec::new(),
        }
    }

    fn both(&mut self, run: impl Fn(&mut Listener)) {
        for track in Track::BOTH {
            let listener = match track {
                Track::Me => &mut self.sides.me,
                Track::Them => &mut self.sides.them,
            };
            run(listener);
            let events = listener.events().into_iter();
            self.events.extend(events.map(|event| (track, event)));
        }
    }

    fn sink(&self, track: Track) -> Option<Sink> {
        self.rooms[track as usize].lock().unwrap().open.clone()
    }

    /// Both sides hear something for as long as it lasts, at 16 kHz.
    fn play(&mut self, me: &[f32], them: &[f32]) {
        assert_eq!(me.len(), them.len());
        for (me, them) in me.chunks(RATE / 10).zip(them.chunks(RATE / 10)) {
            self.clock
                .forward(Duration::from_secs_f64(me.len() as f64 / RATE as f64));
            for (track, sound) in [(Track::Me, me), (Track::Them, them)] {
                if let Some(sink) = self.sink(track) {
                    sink.sound(sound.to_vec(), Duration::ZERO);
                }
            }
            self.both(Listener::step);
        }
    }

    fn phrases(&self, of: Track) -> Vec<Phrase> {
        let phrases = self.events.iter().filter_map(|event| match event {
            (track, Event::Phrase(phrase)) if *track == of => Some(phrase.clone()),
            _ => None,
        });
        phrases.collect()
    }

    /// The reasons for the gaps of a side after its first sound.
    fn gaps(&self, of: Track) -> Vec<Reason> {
        let gaps = self.events.iter().filter_map(|event| match event {
            (track, Event::Gap(gap)) if *track == of && gap.start > EVENING => Some(gap.reason),
            _ => None,
        });
        gaps.collect()
    }

    /// When the first loud sample of a phrase was, by its file.
    fn begins(&self, track: Track, phrase: &Phrase) -> Time {
        let path = side_folder(self.folder.path(), self.id, track).join(&phrase.path);
        let sound = read_phrase(&path, For::Text).unwrap();
        let loud = sound.samples.iter().position(|s| s.abs() > VOICE / 2.0);
        sound.start.unwrap().plus_samples(loud.unwrap() as u64)
    }
}

fn files_below(folder: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return 0;
    };
    let count = |entry: std::io::Result<std::fs::DirEntry>| {
        let path = entry.unwrap().path();
        match path.is_dir() {
            true => files_below(&path),
            false => 1,
        }
    };
    entries.map(count).sum()
}

#[test]
fn each_phrase_knows_its_side_and_nothing_is_there_before_the_start() {
    let mut call = TestCall::new([RATE as u32; 2]);
    let mut dice = Dice(1);
    let quiet = noise(&mut dice, ROOM, 4.0);
    let voice = noise(&mut dice, VOICE, 2.0);
    let nothing = vec![0.0; RATE * 4];

    call.play(&quiet, &nothing);
    assert!(call.rooms.iter().all(|room| {
        let room = room.lock().unwrap();
        room.open.is_none() && room.tries.is_empty()
    }));
    assert_eq!(files_below(call.folder.path()), 0);

    call.both(Listener::start);
    call.play(&quiet, &nothing);
    // They speak, then I do, then both at once.
    call.play(&quiet[..2 * RATE], &voice);
    call.play(&quiet, &nothing);
    call.play(&voice, &nothing[..2 * RATE]);
    call.play(&quiet, &nothing);
    call.play(&voice, &voice);
    call.play(&quiet, &nothing);
    call.both(|side| side.stop(Reason::Off));

    let (me, them) = (call.phrases(Track::Me), call.phrases(Track::Them));
    assert_eq!((me.len(), them.len()), (2, 2));
    assert!(them[0].start < me[0].start && me[0].start < them[1].start);
    assert_eq!(me[1].start, them[1].start);
    for (track, phrase) in [(Track::Me, &me[1]), (Track::Them, &them[1])] {
        let file = side_folder(call.folder.path(), call.id, track).join(&phrase.path);
        assert!(file.exists(), "{}", file.display());
    }
    // All-day listening has its own folder, and it stays empty.
    assert!(!call.folder.path().join("audio").exists());
}

/// Nobody on the other side says anything for ten minutes: no gap, and it is
/// known to have been heard. The same from a microphone is a gap.
#[test]
fn an_app_that_plays_nothing_is_no_trouble() {
    let mut call = TestCall::new([RATE as u32; 2]);
    call.both(Listener::start);
    let nothing = vec![0.0; RATE * 60];
    for _ in 0..10 {
        call.play(&nothing, &nothing);
    }
    assert_eq!(call.gaps(Track::Them), []);
    assert_eq!(call.sides.them.state(), State::Listening);
    let told = |of| {
        let told =
            |event: &&(Track, Event)| event.0 == of && matches!(event.1, Event::HeardUntil(_));
        call.events.iter().filter(told).count()
    };
    assert_eq!((told(Track::Me), told(Track::Them)), (0, 10));
    assert_ne!(call.sides.me.state(), State::Listening);
}

#[test]
fn trouble_on_one_side_leaves_the_other_alone() {
    let mut call = TestCall::new([RATE as u32; 2]);
    call.both(Listener::start);
    let mut dice = Dice(2);
    let quiet = noise(&mut dice, ROOM, 3.0);
    let voice = noise(&mut dice, VOICE, 3.0);
    call.play(&quiet, &quiet);
    // The microphone is pulled out while they speak, and comes back.
    let sink = call.sink(Track::Me).unwrap();
    sink.failed(InputError("unplugged".into()));
    call.both(Listener::step);
    call.play(&voice, &voice);
    call.play(&quiet, &quiet);
    call.play(&voice, &quiet);
    call.play(&quiet, &quiet);
    assert_eq!(call.gaps(Track::Me), [Reason::NoMicrophone]);
    assert_eq!(call.gaps(Track::Them), []);
    assert_eq!(call.phrases(Track::Them).len(), 1);
    assert_eq!(call.phrases(Track::Me).len(), 2);

    // A full disk stops both.
    call.disk
        .free
        .store(0, std::sync::atomic::Ordering::Relaxed);
    for _ in 0..11 {
        call.play(&quiet, &quiet);
    }
    for side in [&call.sides.me, &call.sides.them] {
        let state = side.state();
        let full = matches!(state, State::NotHearing { reason, .. } if reason == Reason::DiskFull);
        assert!(full, "{state:?}");
    }
}

/// Both sides are in the middle of a phrase when the program dies.
#[test]
fn a_crash_leaves_both_sides_and_says_whose_they_are() {
    let mut call = TestCall::new([RATE as u32; 2]);
    call.both(Listener::start);
    let mut dice = Dice(3);
    let quiet = noise(&mut dice, ROOM, 3.0);
    let voice = noise(&mut dice, VOICE, 5.0);
    call.play(&quiet, &quiet);
    call.play(&voice, &voice);
    let TestCall {
        folder,
        id,
        clock,
        sides,
        ..
    } = call;
    // Nothing gets to finish.
    std::mem::forget(sides);

    let find = |known: &dyn Fn(Uuid) -> bool| {
        let (rules, mut scorer) = (Rules::default(), ByLoudness);
        recover_call(folder.path(), id, &*clock, &rules, &mut scorer, known).unwrap()
    };
    let found = find(&|_| false);
    let tracks: Vec<Track> = found.iter().map(|(track, _)| *track).collect();
    assert_eq!(tracks, Track::BOTH);
    for (_, phrase) in &found {
        assert_eq!(phrase.ended, EndedBy::Crash);
        assert!(phrase.end.since(phrase.start) > Duration::from_secs(5));
    }
    assert_eq!(find(&|id| found.iter().any(|(_, own)| own.id == id)), []);
}

/// A made-up device with a clock of its own.
struct Device {
    /// Samples it really makes in a second.
    real_rate: f64,
    made: u64,
    /// Sound that was made and not delivered yet.
    held: Vec<f32>,
}

impl Device {
    fn new(rate: u32, fast: f64) -> Self {
        Self {
            real_rate: f64::from(rate) * (1.0 + fast),
            made: 0,
            held: Vec::new(),
        }
    }

    /// Goes on up to `now`, in seconds since the start.
    fn make(&mut self, now: f64, mut sound: impl FnMut(f64) -> f32) {
        while self.made as f64 / self.real_rate < now {
            self.held.push(sound(self.made as f64 / self.real_rate));
            self.made += 1;
        }
    }
}

/// Three hours. Both sides hear the same knock now and then, so the times of
/// the two recordings can be compared, and with the truth.
#[test]
fn the_sides_of_a_long_call_stay_together() {
    const HOURS: f64 = 3.0;
    const EVERY: f64 = 60.0;
    // Real devices are off by 0.01 percent or less. These two run apart by
    // 0.1 percent: 10.8 seconds in the end.
    let mut me = Device::new(RATE as u32, 0.0005);
    let mut them = Device::new(48_000, -0.0005);
    let mut call = TestCall::new([RATE as u32, 48_000]);
    call.both(Listener::start);
    let (mic, app) = (
        call.sink(Track::Me).unwrap(),
        call.sink(Track::Them).unwrap(),
    );
    let begin = call.clock.now();
    let mut filler = Filler::new(48_000, begin.steady);
    let (mut dice, mut sounds) = (Dice(7), [Dice(8), Dice(9)]);
    // A knock of two seconds in the middle of each minute.
    let knocks = |at: f64| (at % EVERY - EVERY / 2.0).abs() < 1.0;
    let ticks = (HOURS * 3600.0 * 100.0) as u64;
    for tick in 1..=ticks {
        call.clock.forward(Duration::from_millis(10));
        let now = tick as f64 / 100.0;
        me.make(now, |at| {
            sounds[0].sample() * if knocks(at) { VOICE } else { ROOM }
        });
        them.make(now, |at| {
            sounds[1].sample() * if knocks(at) { VOICE } else { 0.0 }
        });
        // Sound comes late as often as not, by up to some 40 ms.
        if dice.below(2) == 0 || me.held.len() > RATE / 25 {
            mic.sound(std::mem::take(&mut me.held), Duration::ZERO);
        }
        if dice.below(2) == 0 || them.held.len() > 48_000 / 25 {
            // Windows delivers nothing while nothing plays.
            let sound = std::mem::take(&mut them.held);
            let steady = call.clock.now().steady;
            if sound.iter().all(|sample| *sample == 0.0) {
                if let Some((silence, ago)) = filler.quiet(steady) {
                    app.sound(vec![0.0; silence], ago);
                }
            } else {
                let mut samples = vec![0.0; filler.sound(sound.len(), steady)];
                samples.extend(sound);
                app.sound(samples, Duration::ZERO);
            }
        }
        if tick % 10 == 0 {
            call.both(Listener::step);
        }
    }
    call.both(|side| side.stop(Reason::Off));

    let (mine, theirs) = (call.phrases(Track::Me), call.phrases(Track::Them));
    let count = (HOURS * 3600.0 / EVERY) as usize;
    assert_eq!((mine.len(), theirs.len()), (count, count));
    let mut worst = [0_i64; 3];
    for (at, (me, them)) in mine.iter().zip(&theirs).enumerate() {
        let truth = begin.time.0 + ((at as f64 + 0.5) * EVERY * 1e6 - 1e6) as i64;
        let me = call.begins(Track::Me, me).0;
        let them = call.begins(Track::Them, them).0;
        for (worst, off) in worst.iter_mut().zip([me - truth, them - truth, me - them]) {
            *worst = off.abs().max(*worst);
        }
    }
    let ms = worst.map(|micros| micros as f64 / 1000.0);
    println!(
        "Me is off by {} ms at most, Them by {} ms, the two by {} ms",
        ms[0], ms[1], ms[2]
    );
    assert!(ms.iter().all(|off| *off < 50.0), "{ms:?}");
    for track in Track::BOTH {
        assert_eq!(call.gaps(track), [], "{track}");
    }
}

/// A microphone whose driver takes its time to close, the first time.
struct SlowToClose {
    input: common::TestInput,
    closing: mpsc::Sender<()>,
    let_go: Option<mpsc::Receiver<()>>,
}

struct Closes {
    _stream: Box<dyn Send>,
    closing: mpsc::Sender<()>,
    let_go: Option<mpsc::Receiver<()>>,
}

impl Input for SlowToClose {
    fn open(&mut self, sink: Sink) -> Result<OpenInput, InputError> {
        let OpenInput { rate, stream } = self.input.open(sink)?;
        let stream = Box::new(Closes {
            _stream: stream,
            closing: self.closing.clone(),
            let_go: self.let_go.take(),
        });
        Ok(OpenInput { rate, stream })
    }
}

impl Drop for Closes {
    fn drop(&mut self) {
        if let Some(let_go) = self.let_go.take() {
            self.closing.send(()).unwrap();
            let _ = let_go.recv();
        }
    }
}

/// Another microphone became the default one, and while the old one closes
/// the user presses Stop: the new one must not stay open.
#[test]
fn a_stop_is_not_undone_by_opening_a_side_again() {
    let folder = tempfile::tempdir().unwrap();
    let rooms = [RATE as u32; 2].map(room);
    let clock = Arc::new(SystemClock::default());
    let now = clock.now().time;
    let input = |room: &Arc<Mutex<Room>>| common::TestInput(Arc::clone(room), TestClock::new(0));
    let ((closing, closes), (go, let_go)) = (mpsc::channel(), mpsc::channel());
    let slow = SlowToClose {
        input: input(&rooms[0]),
        closing,
        let_go: Some(let_go),
    };
    let sides = Sides::new(
        Agreed::everyone(now),
        folder.path(),
        Uuid::new_v4(),
        [side(slow), side(App(input(&rooms[1])))],
        &Rules::default(),
        &(Arc::new(RealDisk::new(|| None)) as Arc<dyn Disk>),
        &(clock as Arc<dyn Clock>),
    );
    let call = Call::spawn(sides, |_, _| {}).unwrap();
    assert_eq!(call.start(), Ok(()));
    thread::scope(|threads| {
        let again = threads.spawn(|| call.reopen(Track::Me));
        closes.recv().unwrap();
        let stop = threads.spawn(|| call.stop(Reason::Off));
        // The stop is on its way by then.
        sleep(Duration::from_millis(200));
        go.send(()).unwrap();
        assert_eq!(again.join().unwrap(), Ok(()));
        assert_eq!(stop.join().unwrap(), Ok(()));
    });
    for room in &rooms {
        assert!(room.lock().unwrap().open.is_none(), "it is still open");
    }
}

/// The real threads and the real clock.
#[test]
fn a_call_runs_on_threads_until_it_is_stopped() {
    let folder = tempfile::tempdir().unwrap();
    let id = Uuid::new_v4();
    let rooms = [RATE as u32; 2].map(room);
    let clock = Arc::new(SystemClock::default());
    let now = clock.now().time;
    let input = |room: &Arc<Mutex<Room>>| common::TestInput(Arc::clone(room), TestClock::new(0));
    let sides = Sides::new(
        Agreed::everyone(now),
        folder.path(),
        id,
        [side(input(&rooms[0])), side(App(input(&rooms[1])))],
        &Rules::default(),
        &(Arc::new(RealDisk::new(|| None)) as Arc<dyn Disk>),
        &(clock as Arc<dyn Clock>),
    );
    let events = Arc::new(Mutex::new(Vec::new()));
    let told = Arc::clone(&events);
    let call = Call::spawn(sides, move |track, event| {
        told.lock().unwrap().push((track, event));
    })
    .unwrap();
    let is_open = || {
        rooms
            .each_ref()
            .map(|room| room.lock().unwrap().open.is_some())
    };
    let phrases = |of| {
        let events = events.lock().unwrap();
        let own = |event: &&(Track, Event)| event.0 == of && matches!(event.1, Event::Phrase(_));
        events.iter().filter(own).count()
    };
    let mut dice = Dice(1);
    let mut speak = |on: usize| {
        let sink = rooms[on].lock().unwrap().open.clone().unwrap();
        for tenth in noise(&mut dice, VOICE, 1.0).chunks(RATE / 10) {
            sleep(Duration::from_millis(100));
            sink.sound(tenth.to_vec(), Duration::ZERO);
        }
    };

    // Not started: opening one side again opens nothing.
    assert_eq!(call.reopen(Track::Me), Ok(()));
    assert_eq!(is_open(), [false, false]);
    assert_eq!(call.start(), Ok(()));
    assert_eq!(is_open(), [true, true]);
    speak(Track::Them as usize);
    // Another microphone: what the others say goes on.
    assert_eq!(call.reopen(Track::Me), Ok(()));
    speak(Track::Me as usize);
    assert_eq!((call.check(), is_open()), (Ok(()), [true, true]));
    // Stopped when the call returns, with the phrases already told.
    assert_eq!(call.stop(Reason::Away), Ok(()));
    assert_eq!(is_open(), [false, false]);
    assert_eq!((phrases(Track::Me), phrases(Track::Them)), (1, 1));
    assert_eq!(call.start(), Ok(()));
    speak(Track::Me as usize);
    drop(call);
    assert_eq!(is_open(), [false, false]);
    assert_eq!((phrases(Track::Me), phrases(Track::Them)), (2, 1));
}
