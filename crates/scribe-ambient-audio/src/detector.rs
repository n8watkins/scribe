//! The Silero voice detector, run inside the process.
//!
//! Dictation starts whisper.cpp's `whisper-vad-speech-segments` once per
//! recording. All-day listening needs a score every 32 ms, so the network
//! runs here instead, from the same model file
//! (`app/src-tauri/resources/models/ggml-silero-v5.1.2.bin`).
//!
//! It is plain Rust with no library: the network is small (a spectrum, four
//! convolutions, one LSTM of 128, about 0.7 million multiplications a
//! window), and an inference runtime would add megabytes and a second model
//! file for it.
//!
//! The arithmetic follows whisper.cpp v1.9.1 (`whisper_vad_build_graph`), not
//! Silero's own Python: a window is 512 samples with nothing of the window
//! before it, mirrored by 64 samples at both ends. One thing differs:
//! whisper.cpp rounds what goes into its convolutions to 16-bit floats, and
//! this doesn't. `tests/detector.rs` compares the two on the repo's clips.

use std::{fmt, path::Path, sync::Arc};

/// Samples (16 kHz) in one window: 32 ms.
pub const WINDOW: usize = 512;

/// Scores windows of sound. [`Detector`] is the real one; tests script others.
pub trait Scorer: Send {
    /// How sure it is of a voice in `window`, 0 to 1. Windows must come in
    /// order: the score depends on the ones before.
    fn score(&mut self, window: &[f32; WINDOW]) -> f32;
    /// Forgets everything heard so far, for a new stretch of sound.
    fn reset(&mut self);
}

const HIDDEN: usize = 128;
const MIRRORED: usize = 64;
const STFT_LENGTH: usize = 256;
const STFT_STEP: usize = 128;
const STFT_FRAMES: usize = (WINDOW + 2 * MIRRORED - STFT_LENGTH) / STFT_STEP + 1;
const BINS: usize = STFT_LENGTH / 2 + 1;
/// The convolutions: channels in, channels out, step. Each looks at three
/// frames, with one frame of zeros on both sides.
const LAYERS: [(usize, usize, usize); 4] =
    [(BINS, 128, 1), (128, 64, 2), (64, 64, 2), (64, 128, 1)];

/// Why a model file could not be used.
#[derive(Debug)]
pub enum ModelError {
    Read(std::io::Error),
    /// Not the model this code runs, with what was wrong.
    Format(String),
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ModelError::Read(error) => write!(f, "the voice detector model can't be read: {error}"),
            ModelError::Format(what) => write!(f, "the voice detector model is not usable: {what}"),
        }
    }
}

impl std::error::Error for ModelError {}

/// The model's numbers, shared by every [`Detector`] made from one file.
struct Weights {
    /// `[2 * BINS][STFT_LENGTH]`: cosines, then sines, times the window.
    stft: Vec<f32>,
    /// `[out][3][in]`: turned from the file's `[out][in][3]`, so that one
    /// frame of the input is multiplied with numbers that lie side by side.
    layers: [Vec<f32>; 4],
    layer_bias: [Vec<f32>; 4],
    /// `[4 * HIDDEN][HIDDEN]`: the input, forget, cell and output gates.
    lstm_input: Vec<f32>,
    lstm_hidden: Vec<f32>,
    /// The file's two biases of the gates, added up.
    lstm_bias: Vec<f32>,
    last: Vec<f32>,
    last_bias: f32,
}

/// The voice detector and what it remembers of the sound so far.
pub struct Detector {
    weights: Arc<Weights>,
    hidden: [f32; HIDDEN],
    cell: [f32; HIDDEN],
    /// Between two layers: frame after frame.
    from: Vec<f32>,
    to: Vec<f32>,
}

