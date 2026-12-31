//! A real microphone, through cpal (WASAPI on Windows).
//!
//! It opens a stream of its own. Windows mixes for every program that listens
//! in shared mode, so dictation can record from the same microphone at the
//! same time, and neither notices the other.
//!
//! No test opens a microphone: CI machines have none. What is tested is the
//! part that needs none, mixing the channels and telling when sound was
//! heard. scribe-core has the same two in `audio.rs`; this crate doesn't
//! depend on it.

use std::{
    sync::atomic::{AtomicBool, Ordering},
    thread::{self, JoinHandle},
    time::Duration,
};

use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    FromSample, SampleFormat, SizedSample,
};
use crossbeam_channel::{bounded, Sender};

use crate::input::{Input, InputError, OpenInput, Sink};

type Pick = Box<dyn FnMut() -> Result<cpal::Device, InputError> + Send>;
type Muted = Box<dyn Fn() -> Option<bool> + Send>;

pub struct Microphone {
    pick: Pick,
    muted: Muted,
}

impl Microphone {
    /// `pick` chooses the device each time the microphone is opened, so a
    /// changed setting or a new default counts from then on. `muted` tells
    /// whether the system has it muted (scribe-core knows how to ask
    /// Windows).
    pub fn new(
        pick: impl FnMut() -> Result<cpal::Device, InputError> + Send + 'static,
        muted: impl Fn() -> Option<bool> + Send + 'static,
    ) -> Self {
        Self {
            pick: Box::new(pick),
            muted: Box::new(muted),
        }
    }
}

/// The microphone the system uses unless told otherwise.
pub fn default_device() -> Result<cpal::Device, InputError> {
    cpal::default_host()
        .default_input_device()
        .ok_or_else(|| InputError("there is no microphone".to_string()))
}

impl Input for Microphone {
    fn open(&mut self, sink: Sink) -> Result<OpenInput, InputError> {
        let device = (self.pick)()?;
        let config = device.default_input_config().map_err(failed)?;
        let rate = config.sample_rate().0;
        let stream = CaptureThread::start(device, config, sink)?;
        Ok(OpenInput {
            rate,
            stream: Box::new(stream),
        })
    }

    fn muted(&self) -> Option<bool> {
        (self.muted)()
    }
}

fn failed(error: impl std::fmt::Display) -> InputError {
    InputError(error.to_string())
}

/// cpal's streams can't move between threads, so one thread builds it, holds
/// it and drops it. Dropping this waits until the device is let go.
struct CaptureThread {
    stop: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl CaptureThread {
    fn start(
        device: cpal::Device,
        config: cpal::SupportedStreamConfig,
        sink: Sink,
    ) -> Result<Self, InputError> {
        let (stop, stopped) = bounded::<()>(0);
        let (ready, started) = bounded(1);
        let thread = thread::Builder::new()
            .name("scribe-ambient-microphone".to_string())
            .spawn(move || {
                let stream = build(&device, &config, sink)
                    .and_then(|stream| stream.play().map(|()| stream).map_err(failed));
                match stream {
                    Ok(stream) => {
                        let _ = ready.send(Ok(()));
                        // Until `stop` is dropped.
                        let _ = stopped.recv();
                        drop(stream);
                    }
                    Err(error) => {
                        let _ = ready.send(Err(error));
                    }
                }
            })
            .map_err(failed)?;
        let capture = Self {
            stop: Some(stop),
            thread: Some(thread),
        };
        match started.recv() {
            Ok(result) => result.map(|()| capture),
            Err(_) => Err(InputError("the capture thread ended".to_string())),
        }
    }
}

impl Drop for CaptureThread {
    fn drop(&mut self) {
        self.stop = None;
        if let Some(thread) = self.thread.take() {
            if thread.join().is_err() {
                log::error!("The microphone's thread panicked");
            }
        }
    }
}

fn build(
    device: &cpal::Device,
    config: &cpal::SupportedStreamConfig,
    sink: Sink,
) -> Result<cpal::Stream, InputError> {
    match config.sample_format() {
        SampleFormat::F32 => build_for::<f32>(device, config, sink),
        SampleFormat::F64 => build_for::<f64>(device, config, sink),
        SampleFormat::I8 => build_for::<i8>(device, config, sink),
        SampleFormat::I16 => build_for::<i16>(device, config, sink),
        SampleFormat::I32 => build_for::<i32>(device, config, sink),
        SampleFormat::I64 => build_for::<i64>(device, config, sink),
        SampleFormat::U8 => build_for::<u8>(device, config, sink),
        SampleFormat::U16 => build_for::<u16>(device, config, sink),
        SampleFormat::U32 => build_for::<u32>(device, config, sink),
        SampleFormat::U64 => build_for::<u64>(device, config, sink),
        other => Err(InputError(format!("it delivers {other}"))),
    }
}

fn build_for<T>(
    device: &cpal::Device,
    config: &cpal::SupportedStreamConfig,
    sink: Sink,
) -> Result<cpal::Stream, InputError>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let rate = config.sample_rate().0;
    let mut downmix = Downmix::new(usize::from(config.channels()));
    let errors = sink.clone();
    let told = AtomicBool::new(false);
    device
        .build_input_stream(
            &config.config(),
            move |data: &[T], info| {
                let mono = downmix.mix(data);
                let timestamp = info.timestamp();
                let first = timestamp.callback.duration_since(&timestamp.capture);
                let ago = last_heard_ago(first, mono.len(), rate);
                sink.sound(mono, ago);
            },
            move |error| {
                // A dead device can repeat itself.
                if !told.swap(true, Ordering::Relaxed) {
                    errors.failed(failed(error));
                }
            },
            None,
        )
        .map_err(failed)
}

