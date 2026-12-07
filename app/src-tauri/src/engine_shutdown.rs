//! Shuts the engine down however Scribe ends through Tauri, not only on the
//! `RunEvent::Exit` a normal quit sends.
//!
//! An in-app update ends Scribe another way. On Windows, the stable build's
//! fallback updater (tauri-plugin-updater, used only when the native updater
//! cannot start a setup) calls its `on_before_exit` hook, which is `AppHandle::cleanup_before_exit`,
//! starts the installer and then calls `std::process::exit(0)`. No
//! `RunEvent::Exit` is sent, so without this the status file was never set
//! to Idle, `~/.scribe/control.json` stayed behind and the speech engine was
//! left for Windows to kill when the process ended. Tauri's restart and
//! failed-exit paths that skip the event call the same cleanup.
//!
//! That cleanup frees every resource in the app's resource table, so
//! [`shut_down_on_cleanup`] puts one there whose drop runs the shutdown. The
//! normal quit runs the same [`EngineShutdown`], which does its work once.

use std::{
    sync::{mpsc, Arc, Mutex, PoisonError},
    thread,
    time::{Duration, Instant},
};

use tauri::{Manager, Resource, ResourceId, Runtime};

/// How long Scribe waits for the engine to shut down before it carries on
/// exiting (or lets the installer start). The shutdown normally takes a few
/// milliseconds: it writes one file, closes a loopback server and stops the
/// speech engine processes.
pub const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);

type Work = Box<dyn FnOnce() + Send>;

/// The engine's shutdown, run at most once, waiting at most a set time.
/// Clones share it.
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
    /// The shutdown did not finish in time; Scribe carried on without it.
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
    /// for it at most the timeout, so a stuck part can never hang the quit
    /// or the update. `reason` says in the log why Scribe is ending.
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

/// Runs the shutdown when it is freed: by `cleanup_before_exit`, which
/// clears the app's resource table.
struct RunOnCleanup(EngineShutdown);

impl Resource for RunOnCleanup {}

impl Drop for RunOnCleanup {
    fn drop(&mut self) {
        self.0
            .run("Scribe is ending without a normal quit (an update installing, or a restart)");
    }
}

/// Makes Tauri's `cleanup_before_exit` run `shutdown`. Nothing else may
/// close the returned resource: that would shut the engine down.
pub fn shut_down_on_cleanup<R: Runtime>(
    app: &impl Manager<R>,
    shutdown: EngineShutdown,
) -> ResourceId {
    app.resources_table().add(RunOnCleanup(shutdown))
}