impl Detector {
    /// Loads `ggml-silero-v5.1.2.bin`.
    pub fn from_file(path: &Path) -> Result<Self, ModelError> {
        Self::from_bytes(&std::fs::read(path).map_err(ModelError::Read)?)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, ModelError> {
        Ok(Self::with(Arc::new(Weights::parse(bytes)?)))
    }

    /// Another detector on the same numbers, with nothing heard yet.
    pub fn fresh(&self) -> Self {
        Self::with(Arc::clone(&self.weights))
    }

    fn with(weights: Arc<Weights>) -> Self {
        Self {
            weights,
            hidden: [0.0; HIDDEN],
            cell: [0.0; HIDDEN],
            from: Vec::new(),
            to: Vec::new(),
        }
    }

    /// The scores of a whole clip, from a fresh start, as the shipped tool
    /// makes them: the last window is filled up with zeros.
    pub fn score_clip(&mut self, samples: &[f32]) -> Vec<f32> {
        self.reset();
        samples
            .chunks(WINDOW)
            .map(|chunk| {
                let mut window = [0.0; WINDOW];
                window[..chunk.len()].copy_from_slice(chunk);
                self.score(&window)
            })
            .collect()
    }

    /// The spectrum's sizes, frame after frame, into `self.from`.
    fn spectrum(&mut self, window: &[f32; WINDOW]) {
        let mut mirrored = [0.0_f32; WINDOW + 2 * MIRRORED];
        mirrored[MIRRORED..MIRRORED + WINDOW].copy_from_slice(window);
        for i in 1..=MIRRORED {
            mirrored[MIRRORED - i] = window[i];
            mirrored[MIRRORED + WINDOW - 1 + i] = window[WINDOW - 1 - i];
        }
        let (cosines, sines) = self.weights.stft.split_at(BINS * STFT_LENGTH);
        self.from.clear();
        for frame in 0..STFT_FRAMES {
            let sound = &mirrored[frame * STFT_STEP..][..STFT_LENGTH];
            let cosines = cosines.as_chunks::<STFT_LENGTH>().0;
            let sines = sines.as_chunks::<STFT_LENGTH>().0;
            let bins = cosines.iter().zip(sines);
            self.from.extend(bins.map(|(cosine, sine)| {
                let (re, im) = (dot(cosine, sound), dot(sine, sound));
                (re * re + im * im).sqrt()
            }));
        }
    }

    /// One convolution and its `max(0, x)`, from `self.from` to `self.from`.
    fn convolve(&mut self, layer: usize, frames: usize) -> usize {
        let (inputs, outputs, step) = LAYERS[layer];
        let frames_out = (frames - 1) / step + 1;
        self.to.clear();
        for frame in 0..frames_out {
            let middle = frame * step;
            let rows = self.weights.layers[layer].chunks_exact(3 * inputs);
            for (row, bias) in rows.zip(&self.weights.layer_bias[layer]) {
                let mut sum = *bias;
                for (at, weights) in row.chunks_exact(inputs).enumerate() {
                    // Frame `middle - 1 + at`; the ones outside are zeros.
                    if let Some(from) = (middle + at).checked_sub(1).filter(|f| *f < frames) {
                        sum += dot(weights, &self.from[from * inputs..][..inputs]);
                    }
                }
                self.to.push(sum.max(0.0));
            }
        }
        debug_assert_eq!(self.to.len(), frames_out * outputs);
        std::mem::swap(&mut self.from, &mut self.to);
        frames_out
    }
}

impl Scorer for Detector {
    fn score(&mut self, window: &[f32; WINDOW]) -> f32 {
        self.spectrum(window);
        let mut frames = STFT_FRAMES;
        for layer in 0..LAYERS.len() {
            frames = self.convolve(layer, frames);
        }
        let heard = &self.from[..HIDDEN];

        let weights = &self.weights;
        let mut gates = [0.0_f32; 4 * HIDDEN];
        for (i, gate) in gates.iter_mut().enumerate() {
            *gate = weights.lstm_bias[i]
                + dot(&weights.lstm_input[i * HIDDEN..][..HIDDEN], heard)
                + dot(&weights.lstm_hidden[i * HIDDEN..][..HIDDEN], &self.hidden);
        }
        for i in 0..HIDDEN {
            let take = sigmoid(gates[i]);
            let keep = sigmoid(gates[HIDDEN + i]);
            let new = gates[2 * HIDDEN + i].tanh();
            let show = sigmoid(gates[3 * HIDDEN + i]);
            self.cell[i] = keep * self.cell[i] + take * new;
            self.hidden[i] = show * self.cell[i].tanh();
        }
        let sum: f32 = weights
            .last
            .iter()
            .zip(&self.hidden)
            .map(|(weight, hidden)| weight * hidden.max(0.0))
            .sum();
        sigmoid(sum + weights.last_bias)
    }

