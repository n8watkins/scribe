//! The plan's rules for cutting speech into phrases.

mod common;

use common::{clip, detector, noise, ByLoudness, Dice, FAINT, RATE, ROOM, VOICE};
use scribe_ambient_audio::{Cut, Cutter, Ended, Rules, Scorer, Why, WINDOW};

/// A phrase put together from what the cutter said, as the saver does it.
#[derive(Debug, Clone, PartialEq)]
struct Phrase {
    ended: Ended,
    sound: Vec<f32>,
}

#[derive(Default)]
struct Phrases {
    open: Option<(u64, Vec<f32>)>,
    done: Vec<Phrase>,
}

impl Phrases {
    fn take(&mut self, cuts: Vec<Cut>) {
        for cut in cuts {
            match cut {
                Cut::Begin { start } => {
                    assert!(self.open.is_none());
                    self.open = Some((start, Vec::new()));
                }
                Cut::Sound(samples) => self.open.as_mut().unwrap().1.extend(samples),
                Cut::End(ended) => {
                    let (start, sound) = self.open.take().unwrap();
                    assert_eq!(start, ended.start);
                    assert_eq!(sound.len() as u64, ended.end - ended.start);
                    self.done.push(Phrase { ended, sound });
                }
                Cut::Split(ended) => {
                    let (start, mut sound) = self.open.take().unwrap();
                    assert_eq!(start, ended.start);
                    assert_eq!(ended.why, Why::Longest);
                    sound.truncate((ended.end - ended.start) as usize);
                    assert_eq!(sound.len() as u64, ended.end - ended.start);
                    self.open = Some((ended.end, Vec::new()));
                    self.done.push(Phrase { ended, sound });
                }
            }
        }
    }
}

/// Cuts a whole stream that arrives in pieces of the sizes `piece` gives.
fn cut(sound: &[f32], scorer: &mut dyn Scorer, mut piece: impl FnMut() -> usize) -> Vec<Phrase> {
    let mut cutter = Cutter::new(Rules::default());
    let mut phrases = Phrases::default();
    let mut rest = sound;
    while !rest.is_empty() {
        let (now, later) = rest.split_at(piece().min(rest.len()));
        let mut cuts = Vec::new();
        cutter.push(now, scorer, &mut cuts);
        phrases.take(cuts);
        rest = later;
    }
    let mut cuts = Vec::new();
    cutter.finish(scorer, &mut cuts);
    phrases.take(cuts);
    assert!(phrases.open.is_none());
    phrases.done
}

fn seconds(samples: u64) -> f64 {
    samples as f64 / RATE as f64
}

/// Sound of these loudnesses and lengths, cut.
fn cut_parts(parts: &[(f32, f64)]) -> (Vec<f32>, Vec<Phrase>) {
    let mut dice = Dice(7);
    let parts = parts.iter().map(|(level, s)| noise(&mut dice, *level, *s));
    let sound: Vec<f32> = parts.flatten().collect();
    let phrases = cut(&sound, &mut ByLoudness, || 480);
    (sound, phrases)
}

/// A window, the grain all decisions have.
const GRAIN: f64 = WINDOW as f64 / RATE as f64;

#[track_caller]
fn about(value: f64, expected: f64) {
    assert!(
        (value - expected).abs() <= GRAIN + 1e-9,
        "{value} is not about {expected}"
    );
}

#[test]
fn a_phrase_keeps_a_second_before_the_first_word_and_the_end_of_the_last() {
    let (sound, phrases) = cut_parts(&[(ROOM, 5.0), (VOICE, 3.0), (ROOM, 5.0)]);
    let [phrase] = &phrases[..] else {
        panic!("{} phrases", phrases.len())
    };
    about(seconds(phrase.ended.start), 4.0);
    about(seconds(phrase.ended.end), 8.5);
    about(seconds(phrase.ended.voice), 3.0);
    assert_eq!(phrase.ended.peak, 0.9);
    assert_eq!(phrase.ended.why, Why::Pause);
    let range = phrase.ended.start as usize..phrase.ended.end as usize;
    assert_eq!(phrase.sound, sound[range]);
}

#[test]
fn a_word_right_at_the_start_is_kept_from_the_first_sample() {
    let (_, phrases) = cut_parts(&[(ROOM, 0.3), (VOICE, 1.0), (ROOM, 5.0)]);
    assert_eq!(phrases.len(), 1);
    assert_eq!(phrases[0].ended.start, 0);
}

