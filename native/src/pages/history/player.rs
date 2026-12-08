//! Clip playback for History's Play button. Today's view hands the clip to
//! the browser's `Audio` element; the engine's sound path (`scribe_core::
//! sounds`) plays only its own start and stop cues and takes no clip, so the
//! shell plays the clip itself on the same library (cpal), on the default
//! output device, as `sounds.rs` opens it.

use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// What plays a clip. [`SoundPlayer`] is the real one; a proof run's and
/// the tests' journal what they are asked instead.
pub trait ClipPlayer: Send + Sync + 'static {
    /// Starts `wav` (a WAV file's bytes), stopping anything playing.
    /// `finished` runs once, on any thread, when the clip ended or failed
    /// to play on (not after [`ClipPlayer::stop`]).
    fn play(&self, wav: Vec<u8>, finished: Box<dyn FnOnce() + Send>) -> Result<(), String>;
    /// Stops what is playing; its `finished` never runs.
    fn stop(&self);
}

/// A clip's samples, mono or interleaved, as floats.
#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub rate: u32,
    pub channels: u16,
    pub samples: Vec<f32>,
}

impl Clip {
    /// Reads a WAV file's bytes (what the engine saves: 16-bit PCM; float
    /// and other integer widths too).
    pub fn decode(wav: &[u8]) -> Result<Self, String> {
        let reader = hound::WavReader::new(std::io::Cursor::new(wav))
            .map_err(|error| format!("The clip is not a WAV file Scribe can read. {error}"))?;
        let spec = reader.spec();
        let samples: Result<Vec<f32>, _> = match spec.sample_format {
            hound::SampleFormat::Float => reader.into_samples::<f32>().collect(),
            hound::SampleFormat::Int => {
                let scale = (1i64 << (spec.bits_per_sample.max(1) - 1)) as f32;
                reader
                    .into_samples::<i32>()
                    .map(|s| s.map(|v| v as f32 / scale))
                    .collect()
            }
        };
        Ok(Self {
            rate: spec.sample_rate.max(1),
            channels: spec.channels.max(1),
            samples: samples.map_err(|error| format!("The clip could not be read. {error}"))?,
        })
    }

    pub fn duration(&self) -> Duration {
        let frames = self.samples.len() / usize::from(self.channels);
        Duration::from_secs_f64(frames as f64 / f64::from(self.rate))
    }

    /// The sample for output frame `frame` of a stream at `rate` on
    /// channel `channel` (linear between the clip's frames; a mono clip on
    /// every channel, a wider clip's extra channels dropped), or `None`
    /// past the end.
    pub fn sample_at(&self, frame: u64, rate: u32, channel: usize) -> Option<f32> {
        let channels = usize::from(self.channels);
        let frames = self.samples.len() / channels;
        let position = frame as f64 * f64::from(self.rate) / f64::from(rate.max(1));
        let index = position.floor() as usize;
        if index >= frames {
            return None;
        }
        let channel = channel.min(channels - 1);
        let a = self.samples[index * channels + channel];
        let b = if index + 1 < frames {
            self.samples[(index + 1) * channels + channel]
        } else {
            a
        };
        let t = (position - index as f64) as f32;
        Some(a + (b - a) * t)
    }
}

/// The real player: a thread per clip owns the output stream (a cpal
/// stream is not `Send`) and ends it when the clip ends or `stop` is called.
#[derive(Default)]
pub struct SoundPlayer {
    current: Mutex<Option<mpsc::Sender<()>>>,
}

impl ClipPlayer for SoundPlayer {
    fn play(&self, wav: Vec<u8>, finished: Box<dyn FnOnce() + Send>) -> Result<(), String> {
        self.stop();
        let clip = Arc::new(Clip::decode(&wav)?);
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
        std::thread::Builder::new()
            .name("history-clip".into())
            .spawn(move || play_on_this_thread(clip, stop_rx, ready_tx, finished))
            .map_err(|error| format!("The clip could not be played. {error}"))?;
        // The device is open (or refused) within a moment.
        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => {
                *self.current.lock().unwrap_or_else(PoisonError::into_inner) = Some(stop_tx);
                Ok(())
            }
            Ok(Err(error)) => Err(error),
            Err(_) => {
                let _ = stop_tx.send(());
                Err("The sound device did not answer.".into())
            }
        }
    }

    fn stop(&self) {
        if let Some(stop) = self
            .current
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            let _ = stop.send(());
        }
    }
}

