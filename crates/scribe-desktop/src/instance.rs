//! The single-copy guard, replacing `tauri-plugin-single-instance` 2.5.5.
//!
//! [`acquire`] runs first thing in the shell's `run()`, right after the log
//! starts. The first copy keeps the returned [`Guard`] for the life of the
//! process and gets every later launch's command line through the callback; a
//! later copy hands its command line to the first one and gets
//! [`Acquired::Forwarded`], on which the shell returns before anything else
//! is built.
//!
//! Every name and message format is the plugin's, so a copy on this code and
//! a copy on the plugin (an older release that is still running, or one that
//! starts after an update) recognize each other, and `Scribe toggle` reaches
//! the running copy whichever version it is. The platform files say which
//! plugin source lines each one was copied from:
//!
//! - Windows (`instance/windows.rs`): a named mutex and a hidden window that
//!   receives `WM_COPYDATA`;
//! - Linux (`instance/linux.rs`): a D-Bus name and one method;
//! - macOS (`instance/socket.rs`): a Unix socket in `/tmp`.
//!
//! The guard fails open, as the plugin does: when the system cannot answer (the
//! mutex cannot be created, there is no session bus, the socket cannot be
//! bound), it logs why and runs this copy as the first one. A guard that failed
//! closed would keep Scribe from starting at all.
//!
//! Scribe and Scribe Dev have different identifiers, so they never meet.

#[cfg(all(unix, not(target_os = "linux")))]
use self::socket as platform;
#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(windows)]
use windows as platform;

#[cfg(target_os = "linux")]
mod linux;
// The Unix socket guard is macOS's. Linux builds it for its tests only, so the
// byte format and the stale-socket handling run on the Linux CI job too.
#[cfg(any(all(unix, not(target_os = "linux")), all(test, unix)))]
mod socket;
#[cfg(windows)]
mod windows;

// Launches that arrive before the shell is ready wait here (both shells).
mod gate;
pub use gate::{LaunchGate, MAX_HELD};

/// What a later copy of Scribe was started with, as the first copy receives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecondLaunch {
    /// The command line as `std::env::args_os` gave it (the program first),
    /// with anything that is not valid Unicode replaced by U+FFFD.
    pub args: Vec<String>,
    /// The later copy's working directory (empty when it had none).
    pub cwd: String,
}

impl SecondLaunch {
    /// This process's own command line and working directory.
    pub fn current() -> Self {
        Self {
            args: std::env::args_os()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect(),
            cwd: std::env::current_dir()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
        }
    }
}

/// The result of [`acquire`].
#[must_use = "dropping the guard releases the single-copy lock"]
pub enum Acquired {
    /// This is the first copy. Keep the guard until the process ends.
    First(Guard),
    /// Another copy is running and got this one's command line. Return at once.
    Forwarded,
    /// Another copy is running, but this one's command line did not reach it
    /// (the reason is given). Do not start beside it: log the reason and exit
    /// with a failure, so a `Scribe toggle` key binding is not told it worked.
    ForwardFailed(String),
}

/// The single-copy lock, released when it is dropped (a normal exit; the
/// system also releases it when the process ends in any other way).
#[must_use = "dropping the guard releases the single-copy lock"]
pub struct Guard {
    _lock: Option<platform::Lock>,
}

impl Guard {
    fn new(lock: Option<platform::Lock>) -> Self {
        Self { _lock: lock }
    }

    /// Whether this copy really holds the lock: false when the system could
    /// not answer and this copy runs unguarded (see the module docs).
    pub fn is_locked(&self) -> bool {
        self._lock.is_some()
    }
}

/// Claims the single-copy lock for `identifier` (the app identifier, such as
/// `com.natkins.scribe`) or forwards this process's command line to the copy
/// that holds it.
///
/// `on_second` runs for every later launch, on the guard's own thread, never
/// on the caller's. It should return quickly: on Windows the later copy waits
/// for it for up to ten seconds.
pub fn acquire(identifier: &str, on_second: impl Fn(SecondLaunch) + Send + 'static) -> Acquired {
    acquire_forwarding(identifier, on_second, &SecondLaunch::current())
}

/// [`acquire`] with the command line a later copy would forward given, so
/// tests can send arguments of their choosing.
pub fn acquire_forwarding(
    identifier: &str,
    on_second: impl Fn(SecondLaunch) + Send + 'static,
    this_launch: &SecondLaunch,
) -> Acquired {
    match platform::claim(identifier, Box::new(on_second), this_launch) {
        Claim::First(lock) => Acquired::First(Guard::new(Some(lock))),
        Claim::Unavailable => Acquired::First(Guard::new(None)),
        Claim::Forwarded => Acquired::Forwarded,
        Claim::ForwardFailed(reason) => Acquired::ForwardFailed(reason),
    }
}

/// The callback as the platform files hold it: called one launch at a time.
pub(crate) type Callback = Box<dyn Fn(SecondLaunch) + Send>;

/// What a platform's claim came to.
pub(crate) enum Claim<L> {
    /// This is the first copy, holding the lock.
    First(L),
    /// The system could not answer; this copy runs as the first one without a
    /// lock (the reason is logged).
    Unavailable,
    /// The command line went to the copy that holds the lock.
    Forwarded,
    /// A copy holds the lock but the command line did not reach it. (macOS's
    /// plugin-compatible socket protocol has no such outcome: a connection
    /// that is accepted is a hand-over.)
    #[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
    ForwardFailed(String),
}

/// Runs the callback for one forwarded launch, so a panic in the shell's
/// handler cannot take the guard's thread (and with it the lock) down.
pub(crate) fn deliver(on_second: &Callback, launch: SecondLaunch) {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| on_second(launch)));
    if result.is_err() {
        log::error!("The handler for a second launch panicked");
    }
}

/// Tests that start a child process (which inherits every open file for an
/// instant between fork and exec) and tests that need a socket nobody listens
/// on take this lock, so a child can never be holding a dead copy's listener
/// while a test connects to it.
#[cfg(all(test, unix))]
pub(crate) static CHILD_PROCESS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_launch_has_the_program_first() {
        let launch = SecondLaunch::current();
        assert!(!launch.args.is_empty());
    }
}
