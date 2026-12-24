//! What the user agreed to in a dialog and the engine has not finished: it
//! outlives the page that asked for it. The window keeps one
//! [`Outstanding`] for every opening of History and one for Your data; a
//! quit waits for them (`shutdown::QuitWait`), closing the window never
//! does. When the page that asked is gone, the one open by then is told how
//! it ended ([`Outstanding::settled`]).

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use crate::clock::Instant;

#[derive(Clone, Default)]
pub struct Outstanding(Arc<Shared>);

#[derive(Default)]
struct Shared {
    running: Mutex<Vec<&'static str>>,
    settled: Condvar,
    told: Mutex<Told>,
    /// Another page that lists what these delete ([`Outstanding::telling`]).
    also: Option<Outstanding>,
}

/// Takes how a delete ended (why it failed, if it did); false when the page
/// is gone.
type Page = Box<dyn Fn(Option<String>) -> bool + Send>;

/// One lock for both, so that a page opening just then either is told or
/// finds what was left.
#[derive(Default)]
struct Told {
    /// The page opened last.
    page: Option<Page>,
    /// Why a delete failed with no page open.
    left: Option<String>,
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

    /// Deletes whose success also changes what `other`'s page lists.
    pub fn telling(other: &Outstanding) -> Self {
        Self(Arc::new(Shared {
            also: Some(other.clone()),
            ..Shared::default()
        }))
    }

    /// `page` is the open one from now on. It only queues what it is told:
    /// it is called with the lock held.
    pub fn opened(&self, page: impl Fn(Option<String>) -> bool + Send + 'static) {
        lock(&self.0.told).page = Some(Box::new(page));
    }

    /// A delete ended (`error`: why it failed) and the page that asked for
    /// it is gone. The page open now reads again and shows the error; with
    /// none open, the error waits for the next one, so what is still there
    /// is never a silent surprise.
    pub fn settled(&self, error: Option<String>) {
        if let (None, Some(also)) = (&error, &self.0.also) {
            also.settled(None);
        }
        let mut told = lock(&self.0.told);
        let heard = told.page.as_ref().is_some_and(|page| page(error.clone()));
        if !heard {
            told.page = None;
            if error.is_some() {
                told.left = error;
            }
        }
    }

    pub fn take_left(&self) -> Option<String> {
        lock(&self.0.told).left.take()
    }
}
