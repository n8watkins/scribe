//! Silence of the right length for sound that arrives with holes.
//!
//! What a program plays is delivered while it plays. While nothing plays,
//! Windows may deliver nothing at all. [`Filler`] compares what arrived with
//! the clock and says how much silence is missing, so that a recording is as
//! long as the time it took and stays in step with another one.
//!
//! It has no clock and no sound of its own, so a test can try hours of it.

use std::time::Duration;

/// A hole this long is silence. Shorter ones are the unsteadiness with which
/// sound arrives, and the difference between two clocks: the listener evens
/// those out.
const HOLE: Duration = Duration::from_millis(50);
/// Nothing for this long, and silence is given without waiting for the next
/// sound.
const QUIET: Duration = Duration::from_millis(200);
/// How far that silence stays behind the clock. Sound that is still on its
/// way belongs there.
const BEHIND: Duration = Duration::from_millis(100);
/// A longer hole is not silence: this program was held up, or the PC slept.
/// It is left open, and the listener reports it.
const LONGEST: Duration = Duration::from_secs(5);

/// Keeps track of the moment up to which there is sound or silence.
#[derive(Debug, Clone)]
pub struct Filler {
    rate: u32,
    until: Duration,
}

impl Filler {
    /// `now` is a moment on any clock that only goes forward; so is every
    /// other `now` here, on the same clock.
    pub fn new(rate: u32, now: Duration) -> Self {
        Self { rate, until: now }
    }

    /// Everything that was waiting arrived `now`: so many samples, the last
    /// of them just heard. Returns how many samples of silence go before it.
    pub fn sound(&mut self, samples: usize, now: Duration) -> usize {
        let length = Duration::from_secs_f64(samples as f64 / f64::from(self.rate.max(1)));
        let hole = now.saturating_sub(length).saturating_sub(self.until);
        self.until = now;
        match (HOLE..=LONGEST).contains(&hole) {
            true => self.samples(hole),
            false => 0,
        }
    }

    /// Nothing arrived. Returns the silence to give, if it is time for some:
    /// how many samples, and how long ago the last of them was.
    pub fn quiet(&mut self, now: Duration) -> Option<(usize, Duration)> {
        let missing = now.saturating_sub(self.until);
        if missing > LONGEST {
            self.until = now;
        }
        if !(QUIET..=LONGEST).contains(&missing) {
            return None;
        }
        self.until = now - BEHIND;
        Some((self.samples(missing - BEHIND), BEHIND))
    }

    fn samples(&self, length: Duration) -> usize {
        (length.as_secs_f64() * f64::from(self.rate)).round() as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    #[test]
    fn steady_sound_needs_nothing() {
        let mut filler = Filler::new(RATE, ms(0));
        // One is late by 40 ms, and then come two and a half at once.
        for (now, samples) in [(10, 480), (20, 480), (70, 480), (71, 1920), (81, 480)] {
            assert_eq!(filler.sound(samples, ms(now)), 0, "at {now} ms");
            assert_eq!(filler.quiet(ms(now + 5)), None);
        }
    }

    #[test]
    fn a_quiet_hour_is_an_hour_long() {
        let mut filler = Filler::new(RATE, ms(0));
        let mut given = filler.sound(480, ms(10)) + 480;
        for now in (60..3_600_000).step_by(50) {
            given += filler.quiet(ms(now)).map_or(0, |(samples, _)| samples);
        }
        // The next sound, after a pause that is still open.
        given += filler.sound(480, ms(3_600_000)) + 480;
        assert_eq!(given, 3600 * RATE as usize);
    }

    #[test]
    fn a_short_pause_is_filled_by_the_next_sound() {
        let mut filler = Filler::new(RATE, ms(0));
        assert_eq!(filler.sound(480, ms(10)), 0);
        assert_eq!(filler.quiet(ms(150)), None);
        assert_eq!(filler.sound(480, ms(170)), 150 * 48);
    }

    #[test]
    fn silence_does_not_take_the_place_of_sound_on_its_way() {
        let mut filler = Filler::new(RATE, ms(0));
        assert_eq!(filler.quiet(ms(200)), Some((100 * 48, ms(100))));
        // 100 ms of sound that began just then.
        assert_eq!(filler.sound(4_800, ms(200)), 0);
    }

    #[test]
    fn hours_of_sleep_are_not_silence() {
        let mut filler = Filler::new(RATE, ms(0));
        assert_eq!(filler.quiet(ms(8 * 3_600_000)), None);
        assert_eq!(filler.sound(480, ms(8 * 3_600_000 + 10)), 0);
        assert_eq!(filler.sound(480, ms(17 * 3_600_000)), 0);
    }

    /// An output device that is 0.05 percent slow must not look like holes.
    #[test]
    fn a_slow_clock_is_not_a_hole() {
        let mut filler = Filler::new(RATE, ms(0));
        for piece in 1..=1_080_000_u64 {
            let now = Duration::from_micros(piece * 10_005);
            assert_eq!(filler.sound(480, now), 0);
        }
    }
}
