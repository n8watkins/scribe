//! What the tests share: the repo's clips, a clock they move themselves, a
//! made-up microphone and a disk that can fill up.
#![allow(dead_code)]

use std::{
    io::{self, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, MutexGuard,
    },
    time::Duration,
};

use scribe_ambient_audio::{
    read_phrase, Clock, Detector, Disk, DiskFile, Event, For, Gap, Input, InputError, Listener,
    Now, OpenInput, Phrase, RealDisk, Reason, Rules, Scorer, Sink, Time, WINDOW,
};

pub const RATE: usize = 16_000;

pub fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The model file Scribe ships.
pub fn detector() -> Detector {
    let model = "app/src-tauri/resources/models/ggml-silero-v5.1.2.bin";
    Detector::from_file(&repo().join(model)).unwrap()
}

/// Every clip of the repo with its file name: one of 11 s, one of 60 s, ten
/// words and four noises of 1 s.
pub fn clips() -> Vec<(String, Vec<f32>)> {
    let fixtures = repo().join("app/src-tauri/tests/fixtures");
    let mut paths = vec![
        fixtures.join("jfk.wav"),
        repo().join("android/app/src/main/assets/clips/gettysburg-60s.wav"),
    ];
    for entry in std::fs::read_dir(fixtures.join("voice")).unwrap() {
        paths.push(entry.unwrap().path());
    }
    paths.retain(|path| path.extension().is_some_and(|e| e == "wav"));
    paths.sort();
    let named = |path: PathBuf| {
        (
            path.file_name().unwrap().to_str().unwrap().into(),
            wav(&path),
        )
    };
    paths.into_iter().map(named).collect()
}

pub fn clip(name: &str) -> Vec<f32> {
    let clip = clips().into_iter().find(|(own, _)| own == name);
    clip.unwrap_or_else(|| panic!("no clip {name}")).1
}

/// 16 kHz, one channel.
pub fn wav(path: &Path) -> Vec<f32> {
    let mut wav = hound::WavReader::open(path).unwrap();
    assert_eq!((wav.spec().sample_rate, wav.spec().channels), (16_000, 1));
    wav.samples::<i16>()
        .map(|sample| f32::from(sample.unwrap()) / 32_768.0)
        .collect()
}

/// Numbers that look random and are the same in every run.
pub struct Dice(pub u64);

impl Dice {
    pub fn roll(&mut self) -> u64 {
        // SplitMix64.
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    pub fn below(&mut self, limit: usize) -> usize {
        (self.roll() % limit as u64) as usize
    }

    /// Between -1 and 1.
    pub fn sample(&mut self) -> f32 {
        (self.roll() >> 40) as f32 / (1_u32 << 23) as f32 - 1.0
    }
}

/// How loud made-up sound is, and so what [`ByLoudness`] makes of it.
pub const VOICE: f32 = 0.3;
pub const FAINT: f32 = 0.05;
pub const ROOM: f32 = 0.002;

/// Noise of one loudness.
pub fn noise(dice: &mut Dice, level: f32, seconds: f64) -> Vec<f32> {
    (0..(seconds * RATE as f64).round() as usize)
        .map(|_| dice.sample() * level)
        .collect()
}

/// A detector that goes by loudness alone, so that a test can write its
/// speech itself: [`VOICE`] scores 0.9, [`FAINT`] 0.4, [`ROOM`] 0.05.
pub struct ByLoudness;

impl Scorer for ByLoudness {
    fn score(&mut self, window: &[f32; WINDOW]) -> f32 {
        let power: f32 = window.iter().map(|s| s * s).sum::<f32>() / WINDOW as f32;
        match power.sqrt() {
            level if level > VOICE / 4.0 => 0.9,
            level if level > FAINT / 4.0 => 0.4,
            _ => 0.05,
        }
    }

    fn reset(&mut self) {}
}

/// 2026-12-28, 21:59:00 UTC.
pub const EVENING: Time = Time(1_798_495_140_000_000);

/// A clock that moves only when told.
pub struct TestClock(Mutex<Now>, i32);

impl TestClock {
    pub fn new(utc_offset: i32) -> Arc<Self> {
        let now = Now {
            time: EVENING,
            steady: Duration::from_secs(1_000),
        };
        Arc::new(Self(Mutex::new(now), utc_offset))
    }

