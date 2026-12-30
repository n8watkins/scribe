//! A program that is killed while someone speaks, for real: the test starts
//! itself a second time, lets that listen, and kills it.

mod common;

use std::{
    env,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    time::Duration,
};

use common::{clip, detector, likeness, TestClock, TestInput, EVENING, RATE};
use scribe_ambient_audio::{
    read_phrase, recover, Clock, Disk, EndedBy, For, Listener, Phrase, RealDisk, Rules,
};

const FOLDER: &str = "SCRIBE_AMBIENT_CRASH_TEST";

/// Not a test of its own: what the killed program does. It plays a clip to
/// its listener, tells how many samples it has worked on, and goes on.
#[test]
fn the_program_that_gets_killed() {
    let Some(folder) = env::var_os(FOLDER) else {
        return;
    };
    let clock = TestClock::new(0);
    let room = Arc::new(Mutex::new(common::Room {
        rate: RATE as u32,
        ..common::Room::default()
    }));
    let mut listener = Listener::new(
        &PathBuf::from(folder),
        Rules::default(),
        Box::new(detector()),
        Box::new(TestInput(Arc::clone(&room), Arc::clone(&clock))),
        Arc::new(RealDisk::new(|| None)) as Arc<dyn Disk>,
        Arc::clone(&clock) as Arc<dyn Clock>,
        None,
    );
    listener.start();
    let sink = room.lock().unwrap().open.clone().unwrap();
    let mut worked_on = 0;
    let speech = clip("gettysburg-60s.wav");
    for tenth in speech.chunks(RATE / 10) {
        clock.forward(Duration::from_millis(100));
        sink.sound(tenth.to_vec(), Duration::ZERO);
        listener.step();
        worked_on += tenth.len();
        println!("\nworked on {worked_on}");
        std::io::stdout().flush().unwrap();
        // Time to be killed at the right moment.
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_secs(60));
}

/// Kills the program once it has worked on this much sound. Returns how much
/// it had said it worked on.
fn kill_after(folder: &Path, samples: usize) -> usize {
    let mut child = Command::new(env::current_exe().unwrap())
        .args(["the_program_that_gets_killed", "--exact", "--nocapture"])
        .env(FOLDER, folder)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut worked_on = 0;
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    while worked_on < samples {
        let line = lines.next().expect("it ended by itself").unwrap();
        if let Some(count) = line.strip_prefix("worked on ") {
            worked_on = count.parse().unwrap();
        }
    }
    child.kill().unwrap();
    child.wait().unwrap();
    worked_on
}

fn recovered(folder: &Path, known: &[Phrase]) -> Vec<Phrase> {
    let known = |id| known.iter().any(|phrase| phrase.id == id);
    let clock = TestClock::new(0);
    recover(folder, &*clock, &Rules::default(), &mut detector(), &known).unwrap()
}

#[test]
fn a_killed_program_loses_a_second_at_most() {
    let speech = clip("gettysburg-60s.wav");
    // In the first phrase, just past a cut, and late.
    for after in [3 * RATE, 9 * RATE, 24 * RATE, 41 * RATE, 55 * RATE] {
        let folder = tempfile::tempdir().unwrap();
        let worked_on = kill_after(folder.path(), after);
        let phrases = recovered(folder.path(), &[]);
        assert!(!phrases.is_empty());
        let mut end = 0;
        for phrase in &phrases {
            let start = (phrase.start.0 - EVENING.0) as usize * 2 / 125;
            assert!(start >= end, "{phrases:?}");
            assert_eq!(phrase.ended, EndedBy::Crash);
            assert!(phrase.worth_text && phrase.peak > 0.9);
            let path = folder.path().join(&phrase.path);
            let sound = read_phrase(&path, For::Text).unwrap();
            assert!(sound.finished);
            let samples = sound.samples;
            assert_eq!(phrase.start.plus_samples(samples.len() as u64), phrase.end);
            end = start + samples.len();
            let alike = likeness(&samples, &speech[start..end]);
            assert!(alike > 0.9, "{alike}");
        }
        // It may have worked on a little more before it was gone.
        let lost = worked_on as f64 / RATE as f64 - end as f64 / RATE as f64;
        println!("killed after {worked_on} samples: {lost:.3} s lost");
        assert!(lost < 1.0, "{lost} s lost");
        // Found once: now they are known, and nothing changes any more.
        assert_eq!(recovered(folder.path(), &phrases), []);
        assert_eq!(recovered(folder.path(), &[]), phrases);
    }
}
