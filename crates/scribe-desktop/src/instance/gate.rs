//! Launches that arrive while the first copy is still starting: the guard
//! answers from the start of the shell's `run()`, long before the engine or
//! the windows exist, so a later copy's command line is held here until the
//! shell is ready instead of being dropped. Both shells keep one
//! [`LaunchGate`] for the process.

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// The most launches held before the app is ready. A person (or a key
/// binding) cannot start Scribe more often than this in the seconds startup
/// takes; more is dropped with a log line.
pub const MAX_HELD: usize = 8;

/// Holds the launches that arrive while Scribe is still starting, and hands
/// them out in the order they came, one path for all of them: while the held
/// ones are being acted on, a launch that arrives joins the end of the queue
/// instead of running ahead of them (a `hold-start` held during startup must
/// not be overtaken by the `hold-stop` that follows it).
///
/// The caller opens the gate once Scribe is ready; if that returns `true` it
/// drains with [`LaunchGate::next_held`] on a thread of its own until that
/// returns `None`. Launches that arrive when nothing is held or draining pass
/// straight through [`LaunchGate::arrive`].
pub struct LaunchGate<T> {
    state: Mutex<GateState<T>>,
}

struct GateState<T> {
    open: bool,
    /// Someone is draining `held`; new launches must queue behind it.
    draining: bool,
    held: VecDeque<T>,
}

impl<T> LaunchGate<T> {
    pub const fn new() -> Self {
        Self {
            state: Mutex::new(GateState {
                open: false,
                draining: false,
                held: VecDeque::new(),
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, GateState<T>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A launch arrives: returns it back if it may be acted on right now (the
    /// app is ready and nothing is waiting ahead of it), and `None` if it was
    /// queued (or dropped, past the limit) to be handed out by `next_held`.
    pub fn arrive(&self, launch: T) -> Option<T> {
        let mut state = self.lock();
        if state.open && !state.draining {
            return Some(launch);
        }
        if state.held.len() < MAX_HELD {
            state.held.push_back(launch);
        } else {
            log::warn!("Scribe is still starting; dropped a launch (too many waiting)");
        }
        None
    }

    /// The app is ready. Returns `true` if launches are waiting: the caller
    /// must then drain them with [`next_held`](LaunchGate::next_held).
    pub fn open(&self) -> bool {
        let mut state = self.lock();
        state.open = true;
        state.draining = !state.held.is_empty();
        state.draining
    }

    /// The next waiting launch, oldest first, including ones that arrived
    /// while earlier ones were being acted on. `None` ends the drain: from
    /// then on launches pass straight through again.
    pub fn next_held(&self) -> Option<T> {
        let mut state = self.lock();
        let next = state.held.pop_front();
        if next.is_none() {
            state.draining = false;
        }
        next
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

    fn drain(gate: &LaunchGate<usize>) -> Vec<usize> {
        std::iter::from_fn(|| gate.next_held()).collect()
    }

    #[test]
    fn launches_before_the_app_is_ready_are_held_in_order() {
        let gate = LaunchGate::new();
        assert_eq!(gate.arrive(1), None);
        assert_eq!(gate.arrive(2), None);
        assert!(gate.open());
        assert_eq!(drain(&gate), vec![1, 2]);
    }

    #[test]
    fn launches_after_that_pass_straight_through() {
        let gate = LaunchGate::new();
        assert!(!gate.open());
        assert_eq!(gate.arrive(1), Some(1));
        assert!(!gate.open());
    }

    #[test]
    fn only_so_many_launches_are_held() {
        let gate = LaunchGate::new();
        for index in 0..MAX_HELD + 4 {
            assert_eq!(gate.arrive(index), None);
        }
        assert!(gate.open());
        assert_eq!(drain(&gate), (0..MAX_HELD).collect::<Vec<_>>());
    }

    /// A launch that arrives after the gate opens but before the held ones
    /// have been acted on (a `hold-stop` right behind a held `hold-start`)
    /// must not run ahead of them.
    #[test]
    fn a_launch_in_the_gap_waits_behind_the_held_ones() {
        let gate = LaunchGate::new();
        assert_eq!(gate.arrive(1), None);
        assert!(gate.open());
        // Arrives after open, while the drain has not started or is running.
        assert_eq!(gate.arrive(2), None);
        assert_eq!(gate.next_held(), Some(1));
        assert_eq!(
            gate.arrive(3),
            None,
            "arrived while an earlier one is being acted on"
        );
        assert_eq!(gate.next_held(), Some(2));
        assert_eq!(gate.next_held(), Some(3));
        assert_eq!(gate.next_held(), None);
        // The drain is over: the next launch is acted on at once.
        assert_eq!(gate.arrive(4), Some(4));
    }

    /// The gate is a `static` in both shells, so it must build in a const.
    #[test]
    fn the_gate_can_be_a_static() {
        static GATE: LaunchGate<u8> = LaunchGate::new();
        assert_eq!(GATE.arrive(7), None);
        assert!(GATE.open());
        assert_eq!(GATE.next_held(), Some(7));
        assert_eq!(GATE.next_held(), None);
    }
}
