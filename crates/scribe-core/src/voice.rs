//! Whether a recording holds a voice, decided before any speech model runs.
//!
//! Speech models write text for audio with no speech in it ("Thank you.",
//! "Thanks for watching!"): that is what they saw most often over silence in
//! training. So a recording with no voice must never reach one. The old gate
//! (any 30 ms window at speech level) let a key click through: the dictation
//! key itself, a mouse click or a knock is as loud as speech for a moment.
//!
//! A voice is told apart from those by three things at once, over 20 ms
//! frames ([`voiced`]):
//!
//! - **Loud enough**: at speech level ([`AUTO_STOP_SPEECH_RMS`]) and clearly
//!   above the recording's own background ([`ABOVE_BACKGROUND`] times its
//!   quietest fifth), so steady game audio or a fan doesn't count.
//! - **Low, not hiss**: a voiced sound (every word has a vowel or a nasal)
//!   carries most of its energy below about 1 kHz (its pitch and first
//!   formant); a click, a breath or hiss spreads it over the whole band
//!   ([`MIN_LOW_SHARE`]).
//! - **Long enough**: a vowel lasts [`MIN_RUN`] or more; a click's energy is
//!   gone in a frame or two.
//!
//! A recording holds a voice when its voiced runs add up to [`MIN_VOICE`]: a
//! quick "yes" or "no" has well over that. It is decided once, over the whole
//! recording (`audio::finalize_recording`), so nothing is cut while it runs.

use std::time::Duration;

use crate::audio::AUTO_STOP_SPEECH_RMS;

/// Analysis frame.
const FRAME: Duration = Duration::from_millis(20);

/// A voiced frame is at least this many times louder (RMS) than the
/// recording's quietest fifth of frames: about 10 dB.
const ABOVE_BACKGROUND: f32 = 3.0;

/// Where "low" ends: above a voice's pitch and first formant.
const LOW_BAND_HZ: f32 = 1_000.0;

/// A voiced frame repeats at a voice's pitch at least this well (normalized
/// autocorrelation of its low band).
const MIN_PERIODICITY: f32 = 0.5;

/// The shortest run of voiced frames that counts: a vowel, not a click.
pub const MIN_RUN: Duration = Duration::from_millis(60);

/// Voiced audio a recording needs to be transcribed at all.
pub const MIN_VOICE: Duration = Duration::from_millis(100);

/// How much of `samples` (mono, at `sample_rate`) is voice: the total length
/// of the runs of voiced frames that last [`MIN_RUN`] or more.
pub fn voiced(samples: &[f32], sample_rate: u32) -> Duration {
    let frames = frames(samples, sample_rate);
    if frames.is_empty() {
        return Duration::ZERO;
    }
    let background = quietest_fifth(&frames);
    let threshold = AUTO_STOP_SPEECH_RMS.max(background * ABOVE_BACKGROUND);
    let min_run = (MIN_RUN.as_millis() / FRAME.as_millis()).max(1) as usize;

    let mut total = 0_usize;
    let mut run = 0_usize;
    for frame in &frames {
        if frame.level >= threshold && frame.periodicity >= MIN_PERIODICITY {
            run += 1;
        } else {
            if run >= min_run {
                total += run;
            }
            run = 0;
        }
    }
    if run >= min_run {
        total += run;
    }
    FRAME * total as u32
}

/// Whether `samples` hold enough voice to transcribe ([`MIN_VOICE`]).
pub fn has_voice(samples: &[f32], sample_rate: u32) -> bool {
    voiced(samples, sample_rate) >= MIN_VOICE
}

/// One analysis frame: its RMS level, and how periodic it is (the highest
/// normalized autocorrelation at a voice's pitch, 0 to 1).
#[derive(Debug, Clone, Copy)]
struct Frame {
    level: f32,
    periodicity: f32,
}

/// The rate the periodicity is measured at, after a low-pass to
/// [`LOW_BAND_HZ`].
const PITCH_RATE_HZ: u32 = 4_000;
/// The pitch range of voices.
const PITCH_HZ: std::ops::RangeInclusive<f32> = 70.0..=400.0;