    pub fn forward(&self, by: Duration) {
        let mut now = self.0.lock().unwrap();
        now.time = now.time.plus(by);
        now.steady += by;
    }

    /// Someone sets the time of day.
    pub fn set(&self, by_seconds: i64) {
        self.0.lock().unwrap().time.0 += by_seconds * 1_000_000;
    }
}

impl Clock for TestClock {
    fn now(&self) -> Now {
        *self.0.lock().unwrap()
    }

    fn local_offset(&self, _: Time) -> i32 {
        self.1
    }
}

/// A made-up microphone, seen from the room it stands in.
#[derive(Default)]
pub struct Room {
    pub unplugged: bool,
    pub muted: Option<bool>,
    /// Where its sound goes; `None` while it is closed.
    pub open: Option<Sink>,
    /// When someone tried to open it.
    pub tries: Vec<Duration>,
    pub rate: u32,
}

pub struct TestInput(pub Arc<Mutex<Room>>, pub Arc<TestClock>);

struct Closer(Arc<Mutex<Room>>);

impl Drop for Closer {
    fn drop(&mut self) {
        self.0.lock().unwrap().open = None;
    }
}

impl Input for TestInput {
    fn open(&mut self, sink: Sink) -> Result<OpenInput, InputError> {
        let mut room = self.0.lock().unwrap();
        room.tries.push(self.1.now().steady);
        if room.unplugged {
            return Err(InputError("unplugged".into()));
        }
        assert!(room.open.is_none(), "opened twice");
        room.open = Some(sink);
        Ok(OpenInput {
            rate: room.rate,
            stream: Box::new(Closer(Arc::clone(&self.0))),
        })
    }

    fn muted(&self) -> Option<bool> {
        self.0.lock().unwrap().muted
    }
}

/// A real folder on a disk with only so much room.
pub struct SmallDisk {
    real: RealDisk,
    /// Bytes that still fit.
    pub room: Arc<AtomicU64>,
    /// What it says is free, for the plan's warnings.
    pub free: Arc<AtomicU64>,
}

impl SmallDisk {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            real: RealDisk::new(|| None),
            room: Arc::new(AtomicU64::new(u64::MAX)),
            free: Arc::new(AtomicU64::new(u64::MAX)),
        })
    }
}

struct SmallFile {
    file: Box<dyn DiskFile>,
    size: u64,
    room: Arc<AtomicU64>,
}

impl Write for SmallFile {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let at = self.file.stream_position()?;
        let grows = (at + bytes.len() as u64).saturating_sub(self.size);
        let room = self.room.load(Ordering::Relaxed);
        // Like a real one: what still fits is written.
        let fits = bytes.len() as u64 - grows.saturating_sub(room);
        if fits == 0 && !bytes.is_empty() {
            return Err(io::ErrorKind::StorageFull.into());
        }
        let written = self.file.write(&bytes[..fits as usize])?;
        let size = self.size.max(at + written as u64);
        if room != u64::MAX {
            self.room.fetch_sub(size - self.size, Ordering::Relaxed);
        }
        self.size = size;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

impl Seek for SmallFile {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.file.seek(to)
    }
}

impl DiskFile for SmallFile {
    fn set_len(&mut self, size: u64) -> io::Result<()> {
        self.size = size;
        self.file.set_len(size)
    }

    fn sync(&mut self) -> io::Result<()> {
        self.file.sync()
    }
}

impl Disk for SmallDisk {
    fn create(&self, path: &Path) -> io::Result<Box<dyn DiskFile>> {
        Ok(Box::new(SmallFile {
            file: self.real.create(path)?,
            size: 0,
            room: Arc::clone(&self.room),
        }))
    }

    fn remove(&self, path: &Path) -> io::Result<()> {
        self.real.remove(path)
    }

    fn free(&self) -> Option<u64> {
        Some(self.free.load(Ordering::Relaxed))
    }
}

/// A listener in a made-up room.
pub struct World {
    pub folder: tempfile::TempDir,
    pub clock: Arc<TestClock>,
    pub room: Arc<Mutex<Room>>,
    pub disk: Arc<SmallDisk>,
    pub listener: Listener,
    pub events: Vec<Event>,
}

impl World {
    pub fn new() -> Self {
        Self::with(Box::new(ByLoudness), RATE as u32, None)
    }