fn play_on_this_thread(
    clip: Arc<Clip>,
    stop: mpsc::Receiver<()>,
    ready: mpsc::Sender<Result<(), String>>,
    finished: Box<dyn FnOnce() + Send>,
) {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let opened = (|| -> Result<(cpal::Stream, Arc<std::sync::atomic::AtomicBool>), String> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or_else(|| "No sound output device is available.".to_string())?;
        let supported = device
            .default_output_config()
            .map_err(|error| format!("The sound device cannot play. {error}"))?;
        let format = supported.sample_format();
        let config: cpal::StreamConfig = supported.into();
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stream = match format {
            cpal::SampleFormat::F32 => build::<f32>(&device, &config, clip.clone(), done.clone()),
            cpal::SampleFormat::I16 => build::<i16>(&device, &config, clip.clone(), done.clone()),
            cpal::SampleFormat::U16 => build::<u16>(&device, &config, clip.clone(), done.clone()),
            cpal::SampleFormat::I32 => build::<i32>(&device, &config, clip.clone(), done.clone()),
            other => Err(format!(
                "The sound device's format {other:?} is not supported."
            )),
        }?;
        stream
            .play()
            .map_err(|error| format!("The clip could not be played. {error}"))?;
        Ok((stream, done))
    })();
    let (stream, done) = match opened {
        Ok(opened) => opened,
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    let _ = ready.send(Ok(()));
    let ended = loop {
        match stop.recv_timeout(Duration::from_millis(50)) {
            // Asked to stop, or the player was dropped.
            Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => break false,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if done.load(std::sync::atomic::Ordering::SeqCst) {
                    break true;
                }
            }
        }
    };
    drop(stream);
    if ended {
        finished();
    }
}

fn build<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    clip: Arc<Clip>,
    done: Arc<std::sync::atomic::AtomicBool>,
) -> Result<cpal::Stream, String>
where
    T: cpal::SizedSample + cpal::FromSample<f32>,
{
    use cpal::traits::DeviceTrait;
    let channels = usize::from(config.channels.max(1));
    let rate = config.sample_rate.0;
    let mut frame: u64 = 0;
    let failed = done.clone();
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _| {
                for out in data.chunks_mut(channels) {
                    let mut any = false;
                    for (channel, sample) in out.iter_mut().enumerate() {
                        let value = clip.sample_at(frame, rate, channel);
                        any |= value.is_some();
                        *sample = T::from_sample(value.unwrap_or(0.0));
                    }
                    if !any {
                        done.store(true, std::sync::atomic::Ordering::SeqCst);
                    }
                    frame += 1;
                }
            },
            move |error| {
                log::warn!("The clip's sound stream failed: {error}");
                // As today's `onerror`: the row goes back to Play.
                failed.store(true, std::sync::atomic::Ordering::SeqCst);
            },
            None,
        )
        .map_err(|error| format!("The clip could not be played. {error}"))
}

/// A WAV file's bytes: `seconds` of a quiet 440 Hz tone at 16 kHz, mono,
/// 16-bit (what the engine saves). For the fixtures and the tests.
pub fn tone_wav(seconds: f32) -> Vec<u8> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 16_000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut bytes = std::io::Cursor::new(Vec::new());
    {
        let mut writer = hound::WavWriter::new(&mut bytes, spec).expect("a WAV writer");
        let count = (seconds * 16_000.0) as usize;
        for i in 0..count {
            let t = i as f32 / 16_000.0;
            let value = (t * 440.0 * std::f32::consts::TAU).sin() * 0.1;
            writer
                .write_sample((value * f32::from(i16::MAX)) as i16)
                .expect("a sample");
        }
        writer.finalize().expect("a finished WAV");
    }
    bytes.into_inner()
}
