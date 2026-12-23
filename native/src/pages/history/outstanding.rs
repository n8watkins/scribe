//! What the user agreed to in a dialog and the engine has not finished: it
//! outlives the page that asked for it. The window keeps one
//! [`Outstanding`] for every opening of History and Your data; a quit waits
//! for it (`shutdown::QuitWait`), closing the window never does.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use crate::clock::Instant;

#[derive(Clone, Default)]
pub struct Outstanding(Arc<Shared>);

#[derive(Default)]
struct Shared {
    running: Mutex<Vec<&'static str>>,
    settled: Condvar,
    /// Why a delete failed after its page closed ([`Outstanding::leave`]).
    left: Mutex<Option<String>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Work that runs, until this is dropped (also by a panic).
pub struct Running {
    shared: Arc<Shared>,
    what: &'static str,
}

impl Drop for Running {
    fn drop(&mut self) {
        let mut running = lock(&self.shared.running);
        if let Some(at) = running.iter().position(|what| *what == self.what) {
            running.remove(at);
        }
        drop(running);
        self.shared.settled.notify_all();
    }
}

impl Outstanding {
    /// `what`, by kind, for the log; never a text or an id.
    pub fn begin(&self, what: &'static str) -> Running {
        lock(&self.0.running).push(what);
        Running {
            shared: self.0.clone(),
            what,
        }
    }

    /// Waits until nothing runs, or until `deadline`: what still runs then.
    pub fn wait_until(&self, deadline: Instant) -> Vec<&'static str> {
        let mut running = lock(&self.0.running);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if running.is_empty() || left.is_zero() {
                return running.clone();
            }
            running = self
                .0
                .settled
                .wait_timeout(running, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// A delete failed with nobody there to read why: History says so when
    /// it opens next, so what is still there is never a silent surprise.
    pub fn leave(&self, error: String) {
        *lock(&self.0.left) = Some(error);
    }

    pub fn take_left(&self) -> Option<String> {
        lock(&self.0.left).take()
    }
}
