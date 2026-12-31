//! The sound side of all-day listening: a microphone's stream becomes saved
//! phrases. The plan is in `docs/ROADMAP.md`, under "Listening on Windows".
//! `scribe-ambient` joins it with the database.
//!
//! ```text
//! Input (microphone.rs) -> Listener -> 16 kHz (resample.rs)
//!     -> Cutter + Detector -> Saver (phrase.rs) -> audio/<day>/<start>-<id>.opus
//! ```
//!
//! - [`Service`] runs a [`Listener`] on its own thread and hands out
//!   [`Event`]s: phrases, gaps with their reason, and what the microphone is
//!   doing. They are plain data for the database; this crate knows no
//!   database.
//! - [`recover`] finds what a crash left behind, before listening starts.
//! - [`read_phrase`] gives a phrase's sound back, for the speech engine or to
//!   play, and [`export_wav`] joins phrases.
//! - [`OneSentence`] hears one sentence and keeps it in memory, for the room
//!   test of the setup.
//! - [`Call`] records both sides of a PC call: two listeners with one clock,
//!   for the microphone and [`call_sound`]. The design is in `docs/CALLS.md`.

mod call;
pub mod call_sound;
mod cutter;
mod detector;
mod disk;
mod export;
mod filler;
mod input;
mod listener;
pub mod microphone;
mod ogg;
mod opus_file;
mod phrase;
mod resample;
mod sentence;
mod service;
mod time;

pub use call::{recover_call, side_folder, Agreed, Call, Side, Sides, Track};
pub use cutter::{Cut, Cutter, Ended, Rules, Why};
pub use detector::{Detector, ModelError, Scorer, WINDOW};
pub use disk::{Disk, DiskFile, RealDisk, Space};
pub use export::{export_wav, Exported, Part, LONGEST_SILENCE};
pub use filler::Filler;
pub use input::{Input, InputError, OpenInput, Sink};
pub use listener::{Event, Gap, Listener, Reason, State};
pub use opus_file::{read_phrase, For, Sound};
pub use phrase::{recover, voice_in, EndedBy, Phrase};
pub use sentence::{OneSentence, Sentence};
pub use service::{Service, ServiceError};
pub use time::{Clock, Now, SystemClock, Time};

/// Samples a second, everywhere behind the resampler.
pub const RATE: u32 = 16_000;
