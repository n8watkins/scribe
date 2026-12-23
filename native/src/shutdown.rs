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

use scribe_desktop::start::StartRecord;

/// How long the shell waits for the engine to shut down before it carries on
/// exiting. The shutdown normally takes a few milliseconds: it writes one
/// file, closes a loopback server and stops the speech engine processes.
pub const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);

/// How long a quit waits for the work the pages started (a GitHub backup,
/// a disconnect, a settings save, a confirmed delete) to end before the
/// engine stops. As long as the engine's own shutdown may take, so a quit
/// never takes more than twice that, with nothing on screen meanwhile.
/// Today's app waits for none of it: its tasks are cut off when the process
/// ends, after `Core::shutdown`.
pub const QUIT_WAIT: Duration = Duration::from_secs(5);

/// How long this quit waits for the pages' work: [`QUIT_WAIT`], or none at
/// all when the Windows session is ending (a sign-out, a shutdown, an
/// installer's Restart Manager close). Windows or the installer ends the
/// process soon after asking, and the engine must have stopped by then, as
/// it did before the quit waited for anything; a sign-in waiting for the
/// user is still canceled ([`QuitWait::wait_until`] with a deadline already
/// passed).
pub fn quit_wait(session_ending: bool) -> Duration {
    if session_ending {
        Duration::ZERO
    } else {
        QUIT_WAIT
    }
}

/// Work a page started on a thread of its own that holds the engine and may
/// be using it (its database, the credential store) when the shell quits.
/// Only the quit waits for it: closing a page or the window never does.
pub trait QuitWait {
    /// Lets the work end, or waits for it, until `deadline`; what still
    /// runs then, by kind ("a GitHub backup"), never by a path, a token or
    /// a repository.
    fn wait_until(&self, deadline: Instant) -> Vec<&'static str>;
}

/// Two kinds of work, waited for together: the first is told of the quit
/// first, and both run on meanwhile.
impl<A: QuitWait, B: QuitWait> QuitWait for (Arc<A>, B) {
    fn wait_until(&self, deadline: Instant) -> Vec<&'static str> {
        let mut left = self.0.wait_until(deadline);
        left.extend(self.1.wait_until(deadline));
        left
    }
}

impl QuitWait for crate::pages::history::outstanding::Outstanding {
    fn wait_until(&self, deadline: Instant) -> Vec<&'static str> {
        self.wait_until(deadline)
    }
}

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

    /// The quit's shutdown: first the pages' `work` is waited for, all of it
    /// together at most `wait` (the shell passes [`QUIT_WAIT`]), with one
    /// log line naming what still ran by kind; then [`Self::run`].
    pub fn run_after(&self, work: &[&dyn QuitWait], wait: Duration, reason: &str) -> Outcome {
        let pending = self
            .0
            .work
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some();
        if pending {
            let deadline = Instant::now() + wait;
            let left: Vec<&str> = work
                .iter()
                .flat_map(|work| work.wait_until(deadline))
                .collect();
            if !left.is_empty() {
                log::warn!(
                    "Quitting without waiting longer for {}: still running after {} ms",
                    left.join(", "),
                    wait.as_millis()
                );
            }
        }
        self.run(reason)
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

/// How the shell's run ended, before the engine was stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunEnd {
    /// Something asked the shell to exit with this code (a quit, the exit
    /// timer, a Restart Manager close, an update's exit): an end on purpose.
    Asked(i32),
    /// It failed with this code (the engine or the window did not start, a
    /// panic or an error ended the event loop): this start stays counted
    /// as one that never got healthy.
    Failed(i32),
}

/// What the shell does once the engine has stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterStop {
    /// Release the single-copy guard and exit with this code.
    Exit(i32),
    /// An update's setup did not start: release the guard and start this
    /// copy again in its place, as the Tauri shell does, so Scribe never
    /// stays stopped with no setup running.
    Restart,
}

