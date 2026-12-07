//! The engine's shutdown, run at most once and waited for at most a set
//! time, so a stuck part can never hang the quit.
//!
//! The same rule as the Tauri shell's `engine_shutdown.rs`, without Tauri's
//! resource table: the native shell has one exit path (`main.rs`), which
//! runs it before the process ends.
#![forbid(unsafe_code)]

use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, Instant};

/// How long the shell waits for the engine to shut down before it carries on
/// exiting. The shutdown normally takes a few milliseconds: it writes one
/// file, closes a loopback server and stops the speech engine processes.
pub const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);

type Work = Box<dyn FnOnce() + Send>;

/// The engine's shutdown. Clones share it.
#[derive(Clone)]
pub struct EngineShutdown(Arc<Inner>);

struct Inner {
    work: Mutex<Option<Work>>,
    timeout: Duration,
}

/// What [`EngineShutdown::run`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The shutdown ran and finished in time.
    Finished,
    /// The shutdown did not finish in time; the shell carried on without it.
    TimedOut,
    /// The shutdown panicked, or its thread could not start.
    Failed,
    /// An earlier call already ran it.
    AlreadyRun,
}

impl EngineShutdown {
    /// `work` is the shutdown itself (`Core::shutdown`), waited for at most
    /// [`SHUTDOWN_TIMEOUT`].
    pub fn new(work: impl FnOnce() + Send + 'static) -> Self {
        Self::with_timeout(SHUTDOWN_TIMEOUT, work)
    }

    pub fn with_timeout(timeout: Duration, work: impl FnOnce() + Send + 'static) -> Self {
        Self(Arc::new(Inner {
            work: Mutex::new(Some(Box::new(work))),
            timeout,
        }))
    }

    /// Runs the shutdown on its own thread unless it already ran, and waits
    /// for it at most the timeout. `reason` says in the log why the shell is
    /// ending.
    pub fn run(&self, reason: &str) -> Outcome {
        let Some(work) = self
            .0
            .work
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        else {
            return Outcome::AlreadyRun;
        };
        log::info!("Shutting down the engine: {reason}");
        let started = Instant::now();
        let (done, finished) = mpsc::channel();
        let spawned = thread::Builder::new()
            .name("engine-shutdown".into())
            .spawn(move || {
                work();
                let _ = done.send(());
            });
        if let Err(error) = spawned {
            log::error!("Could not start the engine shutdown: {error}");
            return Outcome::Failed;
        }
        match finished.recv_timeout(self.0.timeout) {
            Ok(()) => {
                log::info!(
                    "The engine shut down in {} ms",
                    started.elapsed().as_millis()
                );
                Outcome::Finished
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                log::warn!(
                    "The engine did not shut down within {} ms; exiting without waiting",
                    self.0.timeout.as_millis()
                );
                Outcome::TimedOut
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                log::error!("The engine shutdown panicked");
                Outcome::Failed
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn it_runs_once() {
        let runs = Arc::new(AtomicUsize::new(0));
        let counted = runs.clone();
        let shutdown = EngineShutdown::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        });
        assert_eq!(shutdown.run("test"), Outcome::Finished);
        assert_eq!(shutdown.clone().run("test"), Outcome::AlreadyRun);
        assert_eq!(runs.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_stuck_shutdown_does_not_hang_the_exit() {
        let (release, held) = mpsc::channel::<()>();
        let shutdown = EngineShutdown::with_timeout(Duration::from_millis(50), move || {
            let _ = held.recv();
        });
        assert_eq!(shutdown.run("test"), Outcome::TimedOut);
        drop(release);
    }

    #[test]
    fn a_panicking_shutdown_is_reported() {
        let shutdown = EngineShutdown::new(|| panic!("on purpose"));
        assert_eq!(shutdown.run("test"), Outcome::Failed);
    }
}
