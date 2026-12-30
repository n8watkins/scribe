//! Joins phrases into one sound file to keep or to send.

use std::{
    io,
    path::{Path, PathBuf},
    time::Duration,
};

use crate::{
    opus_file::{read_phrase, For},
    time::{micros_to_samples, Time},
    RATE,
};

/// Silence between two phrases is never longer than this in an export, unless
/// the caller wants another length. It is as long as the pause that ends a
/// phrase, so the joined talk keeps its rhythm.
pub const LONGEST_SILENCE: Duration = Duration::from_secs(2);

/// A phrase to export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub path: PathBuf,
    pub start: Time,
}

/// What an export has in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exported {
    pub length: Duration,
    /// Where each part begins in the file, in the order given; `None` for one
    /// that could not be read and was left out.
    pub begins: Vec<Option<Duration>>,
}

/// Writes one WAV file (16 kHz, one channel, 16 bits) of `parts`, which must
/// be in order of time. A phrase whose file is gone or damaged is left out,
/// so one bad file doesn't cost the rest. A failed export leaves no file.
pub fn export_wav(parts: &[Part], longest_silence: Duration, to: &Path) -> io::Result<Exported> {
    let written = write_wav(parts, longest_silence, to);
    if written.is_err() {
        let _ = std::fs::remove_file(to);
    }
    written
}

fn write_wav(parts: &[Part], longest_silence: Duration, to: &Path) -> io::Result<Exported> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let longest = micros_to_samples(longest_silence.as_micros() as i64);
    let mut wav = hound::WavWriter::create(to, spec).map_err(wav_error)?;
    let mut begins = Vec::new();
    let mut written = 0_u64;
    let mut last_end = None;
    for part in parts {
        let sound = match read_phrase(&part.path, For::Text) {
            Ok(sound) => sound.samples,
            Err(error) => {
                log::warn!("A phrase is left out of the export: {error}");
                begins.push(None);
                continue;
            }
        };
        if let Some(end) = last_end {
            let silence = micros_to_samples(part.start.since(end).as_micros() as i64).min(longest);
            for _ in 0..silence {
                wav.write_sample(0_i16).map_err(wav_error)?;
            }
            written += silence;
        }
        // The sizes in a WAV file have 32 bits: some 37 hours.
        if (written + sound.len() as u64) * 2 > u64::from(u32::MAX) - 1_024 {
            return Err(io::Error::other("too long for one WAV file"));
        }
        begins.push(Some(length_of(written)));
        for sample in &sound {
            let sample = (sample * 32_768.0).round().clamp(-32_768.0, 32_767.0);
            wav.write_sample(sample as i16).map_err(wav_error)?;
        }
        written += sound.len() as u64;
        last_end = Some(part.start.plus_samples(sound.len() as u64));
    }
    wav.finalize().map_err(wav_error)?;
    Ok(Exported {
        length: length_of(written),
        begins,
    })
}

fn length_of(samples: u64) -> Duration {
    Time(0).plus_samples(samples).since(Time(0))
}

fn wav_error(error: hound::Error) -> io::Error {
    match error {
        hound::Error::IoError(error) => error,
        error => io::Error::other(error),
    }
}
