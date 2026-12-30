//! The engine with its two threads.

use std::{
    io,
    ops::Deref,
    sync::Arc,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crossbeam_channel::{bounded, Receiver, RecvTimeoutError, Sender};

use crate::{
    engine::{Engine, Error, Parts},
    Hire,
};

/// How often what is due is looked at.
const WORK: Duration = Duration::from_millis(250);
/// How often a waiting phrase is looked for when there was none.
const LOOK: Duration = Duration::from_secs(1);
/// How long closing waits for the threads. A phrase being transcribed waits
/// for the next start when the speech engine does not stop.
const PATIENCE: Duration = Duration::from_secs(10);

/// The engine at work, until it is dropped: one thread does what is due and
/// one makes text. Everything else is on [`Engine`].
pub struct Running {
    engine: Arc<Engine>,
    /// Closed to end the threads.
    open: Option<Sender<()>>,
    threads: Vec<JoinHandle<()>>,
}

impl Running {
    pub fn start(parts: Parts, hire: Hire) -> Result<Self, Error> {
        let engine = Arc::new(Engine::open(parts, hire)?);
        let (open, closed) = bounded(0);
        let mut running = Self {
            engine,
            open: Some(open),
            threads: Vec::new(),
        };
        running
            .spawn("ambient-engine", closed.clone(), WORK, |engine| {
                engine.work();
                false
            })
            .map_err(Error::Listening)?;
        running
            .spawn("ambient-text", closed, LOOK, Engine::make_text)
            .map_err(Error::Listening)?;
        Ok(running)
    }

    /// Calls `what` until the engine closes, at once again when it says so.
    fn spawn(
        &mut self,
        name: &str,
        closed: Receiver<()>,
        every: Duration,
        what: impl Fn(&Engine) -> bool + Send + 'static,
    ) -> io::Result<()> {
        let engine = Arc::clone(&self.engine);
        let thread = thread::Builder::new()
            .name(name.to_string())
            .spawn(move || loop {
                let wait = if what(&engine) { Duration::ZERO } else { every };
                if closed.recv_timeout(wait) == Err(RecvTimeoutError::Disconnected) {
                    break;
                }
            })?;
        self.threads.push(thread);
        Ok(())
    }
}

impl Deref for Running {
    type Target = Engine;

    fn deref(&self) -> &Engine {
        &self.engine
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.open = None;
        // The microphone first: a thread below may take its time.
        self.engine.close();
        let until = Instant::now() + PATIENCE;
        while self.threads.iter().any(|thread| !thread.is_finished()) {
            if Instant::now() >= until {
                log::error!("All-day listening's threads did not end in time");
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
        for thread in self.threads.drain(..) {
            if thread.join().is_err() {
                log::error!("One of all-day listening's threads had panicked");
            }
        }
    }
}
