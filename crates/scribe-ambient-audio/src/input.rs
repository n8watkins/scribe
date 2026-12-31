//! Where sound comes from: a microphone ([`crate::microphone`]), or a test.

use std::{
    fmt,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};

use crossbeam_channel::{unbounded, Receiver, Sender};

use crate::time::{Clock, Now};

/// Something that can be opened to hear the room.
pub trait Input: Send {
    /// Opens it. From then on its sound goes to `sink`, until the returned
    /// value is dropped: dropping it must really close the microphone, and
    /// nothing may reach the sink afterwards.
    fn open(&mut self, sink: Sink) -> Result<OpenInput, InputError>;

    /// Whether the system says the microphone is muted; `None` when it can't
    /// be told. Asked only while nothing but digital silence arrives.
    fn muted(&self) -> Option<bool> {
        None
    }

    /// Whether digital silence is what there really was to hear. A microphone
    /// is never that quiet, so from one it means that it is muted, and the
    /// listener reports a gap. A program that plays nothing is.
    fn silence_is_real(&self) -> bool {
        false
    }
}

/// An open input. Dropping `stream` closes it.
pub struct OpenInput {
    /// Samples a second it delivers, in one channel.
    pub rate: u32,
    pub stream: Box<dyn Send>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputError(pub String);

impl fmt::Display for InputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for InputError {}

pub(crate) enum Message {
    Sound {
        samples: Vec<f32>,
        /// When the last of them was heard.
        heard: Now,
    },
    Failed(InputError),
}

/// Samples that may wait: 30 seconds at 48 kHz, or 6 MB. The disk may hang
/// for that long before sound is lost.
const LONGEST_QUEUE: usize = 48_000 * 30;

/// Takes an input's sound. Neither method ever blocks, so both may be called
/// from an audio callback.
#[derive(Clone)]
pub struct Sink {
    messages: Sender<Message>,
    waiting: Arc<AtomicUsize>,
    clock: Arc<dyn Clock>,
}

impl Sink {
    /// More sound, mono, whose last sample was heard `ago`. When too much is
    /// waiting already it is dropped, and the listener reports the gap.
    pub fn sound(&self, samples: Vec<f32>, ago: Duration) {
        if samples.is_empty() || self.waiting.load(Ordering::Relaxed) > LONGEST_QUEUE {
            return;
        }
        self.waiting.fetch_add(samples.len(), Ordering::Relaxed);
        let now = self.clock.now();
        let heard = Now {
            time: crate::Time(now.time.0 - ago.as_micros() as i64),
            steady: now.steady.saturating_sub(ago),
        };
        let _ = self.messages.send(Message::Sound { samples, heard });
    }

    /// The input stopped working, for example because it was unplugged.
    pub fn failed(&self, error: InputError) {
        let _ = self.messages.send(Message::Failed(error));
    }
}

/// The other end of a [`Sink`].
pub(crate) struct Source {
    messages: Receiver<Message>,
    waiting: Arc<AtomicUsize>,
}

impl Source {
    /// Samples that arrived and weren't taken yet.
    pub fn waiting(&self) -> usize {
        self.waiting.load(Ordering::Relaxed)
    }

    pub fn next(&self) -> Option<Message> {
        let message = self.messages.try_recv().ok()?;
        if let Message::Sound { samples, .. } = &message {
            self.waiting.fetch_sub(samples.len(), Ordering::Relaxed);
        }
        Some(message)
    }
}

pub(crate) fn sink(clock: Arc<dyn Clock>) -> (Sink, Source) {
    let (sender, messages) = unbounded();
    let waiting = Arc::new(AtomicUsize::new(0));
    (
        Sink {
            messages: sender,
            waiting: Arc::clone(&waiting),
            clock,
        },
        Source { messages, waiting },
    )
}