    pub fn with(scorer: Box<dyn Scorer>, rate: u32, heard_until: Option<Time>) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let clock = TestClock::new(-6 * 3600);
        let room = Arc::new(Mutex::new(Room {
            rate,
            ..Room::default()
        }));
        let disk = SmallDisk::new();
        let listener = Listener::new(
            folder.path(),
            Rules::default(),
            scorer,
            Box::new(TestInput(Arc::clone(&room), Arc::clone(&clock))),
            Arc::clone(&disk) as Arc<dyn Disk>,
            Arc::clone(&clock) as Arc<dyn Clock>,
            heard_until,
        );
        Self {
            folder,
            clock,
            room,
            disk,
            listener,
            events: Vec::new(),
        }
    }

    pub fn room(&self) -> MutexGuard<'_, Room> {
        self.room.lock().unwrap()
    }

    pub fn now(&self) -> Time {
        self.clock.now().time
    }

    /// Sound is made in the room for as long as it lasts, and the listener
    /// works on it ten times a second.
    pub fn play(&mut self, sound: &[f32]) {
        let rate = self.room().rate as usize;
        for tenth in sound.chunks(rate / 10) {
            for piece in tenth.chunks(rate / 100) {
                let length = Duration::from_secs_f64(piece.len() as f64 / rate as f64);
                self.clock.forward(length);
                let open = self.room().open.clone();
                if let Some(sink) = open {
                    sink.sound(piece.to_vec(), Duration::ZERO);
                }
            }
            self.listener.step();
            self.collect();
        }
    }

    /// Time goes by while the microphone delivers nothing at all.
    pub fn wait(&mut self, seconds: f64) {
        for _ in 0..(seconds * 10.0).round() as usize {
            self.clock.forward(Duration::from_millis(100));
            self.listener.step();
            self.collect();
        }
    }

    pub fn unplug(&mut self) {
        let mut room = self.room();
        room.unplugged = true;
        let open = room.open.clone();
        drop(room);
        if let Some(sink) = open {
            sink.failed(InputError("the device is gone".into()));
        }
    }

    pub fn collect(&mut self) {
        self.events.extend(self.listener.events());
    }

    pub fn start(&mut self) {
        self.listener.start();
        self.collect();
    }

    pub fn stop(&mut self, reason: Reason) {
        self.listener.stop(reason);
        self.collect();
    }

    pub fn phrases(&self) -> Vec<Phrase> {
        let phrases = self.events.iter().filter_map(|event| match event {
            Event::Phrase(phrase) => Some(phrase.clone()),
            _ => None,
        });
        phrases.collect()
    }

    pub fn gaps(&self) -> Vec<Gap> {
        let gaps = self.events.iter().filter_map(|event| match event {
            Event::Gap(gap) => Some(*gap),
            _ => None,
        });
        gaps.collect()
    }

    /// The sound of a phrase, after checking that its file agrees with it.
    pub fn sound(&self, phrase: &Phrase) -> Vec<f32> {
        let path = self.folder.path().join(&phrase.path);
        assert_eq!(std::fs::metadata(&path).unwrap().len(), phrase.size);
        let sound = read_phrase(&path, For::Text).unwrap();
        assert!(sound.finished);
        assert_eq!(sound.start, Some(phrase.start));
        let end = phrase.start.plus_samples(sound.samples.len() as u64);
        assert_eq!(end, phrase.end);
        sound.samples
    }

    /// Phrases and closed gaps never overlap, and are in order.
    pub fn check_order(&self) {
        let mut spans: Vec<(Time, Time)> = self.gaps().iter().map(|g| (g.start, g.end)).collect();
        spans.extend(self.phrases().iter().map(|p| (p.start, p.end)));
        spans.sort();
        for pair in spans.windows(2) {
            assert!(
                pair[0].1 <= pair[1].0,
                "{} to {} runs into {}",
                pair[0].0,
                pair[0].1,
                pair[1].0
            );
        }
    }
}

/// How much alike two sounds are, 1 for the same: Opus keeps the shape of
/// speech, so a sound that is shifted or another one is far from 1.
pub fn likeness(a: &[f32], b: &[f32]) -> f64 {
    assert_eq!(a.len(), b.len());
    let sum = |x: &[f32], y: &[f32]| -> f64 {
        x.iter()
            .zip(y)
            .map(|(x, y)| f64::from(*x) * f64::from(*y))
            .sum()
    };
    sum(a, b) / (sum(a, a) * sum(b, b)).sqrt().max(1e-12)
}