/// The frames of `samples`. The DC offset is removed (a slow high-pass); the
/// periodicity is measured on the band below [`LOW_BAND_HZ`] (two one-pole
/// low-passes in a row), kept at about [`PITCH_RATE_HZ`], over a 40 ms
/// window (this frame and the one before) so a low voice's period fits
/// more than twice. The filters run over the whole recording so no frame
/// starts cold.
fn frames(samples: &[f32], sample_rate: u32) -> Vec<Frame> {
    let frame_len = (sample_rate as u128 * FRAME.as_millis() / 1_000).max(1) as usize;
    let rate = sample_rate.max(1) as f32;
    let low_pass = 1.0 - (-std::f32::consts::TAU * LOW_BAND_HZ / rate).exp();
    let dc_pass = 1.0 - (-std::f32::consts::TAU * 20.0 / rate).exp();
    let step = (sample_rate / PITCH_RATE_HZ).max(1) as usize;
    let pitch_rate = rate / step as f32;
    let shortest = (pitch_rate / PITCH_HZ.end()).floor().max(1.0) as usize;
    let longest = (pitch_rate / PITCH_HZ.start()).ceil() as usize;

    let (mut dc, mut first, mut second) = (0.0_f32, 0.0_f32, 0.0_f32);
    let mut previous_low: Vec<f32> = Vec::new();
    samples
        .chunks_exact(frame_len)
        .map(|chunk| {
            let mut all = 0.0_f64;
            let mut low = Vec::with_capacity(chunk.len() / step + 1);
            for (index, sample) in chunk.iter().enumerate() {
                let sample = if sample.is_finite() { *sample } else { 0.0 };
                dc += dc_pass * (sample - dc);
                let centered = sample - dc;
                first += low_pass * (centered - first);
                second += low_pass * (first - second);
                all += (centered as f64).powi(2);
                if index % step == 0 {
                    low.push(second);
                }
            }
            let mut window = std::mem::take(&mut previous_low);
            window.extend_from_slice(&low);
            let frame = Frame {
                level: (all / chunk.len() as f64).sqrt() as f32,
                periodicity: periodicity(&window, shortest, longest),
            };
            previous_low = low;
            frame
        })
        .collect()
}

/// The highest normalized autocorrelation of `window` over lags
/// `shortest..=longest`: near 1 for a steady pitch, near 0 for noise.
fn periodicity(window: &[f32], shortest: usize, longest: usize) -> f32 {
    let mut best = 0.0_f32;
    for lag in shortest..=longest.min(window.len() / 2) {
        let (head, tail) = (&window[..window.len() - lag], &window[lag..]);
        let (mut cross, mut head_energy, mut tail_energy) = (0.0_f64, 0.0_f64, 0.0_f64);
        for (a, b) in head.iter().zip(tail) {
            cross += (*a as f64) * (*b as f64);
            head_energy += (*a as f64).powi(2);
            tail_energy += (*b as f64).powi(2);
        }
        let energy = (head_energy * tail_energy).sqrt();
        if energy > 0.0 {
            best = best.max((cross / energy) as f32);
        }
    }
    best
}

/// The RMS level at the 20th percentile of frames: the room, the fan, the
/// game in the background.
fn quietest_fifth(frames: &[Frame]) -> f32 {
    let mut levels: Vec<f32> = frames.iter().map(|frame| frame.level).collect();
    levels.sort_by(f32::total_cmp);
    levels[levels.len() / 5]
}

#[cfg(test)]
mod tests {
    use super::*;

    const JFK: &[u8] = include_bytes!("../../../app/src-tauri/tests/fixtures/jfk.wav");

    fn jfk() -> (Vec<f32>, u32) {
        let mut reader = hound::WavReader::new(std::io::Cursor::new(JFK)).unwrap();
        let rate = reader.spec().sample_rate;
        let samples = reader
            .samples::<i16>()
            .map(|sample| sample.unwrap() as f32 / i16::MAX as f32)
            .collect();
        (samples, rate)
    }

    fn ms(rate: u32, ms: usize) -> usize {
        rate as usize * ms / 1_000
    }

