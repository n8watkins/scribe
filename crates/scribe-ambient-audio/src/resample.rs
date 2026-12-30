//! Any microphone's rate to 16 kHz, as a stream.

use rubato::{FftFixedIn, Resampler as _};

use crate::RATE;

/// Input samples converted at once, at least: about 20 ms at 48 kHz.
const CHUNK: usize = 1_024;

/// Sample `n` of what comes out was heard at the same moment as sample
/// `n * rate / 16000` of what went in, and pieces of any size give the same
/// result.
pub(crate) struct Resampler {
    rate: u32,
    /// `None` at 16 kHz: nothing to do.
    fft: Option<FftFixedIn<f32>>,
    chunk: usize,
    waiting: Vec<f32>,
    converted: Vec<Vec<f32>>,
    /// The filter's own delay, still to be dropped.
    skip: usize,
    taken: u64,
    given: u64,
}

impl Resampler {
    /// `None` for a rate no microphone has.
    pub fn new(rate: u32) -> Option<Self> {
        if !(4_000..=768_000).contains(&rate) {
            return None;
        }
        // An even number of the smallest steps both rates share, so that the
        // middle of the filter, its delay, is a whole sample in and out.
        let step = 2 * (rate / common_divisor(rate, RATE)) as usize;
        let chunk = CHUNK.next_multiple_of(step);
        let fft = if rate == RATE {
            None
        } else {
            Some(FftFixedIn::new(rate as usize, RATE as usize, chunk, 1, 1).ok()?)
        };
        Some(Self {
            rate,
            skip: fft.as_ref().map_or(0, |fft| fft.output_delay()),
            converted: fft
                .as_ref()
                .map_or_else(Vec::new, |fft| fft.output_buffer_allocate(true)),
            fft,
            chunk,
            waiting: Vec::new(),
            taken: 0,
            given: 0,
        })
    }

    /// Adds what comes out to `out`.
    pub fn push(&mut self, samples: &[f32], out: &mut Vec<f32>) {
        self.taken += samples.len() as u64;
        if self.fft.is_none() {
            self.given += samples.len() as u64;
            out.extend_from_slice(samples);
            return;
        }
        self.waiting.extend_from_slice(samples);
        let mut from = 0;
        while self.waiting.len() - from >= self.chunk {
            self.convert(from, out);
            from += self.chunk;
        }
        self.waiting.drain(..from);
    }

    /// The rest, once no more comes: as much as the input was long.
    pub fn finish(&mut self, out: &mut Vec<f32>) {
        if self.fft.is_none() {
            return;
        }
        let length = (self.taken * u64::from(RATE)).div_ceil(u64::from(self.rate));
        let before = out.len();
        let due = (length - self.given.min(length)) as usize;
        while out.len() - before < due {
            self.waiting.resize(self.chunk, 0.0);
            self.convert(0, out);
            self.waiting.clear();
        }
        out.truncate(before + due);
    }

    fn convert(&mut self, from: usize, out: &mut Vec<f32>) {
        let Some(fft) = &mut self.fft else { return };
        let input = [&self.waiting[from..from + self.chunk]];
        match fft.process_into_buffer(&input, &mut self.converted, None) {
            Ok((_, made)) => {
                let skipped = self.skip.min(made);
                self.skip -= skipped;
                self.given += (made - skipped) as u64;
                out.extend_from_slice(&self.converted[0][skipped..made]);
            }
            // Only wrong buffer sizes give an error, and they are fixed.
            Err(error) => log::error!("Resampling failed: {error}"),
        }
    }
}

fn common_divisor(a: u32, b: u32) -> u32 {
    if b == 0 {
        a
    } else {
        common_divisor(b, a % b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, seconds: f32) -> Vec<f32> {
        (0..(rate as f32 * seconds) as usize)
            .map(|i| (i as f32 / rate as f32 * 440.0 * std::f32::consts::TAU).sin() * 0.5)
            .collect()
    }

    fn convert(rate: u32, sound: &[f32], piece: usize) -> Vec<f32> {
        let mut resampler = Resampler::new(rate).unwrap();
        let mut out = Vec::new();
        for piece in sound.chunks(piece) {
            resampler.push(piece, &mut out);
        }
        resampler.finish(&mut out);
        out
    }

    #[test]
    fn a_tone_keeps_its_length_and_its_place_in_time() {
        for rate in [8_000, 16_000, 22_050, 44_100, 48_000, 96_000] {
            let out = convert(rate, &tone(rate, 2.0), 480);
            let expected = tone(RATE, 2.0);
            assert_eq!(out.len(), expected.len(), "{rate}");
            // Away from the ends, where the filter has only half of its input.
            // A shift of one sample would be off by up to 0.086.
            for i in 2_000..30_000 {
                assert!((out[i] - expected[i]).abs() < 0.002, "{rate} at {i}");
            }
        }
    }

    #[test]
    fn the_size_of_the_pieces_makes_no_difference() {
        let sound = tone(48_000, 1.0);
        let whole = convert(48_000, &sound, sound.len());
        for piece in [1, 7, 480, 1_024, 5_000] {
            assert_eq!(convert(48_000, &sound, piece), whole, "{piece}");
        }
    }

    #[test]
    fn a_rate_no_microphone_has_is_refused() {
        assert!(Resampler::new(0).is_none());
        assert!(Resampler::new(u32::MAX).is_none());
    }
}
