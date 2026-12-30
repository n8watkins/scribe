//! Phrases joined into one WAV file.

mod common;

use std::time::Duration;

use common::{likeness, noise, wav, Dice, World, FAINT, RATE, ROOM, VOICE};
use scribe_ambient_audio::{export_wav, Part, LONGEST_SILENCE};

#[test]
fn phrases_are_joined_with_long_silences_shortened() {
    let mut world = World::new();
    world.start();
    let mut dice = Dice(1);
    // The pauses between the phrases, as kept in the files: about 1.6
    // seconds and 58.5.
    for (level, seconds) in [
        (VOICE, 3.0),
        (ROOM, 3.1),
        (VOICE, 2.0),
        (ROOM, 60.0),
        (FAINT, 30.0),
        (ROOM, 3.0),
    ] {
        world.play(&noise(&mut dice, level, seconds));
    }
    let phrases = world.phrases();
    assert!(phrases.len() >= 4, "the last one is long enough for a cut");
    let parts: Vec<Part> = phrases
        .iter()
        .map(|phrase| Part {
            path: world.folder.path().join(&phrase.path),
            start: phrase.start,
        })
        .collect();
    let to = world.folder.path().join("export.wav");
    let exported = export_wav(&parts, LONGEST_SILENCE, &to).unwrap();
    let joined = wav(&to);
    assert_eq!(
        exported.length,
        Duration::from_micros(joined.len() as u64 * 125 / 2)
    );
    let mut end = Duration::ZERO;
    for (at, phrase) in phrases.iter().enumerate() {
        let begins = exported.begins[at].unwrap();
        let silence = if at == 0 {
            Duration::ZERO
        } else {
            phrase.start.since(phrases[at - 1].end).min(LONGEST_SILENCE)
        };
        let off = (begins.as_secs_f64() - (end + silence).as_secs_f64()).abs();
        assert!(off < 0.0002, "{at}: {begins:?}, not {:?}", end + silence);
        let sound = world.sound(phrase);
        let first = (begins.as_secs_f64() * RATE as f64).round() as usize;
        assert!(likeness(&joined[first..first + sound.len()], &sound) > 0.999);
        end = begins + phrase.end.since(phrase.start);
    }
    // One of them was shortened, one was not.
    let total = phrases.last().unwrap().end.since(phrases[0].start);
    assert!(total - exported.length > Duration::from_secs(50));

    // A phrase whose file is gone costs only itself.
    std::fs::remove_file(&parts[1].path).unwrap();
    let shorter = export_wav(&parts, LONGEST_SILENCE, &to).unwrap();
    assert_eq!(shorter.begins[1], None);
    assert!(shorter.begins[2].is_some() && shorter.length < exported.length);
}

#[test]
fn an_export_that_fails_leaves_no_file() {
    let folder = tempfile::tempdir().unwrap();
    let to = folder.path().join("no such folder/export.wav");
    assert!(export_wav(&[], LONGEST_SILENCE, &to).is_err());
    assert!(!to.exists());
}