#[test]
fn silence_is_not_kept() {
    assert_eq!(cut_parts(&[(ROOM, 60.0)]).1, []);
    assert_eq!(cut_parts(&[(0.0, 60.0)]).1, []);
}

#[test]
fn two_seconds_of_pause_end_a_phrase() {
    let talk = |pause| cut_parts(&[(VOICE, 3.0), (ROOM, pause), (VOICE, 3.0), (ROOM, 4.0)]).1;
    let one = talk(1.9);
    assert_eq!(one.len(), 1);
    // The pause inside a phrase is kept, for the rhythm.
    about(seconds(one[0].ended.end), 8.4);
    let two = talk(2.1);
    assert_eq!(two.len(), 2);
    about(seconds(two[0].ended.end), 3.5);
    about(seconds(two[1].ended.start), 4.1);
}

#[test]
fn a_long_phrase_ends_at_a_shorter_pause() {
    let talk = |length, pause| {
        let parts = [(VOICE, length), (ROOM, pause), (VOICE, 2.0), (ROOM, 4.0)];
        cut_parts(&parts).1.len()
    };
    assert_eq!(talk(11.0, 0.7), 1);
    assert_eq!(talk(13.0, 0.5), 1);
    assert_eq!(talk(13.0, 0.7), 2);
}

#[test]
fn a_phrase_that_gets_too_long_is_cut_at_its_quietest_moment() {
    // Talk without a pause, with short dips: the deepest within the reach of
    // a cut is at 17 seconds.
    let (sound, phrases) = cut_parts(&[
        (VOICE, 14.0),
        (0.1, 0.2),
        (VOICE, 2.8),
        (0.02, 0.2),
        (VOICE, 22.8),
        (ROOM, 4.0),
    ]);
    assert!(phrases.len() >= 2);
    let cut = seconds(phrases[0].ended.end);
    assert!((17.0..=17.2).contains(&cut), "cut at {cut}");
    assert_eq!(phrases[0].ended.why, Why::Longest);
    assert_eq!(phrases[1].ended.start, phrases[0].ended.end);
    let joined: Vec<f32> = phrases.iter().flat_map(|p| p.sound.clone()).collect();
    assert_eq!(joined, sound[..joined.len()]);
}

#[test]
fn a_phrase_is_never_longer_than_25_seconds() {
    let (sound, phrases) = cut_parts(&[(ROOM, 3.0), (VOICE, 600.0), (ROOM, 4.0)]);
    let mut at = phrases[0].ended.start;
    for phrase in &phrases {
        assert_eq!(phrase.ended.start, at, "nothing is missing in between");
        at = phrase.ended.end;
        assert!(phrase.sound.len() <= 25 * RATE);
        assert!(phrase.sound.len() >= 12 * RATE || phrase.ended.why == Why::Pause);
    }
    about(seconds(at), 603.5);
    let voice: u64 = phrases.iter().map(|p| p.ended.voice).sum();
    // The windows on a cut count for one side only.
    about(seconds(voice), 600.0);
    let joined: Vec<f32> = phrases.iter().flat_map(|p| p.sound.clone()).collect();
    assert_eq!(joined, sound[phrases[0].ended.start as usize..at as usize]);
}

#[test]
fn faint_sound_is_kept_and_marked_by_its_score() {
    let (_, phrases) = cut_parts(&[(ROOM, 3.0), (FAINT, 2.0), (ROOM, 4.0)]);
    assert_eq!(phrases.len(), 1);
    assert_eq!(phrases[0].ended.peak, 0.4);
    assert_eq!(phrases[0].ended.voice, 0);
}

#[test]
fn a_phrase_can_be_had_at_any_moment_without_losing_a_sample() {
    let mut dice = Dice(3);
    let sound = noise(&mut dice, VOICE, 8.0);
    let mut cutter = Cutter::new(Rules::default());
    let mut phrases = Phrases::default();
    for (at, piece) in sound.chunks(700).enumerate() {
        let mut cuts = Vec::new();
        cutter.push(piece, &mut ByLoudness, &mut cuts);
        if at % 50 == 49 {
            cutter.end_phrase(&mut cuts);
        }
        phrases.take(cuts);
    }
    let mut cuts = Vec::new();
    cutter.finish(&mut ByLoudness, &mut cuts);
    phrases.take(cuts);
    assert!(phrases.done.len() >= 3);
    assert!(phrases.done[..2].iter().all(|p| p.ended.why == Why::Asked));
    let joined: Vec<f32> = phrases.done.into_iter().flat_map(|p| p.sound).collect();
    assert_eq!(joined, sound);
}

