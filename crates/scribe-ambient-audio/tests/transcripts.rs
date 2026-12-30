//! Does Opus make transcripts worse? Puts the repo's spoken clips through a
//! listener, then lets Scribe's own speech engine read each phrase twice:
//! from its Opus file, and from the same samples of the original clip.
//!
//! Needs the engine and its model, so it runs only when asked
//! (.github/workflows/ambient-audio.yml):
//! `cargo test -p scribe-ambient-audio --test transcripts -- --ignored --nocapture`
//! with `SCRIBE_PARAKEET` and `SCRIBE_PARAKEET_MODEL` set to the two files.

mod common;

use std::{
    env,
    io::{BufRead, BufReader, Lines, Write},
    path::Path,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
};

use common::{clips, detector, noise, Dice, World, RATE, ROOM};

struct Engine {
    child: Child,
    requests: ChildStdin,
    answers: Lines<BufReader<ChildStdout>>,
}

impl Engine {
    fn start() -> Self {
        let file = |name| env::var_os(name).unwrap_or_else(|| panic!("{name} is not set"));
        let mut child = Command::new(file("SCRIBE_PARAKEET"))
            .arg("--model")
            .arg(file("SCRIBE_PARAKEET_MODEL"))
            .args(["--threads", "4", "--no-gpu"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let requests = child.stdin.take().unwrap();
        let mut answers = BufReader::new(child.stdout.take().unwrap()).lines();
        let ready = answers.next().unwrap().unwrap();
        assert!(ready.contains("\"ready\":true"), "{ready}");
        Self {
            child,
            requests,
            answers,
        }
    }

    fn read(&mut self, wav: &Path) -> String {
        // Paths of a temporary folder: only the backslash needs care.
        let path = wav.to_str().unwrap().replace('\\', "\\\\");
        writeln!(self.requests, "{{\"wav\":\"{path}\"}}").unwrap();
        let answer = self.answers.next().unwrap().unwrap();
        assert!(answer.contains("\"ok\":true"), "{answer}");
        text_of(&answer)
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The `text` of an answer, without a JSON reader for one field.
fn text_of(answer: &str) -> String {
    let from = answer.find("\"text\":\"").unwrap() + "\"text\":\"".len();
    let mut text = String::new();
    let mut letters = answer[from..].chars();
    while let Some(letter) = letters.next() {
        match letter {
            '"' => break,
            '\\' => text.extend(letters.next()),
            _ => text.push(letter),
        }
    }
    text
}

fn words(text: &str) -> Vec<String> {
    let plain = |word: &str| {
        let letters = word.chars().filter(|c| c.is_alphanumeric());
        letters.collect::<String>().to_lowercase()
    };
    let words = text.split_whitespace().map(plain);
    words.filter(|word| !word.is_empty()).collect()
}

/// Words that have to change to turn one text into the other.
fn differences(a: &[String], b: &[String]) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, own) in a.iter().enumerate() {
        let mut before = row[0];
        row[0] = i + 1;
        for (j, other) in b.iter().enumerate() {
            let change = before + usize::from(own != other);
            before = row[j + 1];
            row[j + 1] = change.min(before + 1).min(row[j] + 1);
        }
    }
    row[b.len()]
}

fn save(samples: &[f32], to: &Path) {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: RATE as u32,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut wav = hound::WavWriter::create(to, spec).unwrap();
    for sample in samples {
        let sample = (sample * 32_768.0).round().clamp(-32_768.0, 32_767.0);
        wav.write_sample(sample as i16).unwrap();
    }
    wav.finalize().unwrap();
}

#[test]
fn differences_are_counted_in_words() {
    let count = |a, b| differences(&words(a), &words(b));
    assert_eq!(count("Ask not, what your", "ask not what YOUR"), 0);
    assert_eq!(count("one two three", "one too three four"), 2);
    assert_eq!(count("", "one two"), 2);
    let answer = r#"{"ok":true,"text":"A \"b\" c","words":[{"w":"A"}]}"#;
    assert_eq!(text_of(answer), "A \"b\" c");
}

#[test]
#[ignore = "needs the speech engine and its model"]
fn opus_reads_like_the_original() {
    let mut engine = Engine::start();
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("phrase.wav");
    let (mut all, mut changed) = (0, 0);
    for (name, clip) in clips() {
        if name.starts_with("noise") {
            continue;
        }
        let mut dice = Dice(1);
        let mut heard = noise(&mut dice, ROOM, 2.0);
        heard.extend(&clip);
        heard.extend(noise(&mut dice, ROOM, 3.0));
        let mut world = World::with(Box::new(detector()), RATE as u32, None);
        let began = world.now();
        world.start();
        world.play(&heard);
        for phrase in world.phrases() {
            let opus = world.sound(&phrase);
            let micros = phrase.start.since(began).as_micros() as usize;
            let first = (micros * 2 + 62) / 125;
            save(&heard[first..first + opus.len()], &file);
            let from_original = engine.read(&file);
            save(&opus, &file);
            let from_opus = engine.read(&file);
            let (a, b) = (words(&from_original), words(&from_opus));
            let differs = differences(&a, &b);
            println!("{name}: {} words, {differs} different", a.len());
            if differs > 0 {
                println!("  original: {from_original}\n  Opus:     {from_opus}");
            }
            all += a.len();
            changed += differs;
        }
    }
    println!("{changed} of {all} words differ");
    assert!(all > 100, "the engine read too little to tell");
    // Two in a hundred: more would be a reason to keep better sound.
    assert!(changed * 50 <= all, "{changed} of {all} words differ");
}