/// The exit path's last step, after `EngineShutdown::run`: the Tauri
/// shell's `RunEvent::Exit` and `hand_off_to_setup`. `pending` is the
/// update's setup the engine handed over (`Updater::take_pending_install`,
/// taken before the engine stopped), started with `launch`
/// (`updates::launch_pending`) only when `updates` (`--updates`) is on;
/// `start` is this process's start record.
pub fn after_engine_stopped<P>(
    end: RunEnd,
    pending: Option<P>,
    updates: bool,
    start: &StartRecord,
    launch: impl FnOnce(P) -> Result<(), String>,
) -> AfterStop {
    let code = match end {
        RunEnd::Failed(code) => {
            if pending.is_some() {
                log::warn!(
                    "An update's setup was pending when the shell failed; it was not started"
                );
            }
            return AfterStop::Exit(code);
        }
        RunEnd::Asked(code) => code,
    };
    let Some(pending) = pending else {
        start.ended_on_purpose();
        return AfterStop::Exit(code);
    };
    if !updates {
        // The Install button can still hand one over; nothing runs it.
        log::error!(
            "An update's setup was pending; updates are off in this copy (start it with --updates), so none was started"
        );
        start.ended_on_purpose();
        return AfterStop::Exit(if code == 0 { 1 } else { code });
    }
    match launch(pending) {
        Ok(()) => {
            start.handed_to_installer();
            AfterStop::Exit(0)
        }
        Err(error) => {
            log::error!(
                "Update install (native): the setup did not start ({error}); starting Scribe again"
            );
            start.ended_on_purpose();
            AfterStop::Restart
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    /// A start record counting in a temporary folder, after one failed
    /// start, so a test can see whether this one was taken back (count 1),
    /// reset (0) or left counted (2).
    fn counted_start(dir: &std::path::Path) -> StartRecord {
        let _ = std::fs::remove_file(dir.join(scribe_core::updates::START_COUNT_FILE));
        StartRecord::new().begin_in(dir);
        let start = StartRecord::new();
        assert_eq!(start.begin_in(dir), 1);
        start
    }

    fn count(dir: &std::path::Path) -> String {
        std::fs::read_to_string(dir.join(scribe_core::updates::START_COUNT_FILE))
            .unwrap()
            .trim()
            .to_string()
    }

    #[test]
    fn a_quit_is_an_end_on_purpose() {
        let dir = tempfile::tempdir().unwrap();
        let start = counted_start(dir.path());
        let after = after_engine_stopped(RunEnd::Asked(0), None::<()>, true, &start, |()| {
            panic!("nothing to launch")
        });
        assert_eq!(after, AfterStop::Exit(0));
        assert_eq!(count(dir.path()), "1");
    }

    #[test]
    fn a_failed_run_stays_counted() {
        let dir = tempfile::tempdir().unwrap();
        let start = counted_start(dir.path());
        let launched = std::cell::Cell::new(false);
        let after = after_engine_stopped(RunEnd::Failed(101), Some(()), true, &start, |()| {
            launched.set(true);
            Ok(())
        });
        assert_eq!(after, AfterStop::Exit(101));
        assert!(!launched.get());
        assert!(start.counting());
        assert_eq!(count(dir.path()), "2");
    }

    #[test]
    fn an_update_starts_its_setup_only_with_updates_on() {
        let dir = tempfile::tempdir().unwrap();
        // Off: never launched, and the exit says it failed.
        let start = counted_start(dir.path());
        let after = after_engine_stopped(
            RunEnd::Asked(scribe_core::updates::UPDATE_EXIT_CODE),
            Some("setup"),
            false,
            &start,
            |_| panic!("a test copy must never start a setup"),
        );
        assert_eq!(
            after,
            AfterStop::Exit(scribe_core::updates::UPDATE_EXIT_CODE)
        );
        assert_eq!(count(dir.path()), "1");
        let start = counted_start(dir.path());
        assert_eq!(
            after_engine_stopped(RunEnd::Asked(0), Some("setup"), false, &start, |_| {
                panic!("a test copy must never start a setup")
            }),
            AfterStop::Exit(1)
        );

        // On: launched, the count reset, and the shell exits at once.
        let start = counted_start(dir.path());
        let launched = std::cell::RefCell::new(Vec::new());
        let after = after_engine_stopped(
            RunEnd::Asked(scribe_core::updates::UPDATE_EXIT_CODE),
            Some("setup"),
            true,
            &start,
            |setup| {
                launched.borrow_mut().push(setup);
                Ok(())
            },
        );
        assert_eq!(after, AfterStop::Exit(0));
        assert_eq!(*launched.borrow(), ["setup"]);
        assert_eq!(count(dir.path()), "0");
    }

    #[test]
    fn a_setup_that_does_not_start_restarts_scribe() {
        let dir = tempfile::tempdir().unwrap();
        let start = counted_start(dir.path());
        let after = after_engine_stopped(
            RunEnd::Asked(scribe_core::updates::UPDATE_EXIT_CODE),
            Some("setup"),
            true,
            &start,
            |_| Err("the setup is gone".into()),
        );
        assert_eq!(after, AfterStop::Restart);
        // Taken back: the restart is a start of its own.
        assert!(!start.counting());
        assert_eq!(count(dir.path()), "1");
    }

    #[test]
    fn the_end_of_the_session_waits_for_no_page_work() {
        assert_eq!(quit_wait(false), QUIT_WAIT);
        assert_eq!(quit_wait(true), Duration::ZERO);
    }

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