/// How long ago the last sample of a buffer was heard, when its first was
/// heard `first` ago by the device's clock. A device whose clock says nothing
/// usable counts as heard just now.
fn last_heard_ago(first: Option<Duration>, samples: usize, rate: u32) -> Duration {
    /// No buffer is on its way for longer than this.
    const LONGEST: Duration = Duration::from_secs(1);
    let length = Duration::from_secs_f64(samples as f64 / f64::from(rate.max(1)));
    first
        .filter(|ago| *ago <= LONGEST)
        .map_or(Duration::ZERO, |ago| ago.saturating_sub(length))
}

/// Makes one channel of several: the average of those that carry sound. A
/// microphone on one input of an audio interface leaves the others silent,
/// and averaging those in would halve its level.
pub(crate) struct Downmix {
    /// The loudest buffer (RMS) of each channel so far.
    loudest: Vec<f32>,
}

/// A channel carries sound when its loudest buffer has at least this much of
/// the loudest channel's level (-20 dB).
const CARRIES_SOUND: f32 = 0.1;

impl Downmix {
    pub(crate) fn new(channels: usize) -> Self {
        Self {
            loudest: vec![0.0; channels.max(1)],
        }
    }

    pub(crate) fn mix<T: Copy>(&mut self, data: &[T]) -> Vec<f32>
    where
        f32: FromSample<T>,
    {
        let sample = |sample: &T| f32::from_sample_(*sample).clamp(-1.0, 1.0);
        let channels = self.loudest.len();
        if channels == 1 {
            return data.iter().map(sample).collect();
        }
        let frames = data.len().div_ceil(channels).max(1) as f32;
        for (channel, loudest) in self.loudest.iter_mut().enumerate() {
            let own = data.iter().skip(channel).step_by(channels);
            let power: f32 = own.map(|s| sample(s).powi(2)).sum();
            *loudest = loudest.max((power / frames).sqrt());
        }
        let level = self.loudest.iter().fold(0.0_f32, |a, b| a.max(*b)) * CARRIES_SOUND;
        let count = self.loudest.iter().filter(|l| **l >= level).count();
        data.chunks(channels)
            .map(|frame| {
                let carrying = frame
                    .iter()
                    .zip(&self.loudest)
                    .filter(|(_, l)| **l >= level);
                carrying.map(|(s, _)| sample(s)).sum::<f32>() / count.max(1) as f32
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_microphone_on_one_of_two_inputs_keeps_its_level() {
        let mut downmix = Downmix::new(2);
        let data: Vec<i16> = (0..200)
            .flat_map(|i| [if i % 2 == 0 { 16_384 } else { -16_384 }, 0])
            .collect();
        let mono = downmix.mix(&data);
        assert_eq!(mono.len(), 200);
        assert!((mono[0] - 0.5).abs() < 0.001 && (mono[1] + 0.5).abs() < 0.001);
    }

    #[test]
    fn both_sides_of_a_stereo_microphone_are_averaged() {
        let mut downmix = Downmix::new(2);
        assert_eq!(downmix.mix(&[0.5_f32, 0.25, -0.5, -0.25]), [0.375, -0.375]);
        // Digital silence is silence, not a division by zero.
        assert_eq!(Downmix::new(2).mix(&[0.0_f32; 4]), [0.0, 0.0]);
        // Unsigned samples have their middle at half.
        assert_eq!(Downmix::new(1).mix(&[128_u8, 0]), [0.0, -1.0]);
    }

    #[test]
    fn a_buffer_was_heard_when_the_device_says() {
        let ms = Duration::from_millis;
        assert_eq!(last_heard_ago(Some(ms(15)), 480, 48_000), ms(5));
        assert_eq!(last_heard_ago(Some(ms(5)), 480, 48_000), ms(0));
        assert_eq!(last_heard_ago(None, 480, 48_000), ms(0));
        assert_eq!(last_heard_ago(Some(ms(60_000)), 480, 48_000), ms(0));
    }
}