#[test]
fn a_cut_in_silence_keeps_the_next_phrase_on_its_side() {
    // Someone spoke before it, just now or a while ago.
    for pause in [0.3, 5.0] {
        let mut dice = Dice(5);
        let mut cutter = Cutter::new(Rules::default());
        let mut phrases = Phrases::default();
        let mut cuts = Vec::new();
        let mut before = noise(&mut dice, VOICE, 1.0);
        before.extend(noise(&mut dice, ROOM, pause));
        cutter.push(&before, &mut ByLoudness, &mut cuts);
        cutter.end_phrase(&mut cuts);
        let mut after = noise(&mut dice, ROOM, 0.1);
        after.extend(noise(&mut dice, VOICE, 0.3));
        cutter.push(&after, &mut ByLoudness, &mut cuts);
        cutter.finish(&mut ByLoudness, &mut cuts);
        phrases.take(cuts);
        assert_eq!(phrases.done.len(), 2);
        let asked = seconds(before.len() as u64);
        let next = seconds(phrases.done[1].ended.start);
        assert!((asked - 0.24..asked).contains(&next), "{next} for {asked}");
    }
}

/// The repo's clips, with room noise in between.
fn an_evening() -> Vec<f32> {
    let mut dice = Dice(11);
    let mut sound = noise(&mut dice, ROOM, 3.3);
    for (name, pause) in [
        ("jfk.wav", 0.4),
        ("gettysburg-60s.wav", 5.0),
        ("word_yes.wav", 0.9),
        ("word_stop.wav", 2.5),
        ("noise_2.wav", 6.0),
        ("word_go.wav", 1.7),
    ] {
        sound.extend(clip(name));
        sound.extend(noise(&mut dice, ROOM, pause));
    }
    sound
}

#[test]
fn pieces_of_any_size_give_identical_phrases() {
    let sound = an_evening();
    let mut detector = detector();
    let whole = cut(&sound, &mut detector, || usize::MAX);
    assert!(whole.len() >= 5, "{} phrases", whole.len());
    let mut dice = Dice(99);
    for limit in [2, 200, 3_000, 100_000] {
        detector.reset();
        let pieces = cut(&sound, &mut detector, || 1 + dice.below(limit));
        assert!(pieces == whole, "pieces of up to {limit} samples");
    }
}

/// Whatever is said, however it is cut: every phrase is an exact part of the
/// stream, none overlap, and what was dropped is silence with no voice near.
#[test]
fn no_sample_of_speech_is_lost_or_doubled() {
    let rules = Rules::default();
    for seed in 0..300 {
        let mut dice = Dice(seed);
        let mut sound = Vec::new();
        for _ in 0..4 + dice.below(12) {
            let level = [VOICE, VOICE, ROOM, ROOM, FAINT, 0.0][dice.below(6)];
            let longest = [0.1, 1.0, 4.0, 20.0][dice.below(4)];
            let length = dice.below(1_000) as f64 / 1_000.0 * longest;
            sound.extend(noise(&mut dice, level, length));
        }
        let size = 1 + dice.below(4_000);
        let phrases = cut(&sound, &mut ByLoudness, || size);

        let mut end = 0;
        for phrase in &phrases {
            let (start, stop) = (phrase.ended.start as usize, phrase.ended.end as usize);
            assert!(start >= end && stop > start, "seed {seed}");
            assert!(phrase.sound == sound[start..stop], "seed {seed}");
            assert!(phrase.sound.len() <= rules.longest);
            end = stop;
        }
        let kept = |sample: usize| {
            let mut ranges = phrases.iter().map(|p| p.ended.start..p.ended.end);
            ranges.any(|range| range.contains(&(sample as u64)))
        };
        for (at, window) in sound.chunks(WINDOW).enumerate() {
            let mut filled = [0.0; WINDOW];
            filled[..window.len()].copy_from_slice(window);
            if ByLoudness.score(&filled) < rules.start {
                continue;
            }
            let start = at * WINDOW;
            let stop = start + window.len();
            // The voice itself, what led to it, and how it faded.
            for sample in [
                start.saturating_sub(rules.lead),
                start.saturating_sub(rules.lead / 2),
                start,
                stop - 1,
                (stop + rules.tail - 1).min(sound.len() - 1),
            ] {
                assert!(kept(sample), "seed {seed}: sample {sample} is lost");
            }
        }
    }
}
