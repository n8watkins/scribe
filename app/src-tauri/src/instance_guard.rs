//! What the shell does around the single-copy guard
//! (`scribe_desktop::instance`): it hands the guard to Tauri, so Tauri's exit
//! clean-up releases it, and it holds launches that arrive before the app is
//! ready.

use scribe_desktop::instance::Guard;
use std::sync::Mutex;
use tauri::{Manager, Resource, ResourceId, Runtime};

/// The guard as a resource of the app, freed by `cleanup_before_exit`.
struct HeldGuard(#[allow(dead_code)] Guard);

impl Resource for HeldGuard {}

/// Makes Tauri's `cleanup_before_exit` release the single-copy guard.
///
/// Tauri ends the process with `process::exit`, which runs no destructors, so
/// a guard kept in a local of `run()` is never dropped. That matters when
/// Scribe restarts itself (after an in-app update): the new copy is started
/// after the clean-up and must find the lock free, or it would hand its launch
/// to the copy that is exiting and exit too, leaving nothing running. Nothing
/// else may close the returned resource: that would release the lock while
/// Scribe runs.
pub fn hold_until_cleanup<R: Runtime>(app: &impl Manager<R>, guard: Guard) -> ResourceId {
    app.resources_table().add(HeldGuard(guard))
}

/// The most launches held before the app is ready. A person (or a key
/// binding) cannot start Scribe more often than this in the seconds startup
/// takes; more is dropped with a log line.
const MAX_HELD: usize = 8;

/// Holds the launches that arrive while Scribe is still starting, and gives
/// them back once it is ready. Launches that arrive after that pass straight
/// through.
pub struct LaunchGate<T> {
    state: Mutex<GateState<T>>,
}

struct GateState<T> {
    open: bool,
    held: Vec<T>,
}

impl<T> LaunchGate<T> {
    pub const fn new() -> Self {
        Self {
            state: Mutex::new(GateState {
                open: false,
                held: Vec::new(),
            }),
        }
    }

    /// A launch arrives: returns it back if the app is ready to act on it,
    /// and `None` if it was held (or dropped, past the limit) for [`open`].
    ///
    /// [`open`]: LaunchGate::open
    pub fn arrive(&self, launch: T) -> Option<T> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.open {
            return Some(launch);
        }
        if state.held.len() < MAX_HELD {
            state.held.push(launch);
        } else {
            log::warn!("Scribe is still starting; dropped a launch (too many waiting)");
        }
        None
    }

    /// The app is ready: later launches pass through, and the ones held come
    /// back, oldest first, for the caller to act on.
    pub fn open(&self) -> Vec<T> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.open = true;
        std::mem::take(&mut state.held)
    }
}

impl<T> Default for LaunchGate<T> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launches_before_the_app_is_ready_are_held_in_order() {
        let gate = LaunchGate::new();
        assert_eq!(gate.arrive("a"), None);
        assert_eq!(gate.arrive("b"), None);
        assert_eq!(gate.open(), vec!["a", "b"]);
    }

    #[test]
    fn launches_after_that_pass_straight_through() {
        let gate = LaunchGate::new();
        assert!(gate.open().is_empty());
        assert_eq!(gate.arrive("a"), Some("a"));
        assert!(gate.open().is_empty());
    }

    #[test]
    fn only_so_many_launches_are_held() {
        let gate = LaunchGate::new();
        for index in 0..MAX_HELD + 4 {
            assert_eq!(gate.arrive(index), None);
        }
        assert_eq!(gate.open(), (0..MAX_HELD).collect::<Vec<_>>());
    }
}
