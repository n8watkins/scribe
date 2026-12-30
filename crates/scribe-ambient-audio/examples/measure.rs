//! Measures what listening costs: processor time and memory for an hour of
//! sound, and the size of an hour of speech. Uses the repo's clips and
//! made-up room noise, never a microphone. Linux only, for its numbers.
//!
//! `cargo run --release -p scribe-ambient-audio --example measure -- <speech percent> <hours>`

use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use scribe_ambient_audio::{
    Clock, Detector, Disk, Event, Input, InputError, Listener, Now, OpenInput, RealDisk, Reason,
    Rules, Sink, Time,
};

struct Moved(Mutex<Now>);

impl Clock for Moved {
    fn now(&self) -> Now {
        *self.0.lock().unwrap()
    }
    fn local_offset(&self, _: Time) -> i32 {
        0
    }
}

struct Played(Arc<Mutex<Option<Sink>>>);

impl Input for Played {
    fn open(&mut self, sink: Sink) -> Result<OpenInput, InputError> {
        *self.0.lock().unwrap() = Some(sink);
        Ok(OpenInput {
            rate: 48_000,
            stream: Box::new(()),
        })
    }
}

/// A clip at the rate of most microphones. Straight lines between the
/// samples do for a measurement.
fn at_48k(path: &Path) -> Vec<f32> {
    let mut wav = hound::WavReader::open(path).unwrap();
    let samples: Vec<f32> = wav
        .samples::<i16>()
        .map(|sample| f32::from(sample.unwrap()) / 32_768.0)
        .collect();
    let pairs = samples.windows(2);
    pairs
        .flat_map(|p| [p[0], p[0] + (p[1] - p[0]) / 3.0, p[0] + (p[1] - p[0]) / 1.5])
        .collect()
}

/// Processor time of this process, user and system, and its memory now and at
/// most, in KB.
fn used() -> (f64, String, String) {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let fields: Vec<&str> = stat
        .rsplit(')')
        .next()
        .unwrap()
        .split_whitespace()
        .collect();
    let ticks = |at: usize| fields.get(at).and_then(|f| f.parse::<f64>().ok());
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = |name: &str| {
        let line = status.lines().find(|line| line.starts_with(name));
        line.unwrap_or("not known").replace('\t', " ")
    };
    let time = (ticks(11).unwrap_or(0.0) + ticks(12).unwrap_or(0.0)) / 100.0;
    (time, line("VmRSS"), line("VmHWM"))
}

fn main() {
    let mut arguments = std::env::args().skip(1).map(|a| a.parse::<f64>().unwrap());
    let speech_part = arguments.next().unwrap_or(25.0) / 100.0;
    let hours = arguments.next().unwrap_or(1.0);
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let clip = at_48k(&repo.join("android/app/src/main/assets/clips/gettysburg-60s.wav"));
    let mut seed = 1_u32;
    let quiet: Vec<f32> = (0..48_000 * 60)
        .map(|_| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 16) as f32 / 65_536.0 * 0.004 - 0.002
        })
        .collect();

    let folder = tempfile::tempdir().unwrap();
    let clock = Arc::new(Moved(Mutex::new(Now {
        time: Time(1_798_495_140_000_000),
        steady: Duration::from_secs(1),
    })));
    let sink = Arc::new(Mutex::new(None));
    let model = repo.join("app/src-tauri/resources/models/ggml-silero-v5.1.2.bin");
    let before = used();
    let mut listener = Listener::new(
        folder.path(),
        Rules::default(),
        Box::new(Detector::from_file(&model).unwrap()),
        Box::new(Played(Arc::clone(&sink))),
        Arc::new(RealDisk::new(|| None)) as Arc<dyn Disk>,
        Arc::clone(&clock) as Arc<dyn Clock>,
        None,
    );
    listener.start();
    let sink = sink.lock().unwrap().take().unwrap();
    let started = Instant::now();
    let (mut played, mut spoken) = (0.0, 0.0);
    let (mut phrases, mut sound, mut bytes) = (0, Duration::ZERO, 0);
    while played < hours * 3600.0 {
        let speaks = spoken < speech_part * (played + 1.0);
        let part = if speaks { &clip } else { &quiet };
        let length = part.len() as f64 / 48_000.0;
        spoken += if speaks { length } else { 0.0 };
        played += length;
        for tenth in part.chunks(4_800) {
            for piece in tenth.chunks(480) {
                let mut now = clock.0.lock().unwrap();
                let length = Duration::from_micros(piece.len() as u64 * 1_000 / 48);
                now.time = now.time.plus(length);
                now.steady += length;
                drop(now);
                sink.sound(piece.to_vec(), Duration::ZERO);
            }
            listener.step();
            for event in listener.events() {
                if let Event::Phrase(phrase) = event {
                    phrases += 1;
                    sound += phrase.end.since(phrase.start);
                    bytes += phrase.size;
                }
            }
        }
    }
    listener.stop(Reason::Off);
    let after = used();
    let processor = (after.0 - before.0) / (played / 3600.0);
    println!(
        "{:.2} hours, {:.0}% speech",
        played / 3600.0,
        spoken / played * 100.0
    );
    println!(
        "processor: {processor:.1} s per hour of sound, {:.2}% of one core",
        processor / 36.0
    );
    println!("real time: {:.1} s", started.elapsed().as_secs_f64());
    println!(
        "memory: before {}, after {}, most {}",
        before.1, after.1, after.2
    );
    println!(
        "{phrases} phrases, {:.1} minutes of sound, {:.2} MB",
        sound.as_secs_f64() / 60.0,
        bytes as f64 / 1e6
    );
    if phrases > 0 {
        println!(
            "size: {:.2} MB per hour of saved sound",
            bytes as f64 / 1e6 / (sound.as_secs_f64() / 3600.0)
        );
    }
}