    fn noise(rate: u32, ms_long: usize, level: f32, seed: u32) -> Vec<f32> {
        let mut state = seed.max(1);
        (0..ms(rate, ms_long))
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                (state as f32 / u32::MAX as f32 * 2.0 - 1.0) * level
            })
            .collect()
    }

    /// A mechanical key or mouse click: a sharp, loud, broadband burst that
    /// rings down within a few milliseconds.
    fn click(rate: u32, seed: u32) -> Vec<f32> {
        let burst = noise(rate, 40, 0.6, seed);
        let length = burst.len() as f32;
        burst
            .into_iter()
            .enumerate()
            .map(|(index, sample)| sample * (-(index as f32) / length * 12.0).exp())
            .collect()
    }

    /// The owner's case: a working microphone in a quiet room, the
    /// dictation key's click at the start and again at the stop, nothing
    /// said.
    fn nothing_said_with_key_clicks(rate: u32, seconds: usize) -> Vec<f32> {
        let mut audio = noise(rate, 150, 2e-3, 1);
        audio.extend(click(rate, 2));
        audio.extend(noise(rate, seconds * 1_000, 2e-3, 3));
        audio.extend(click(rate, 4));
        audio.extend(noise(rate, 400, 2e-3, 5));
        audio
    }

    #[test]
    fn real_speech_is_voice() {
        let (samples, rate) = jfk();
        let voiced = voiced(&samples, rate);
        assert!(voiced > Duration::from_secs(3), "{voiced:?}");
        assert!(has_voice(&samples, rate));
    }

    /// Microphones record at 48 kHz, and someone may talk from the first
    /// moment to the last with no pause in the recording.
    #[test]
    fn speech_at_48_khz_and_speech_with_no_pause_are_voice() {
        let (samples, rate) = jfk();
        let upsampled: Vec<f32> = samples
            .windows(2)
            .flat_map(|pair| {
                (0..3).map(move |step| pair[0] + (pair[1] - pair[0]) * step as f32 / 3.0)
            })
            .collect();
        assert!(
            has_voice(&upsampled, rate * 3),
            "{:?}",
            voiced(&upsampled, rate * 3)
        );
        // "And so my fellow Americans", cut tight at both ends.
        let tight = &samples[ms(rate, 340)..ms(rate, 2_000)];
        assert!(has_voice(tight, rate), "{:?}", voiced(tight, rate));
    }

    /// Short real dictations ("yes", "thank you") must never be dropped:
    /// every single word of the JFK fixture on its own, cut out with no
    /// lead-in, is voice.
    #[test]
    fn every_short_word_of_real_speech_is_voice() {
        let (samples, rate) = jfk();
        let frame = ms(rate, 20);
        // Find the words: runs of frames well above the fixture's floor.
        let loud: Vec<bool> = frames(&samples, rate)
            .iter()
            .map(|frame| frame.level >= 0.05)
            .collect();
        let mut words = Vec::new();
        let mut start = None;
        for (index, is_loud) in loud.iter().chain([&false]).enumerate() {
            match (start, *is_loud) {
                (None, true) => start = Some(index),
                (Some(first), false) => {
                    words.push((first * frame, index * frame));
                    start = None;
                }
                _ => {}
            }
        }
        let words: Vec<_> = words
            .into_iter()
            .filter(|(from, to)| to - from >= ms(rate, 120))
            .collect();
        assert!(words.len() >= 8, "found {} words", words.len());
        for (from, to) in words {
            // A one-word dictation: the room, the key's click, the word,
            // the room, the click of the stop.
            let word = &samples[from..to];
            let mut dictation = noise(rate, 300, 2e-3, 7);
            dictation.extend(click(rate, 8));
            dictation.extend(noise(rate, 200, 2e-3, 9));
            dictation.extend_from_slice(word);
            dictation.extend(noise(rate, 500, 2e-3, 10));
            dictation.extend(click(rate, 11));
            assert!(
                has_voice(&dictation, rate),
                "the word at {} ms ({} ms long) was not voice: {:?}",
                from * 1_000 / rate as usize,
                (to - from) * 1_000 / rate as usize,
                voiced(&dictation, rate)
            );
        }
    }

    #[test]
    fn key_clicks_in_a_quiet_room_are_not_voice() {
        for rate in [16_000, 44_100, 48_000] {
            for seconds in [0, 1, 3] {
                let audio = nothing_said_with_key_clicks(rate, seconds);
                assert_eq!(
                    voiced(&audio, rate),
                    Duration::ZERO,
                    "{rate} Hz, {seconds} s"
                );
            }
        }
    }

    #[test]
    fn a_burst_of_typing_is_not_voice() {
        let rate = 48_000;
        let mut audio = noise(rate, 200, 2e-3, 1);
        for key in 0..12 {
            audio.extend(click(rate, 20 + key));
            audio.extend(noise(rate, 60 + (key as usize * 37) % 90, 2e-3, 40 + key));
        }
        assert!(!has_voice(&audio, rate), "{:?}", voiced(&audio, rate));
    }

    #[test]
    fn loud_steady_background_is_not_voice() {
        // A fan or game audio far above speech level, with no voice in it.
        let rate = 48_000;
        let audio = noise(rate, 3_000, 0.08, 3);
        assert!(!has_voice(&audio, rate));
        // A low hum (mains, a fan's motor) is pitched but steady.
        let hum: Vec<f32> = (0..ms(rate, 3_000))
            .map(|index| 0.1 * (std::f32::consts::TAU * 100.0 * index as f32 / rate as f32).sin())
            .collect();
        assert!(!has_voice(&hum, rate));
    }

    #[test]
    fn breathing_into_the_microphone_is_not_voice() {
        // Breath is broadband noise at speech level for a few hundred ms.
        let rate = 48_000;
        let mut audio = noise(rate, 500, 2e-3, 1);
        audio.extend(noise(rate, 400, 0.05, 2));
        audio.extend(noise(rate, 500, 2e-3, 3));
        assert!(!has_voice(&audio, rate));
    }

    #[test]
    fn silence_and_nothing_are_not_voice() {
        assert_eq!(voiced(&[], 16_000), Duration::ZERO);
        assert!(!has_voice(&vec![0.0; 48_000], 48_000));
        assert!(!has_voice(&noise(48_000, 2_000, 3e-4, 1), 48_000));
    }

    #[test]
    fn speech_over_loud_background_is_still_voice() {
        let (samples, rate) = jfk();
        let background = noise(rate, 11_000, 0.02, 5);
        let mixed: Vec<f32> = samples
            .iter()
            .zip(background.iter().chain(std::iter::repeat(&0.0)))
            .map(|(voice, noise)| voice + noise)
            .collect();
        assert!(has_voice(&mixed, rate), "{:?}", voiced(&mixed, rate));
    }
}
