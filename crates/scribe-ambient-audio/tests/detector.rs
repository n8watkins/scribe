//! The detector in this crate against the one Scribe ships.
//!
//! `data/shipped-detector.txt` holds what whisper.cpp v1.9.1 says about the
//! repo's clips: its score for every window, and the segments its tool
//! prints with Scribe's setting. To make it again: build that version, print
//! `whisper_vad_probs` with six digits for each clip, and run
//! `whisper-vad-speech-segments --vad-min-speech-duration-ms 60`.

mod common;

use std::collections::HashMap;

use common::{clip, clips, detector, noise, Dice, RATE, ROOM};
use scribe_ambient_audio::{Rules, Scorer, WINDOW};

/// The lines of one kind, by clip.
fn shipped(kind: &str) -> HashMap<String, Vec<String>> {
    include_str!("data/shipped-detector.txt")
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| line.split_whitespace().map(String::from))
        .filter_map(|mut words| {
            (words.next()? == kind).then(|| (words.next().unwrap(), words.collect()))
        })
        .collect()
}

#[test]
fn the_scores_are_those_of_the_shipped_detector() {
    let shipped = shipped("scores");
    let mut detector = detector();
    let (mut largest, mut windows) = (0.0_f32, 0);
    for (name, sound) in clips() {
        let scores = detector.score_clip(&sound);
        let expected: Vec<f32> = shipped[&name].iter().map(|s| s.parse().unwrap()).collect();
        assert_eq!(scores.len(), expected.len(), "{name}");
        for (at, (score, expected)) in scores.iter().zip(&expected).enumerate() {
            let difference = (score - expected).abs();
            largest = largest.max(difference);
            assert!(
                difference < 0.01,
                "{name}, window {at}: {score}, not {expected}"
            );
            // The decisions this crate makes with it.
            let rules = Rules::default();
            for limit in [rules.start, rules.text] {
                assert_eq!(*score >= limit, *expected >= limit, "{name}, window {at}");
            }
        }
        windows += scores.len();
    }
    assert_eq!(shipped.len(), 16);
    println!("the largest difference in {windows} windows is {largest}");
}

/// What `whisper-vad-speech-segments` makes of the scores
/// (`whisper_vad_segments_from_probs`), with Scribe's setting.
fn segments(scores: &[f32]) -> Vec<String> {
    const SPEECH: usize = RATE * 60 / 1000;
    const SILENCE: usize = RATE / 10;
    const PAD: usize = RATE * 30 / 1000;
    let length = scores.len() * WINDOW;
    let mut found: Vec<(usize, usize)> = Vec::new();
    let (mut start, mut quiet) = (None, None);
    for (at, score) in scores.iter().enumerate() {
        let at = at * WINDOW;
        if *score >= 0.5 {
            quiet = None;
            start.get_or_insert(at);
        } else if let Some(from) = start.filter(|_| *score < 0.35) {
            let end = *quiet.get_or_insert(at);
            if at - end >= SILENCE {
                if end - from > SPEECH {
                    found.push((from, end));
                }
                (start, quiet) = (None, None);
            }
        }
    }
    found.extend(start.filter(|s| length - s > SPEECH).map(|s| (s, length)));
    found.dedup_by(|next, last| {
        let close = next.0 - last.1 < RATE / 5;
        if close {
            last.1 = next.1;
        }
        close
    });
    let in_hundredths = |samples: usize| (samples as f64 / RATE as f64 * 100.0).round();
    found
        .iter()
        .map(|(start, end)| {
            let (start, end) = (start.saturating_sub(PAD), (end + PAD).min(length));
            format!("{}-{}", in_hundredths(start), in_hundredths(end))
        })
        .collect()
}

#[test]
fn the_speech_it_finds_is_what_the_shipped_tool_prints() {
    let shipped = shipped("segments");
    let mut detector = detector();
    for (name, sound) in clips() {
        let found = segments(&detector.score_clip(&sound));
        assert_eq!(found, shipped[&name], "{name}");
    }
}

/// The shipped detector starts afresh for every recording, and this one goes
/// on for as long as the microphone is open.
#[test]
fn hours_of_a_quiet_room_do_not_dull_it() {
    let mut detector = detector();
    let speech = clip("jfk.wav");
    let fresh = detector.score_clip(&speech);
    let mut dice = Dice(1);
    detector.reset();
    // Two hours: room noise, and digital silence.
    for level in [ROOM, 0.0] {
        for _ in 0..60 {
            let minute = noise(&mut dice, level, 60.0);
            for window in minute.as_chunks::<WINDOW>().0 {
                assert!(detector.score(window) < 0.3);
            }
        }
    }
    let scores = speech.as_chunks::<WINDOW>().0.iter();
    let voices: Vec<bool> = scores.map(|w| detector.score(w) >= 0.5).collect();
    let agree = voices
        .iter()
        .zip(&fresh)
        .filter(|(v, f)| **v == (**f >= 0.5));
    let agree = agree.count() as f64 / voices.len() as f64;
    assert!(
        agree > 0.97,
        "only {agree} of the windows are decided alike"
    );
}