    fn reset(&mut self) {
        self.hidden = [0.0; HIDDEN];
        self.cell = [0.0; HIDDEN];
    }
}

fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

/// The sum of the products, eight at a time so the compiler can use the
/// processor's vector instructions (a plain loop must add in order).
fn dot(a: &[f32], b: &[f32]) -> f32 {
    const LANES: usize = 8;
    let mut sums = [0.0_f32; LANES];
    let (a_lanes, a_rest) = a.as_chunks::<LANES>();
    let (b_lanes, b_rest) = b.as_chunks::<LANES>();
    let rest: f32 = a_rest.iter().zip(b_rest).map(|(a, b)| a * b).sum();
    for (a, b) in a_lanes.iter().zip(b_lanes) {
        for lane in 0..LANES {
            sums[lane] += a[lane] * b[lane];
        }
    }
    sums.iter().sum::<f32>() + rest
}

impl Weights {
    fn parse(bytes: &[u8]) -> Result<Self, ModelError> {
        let mut file = Reader { bytes };
        if file.u32()? != 0x6767_6d6c {
            return Err(bad("it is not a ggml file"));
        }
        let name_length = file.u32()? as usize;
        let name = file.text(name_length)?;
        let version = [file.u32()?, file.u32()?, file.u32()?];
        // Version 6 has another network under the same tensor names.
        if !name.starts_with("silero") || version[0] != 5 {
            return Err(bad(format!("it is {name} {version:?}, not Silero 5")));
        }
        // The window's length and the samples before it (which whisper.cpp
        // reads and doesn't use).
        let window = file.u32()? as usize;
        file.u32()?;
        let layers = file.u32()? as usize;
        if window != WINDOW || layers != LAYERS.len() {
            return Err(bad(format!("{layers} layers on windows of {window}")));
        }
        // Three sizes per layer and four of the rest: every tensor below is
        // checked against its own expected size instead.
        for _ in 0..layers * 3 + 4 {
            file.u32()?;
        }

        let mut tensors = std::collections::HashMap::new();
        while !file.bytes.is_empty() {
            let dimensions = file.u32()? as usize;
            let name_length = file.u32()? as usize;
            let kind = file.u32()?;
            let mut length = 1_usize;
            for _ in 0..dimensions {
                length = length
                    .checked_mul(file.u32()? as usize)
                    .ok_or_else(|| bad("a tensor's size"))?;
            }
            let name = file.text(name_length)?;
            let values = match kind {
                0 => file
                    .take(
                        length
                            .checked_mul(4)
                            .ok_or_else(|| bad("a tensor's size"))?,
                    )?
                    .as_chunks()
                    .0
                    .iter()
                    .map(|bytes| f32::from_le_bytes(*bytes))
                    .collect(),
                1 => file
                    .take(
                        length
                            .checked_mul(2)
                            .ok_or_else(|| bad("a tensor's size"))?,
                    )?
                    .as_chunks()
                    .0
                    .iter()
                    .map(|bytes| half_to_f32(u16::from_le_bytes(*bytes)))
                    .collect::<Vec<f32>>(),
                kind => return Err(bad(format!("{name} has number type {kind}"))),
            };
            tensors.insert(name, values);
        }
        let mut tensor = |name: String, length: usize| -> Result<Vec<f32>, ModelError> {
            let values = tensors
                .remove(&name)
                .ok_or_else(|| bad(format!("{name} is missing")))?;
            if values.len() != length || !values.iter().all(|value| value.is_finite()) {
                return Err(bad(format!("{name} has {} numbers", values.len())));
            }
            Ok(values)
        };

        let stft = tensor(
            "_model.stft.forward_basis_buffer".into(),
            2 * BINS * STFT_LENGTH,
        )?;
        let mut layers: [Vec<f32>; 4] = Default::default();
        let mut layer_bias: [Vec<f32>; 4] = Default::default();
        for (layer, (inputs, outputs, _)) in LAYERS.into_iter().enumerate() {
            let name = format!("_model.encoder.{layer}.reparam_conv");
            let file_order = tensor(format!("{name}.weight"), outputs * inputs * 3)?;
            let mut turned = vec![0.0; file_order.len()];
            for (row, turned) in file_order
                .chunks_exact(inputs * 3)
                .zip(turned.chunks_exact_mut(inputs * 3))
            {
                for input in 0..inputs {
                    for at in 0..3 {
                        turned[at * inputs + input] = row[input * 3 + at];
                    }
                }
            }
            layers[layer] = turned;
            layer_bias[layer] = tensor(format!("{name}.bias"), outputs)?;
        }
        let gates = 4 * HIDDEN;
        let mut lstm_bias = tensor("_model.decoder.rnn.bias_ih".into(), gates)?;
        for (sum, bias) in lstm_bias
            .iter_mut()
            .zip(tensor("_model.decoder.rnn.bias_hh".into(), gates)?)
        {
            *sum += bias;
        }
        Ok(Self {
            stft,
            layers,
            layer_bias,
            lstm_input: tensor("_model.decoder.rnn.weight_ih".into(), gates * HIDDEN)?,
            lstm_hidden: tensor("_model.decoder.rnn.weight_hh".into(), gates * HIDDEN)?,
            lstm_bias,
            last: tensor("_model.decoder.decoder.2.weight".into(), HIDDEN)?,
            last_bias: tensor("_model.decoder.decoder.2.bias".into(), 1)?[0],
        })
    }
}

fn bad(what: impl Into<String>) -> ModelError {
    ModelError::Format(what.into())
}

struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, length: usize) -> Result<&'a [u8], ModelError> {
        if self.bytes.len() < length {
            return Err(bad("it ends too early"));
        }
        let (taken, rest) = self.bytes.split_at(length);
        self.bytes = rest;
        Ok(taken)
    }

    fn u32(&mut self) -> Result<u32, ModelError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn text(&mut self, length: usize) -> Result<String, ModelError> {
        Ok(String::from_utf8_lossy(self.take(length)?).into_owned())
    }
}

/// A 16-bit float (one sign bit, five of exponent, ten of fraction).
fn half_to_f32(half: u16) -> f32 {
    let sign = if half & 0x8000 == 0 { 1.0 } else { -1.0 };
    let exponent = i32::from((half >> 10) & 0x1f);
    let fraction = f32::from(half & 0x3ff);
    sign * match exponent {
        0 => fraction * 2.0_f32.powi(-24),
        0x1f if fraction == 0.0 => f32::INFINITY,
        0x1f => f32::NAN,
        _ => (1024.0 + fraction) * 2.0_f32.powi(exponent - 25),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sixteen_bit_floats_are_read_right() {
        for (half, value) in [
            (0x0000, 0.0),
            (0x3c00, 1.0),
            (0xc000, -2.0),
            (0x3555, 0.333_251_95),
            (0x7bff, 65_504.0),
            (0x0001, 5.960_464_5e-8),
            (0x03ff, 6.097_555e-5),
        ] {
            assert_eq!(half_to_f32(half), value, "{half:#x}");
        }
        assert!(half_to_f32(0x7c00).is_infinite());
        assert!(half_to_f32(0x7e00).is_nan());
    }

    #[test]
    fn a_file_that_is_not_the_model_is_refused() {
        let model = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../app/src-tauri/resources/models/ggml-silero-v5.1.2.bin"
        ))
        .unwrap();
        assert!(Detector::from_bytes(&model).is_ok());
        assert!(Detector::from_bytes(b"").is_err());
        assert!(Detector::from_bytes(b"RIFF1234WAVE").is_err());
        for length in [4, 40, 1_000, model.len() / 2, model.len() - 1] {
            assert!(Detector::from_bytes(&model[..length]).is_err(), "{length}");
        }
        assert!(Detector::from_file(Path::new("no such model")).is_err());
    }
}
