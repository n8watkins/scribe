//! The Timeline's notices on their way to the window's (`toasts`): said on
//! the page's threads, shown on the interface thread, also after the page
//! closed. When Scribe quits nothing more is shown, and an "Undo" that nobody
//! can press any more is dropped at once, so that what waits for the end of
//! its offer happens before the engine stops (`super::InHistoryToo`).

use std::sync::{Mutex, MutexGuard, PoisonError};

use super::Notices;
use crate::toasts::{Toasts, model::Tone};

enum Waiting {
    Say(Tone, String),
    Undo(String, Box<dyn FnOnce() + Send>),
}

pub struct WindowNotices {
    /// `None` once Scribe quits.
    waiting: Mutex<Option<Vec<Waiting>>>,
    /// Asks the interface thread for [`Self::show_in`], from any thread.
    wake: Box<dyn Fn() + Send + Sync>,
}

impl WindowNotices {
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            waiting: Mutex::new(Some(Vec::new())),
            wake: Box::new(wake),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Option<Vec<Waiting>>> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn add(&self, notice: Waiting) {
        let late = match self.lock().as_mut() {
            Some(waiting) => {
                waiting.push(notice);
                None
            }
            None => Some(notice),
        };
        // Dropped without the lock: what an "Undo" held back begins then.
        match late {
            None => (self.wake)(),
            Some(late) => drop(late),
        }
    }

    /// Shows what waits.
    pub fn show_in(&self, toasts: &Toasts) {
        let waiting = self.lock().as_mut().map(std::mem::take);
        for notice in waiting.unwrap_or_default() {
            match notice {
                Waiting::Say(tone, text) => toasts.say(tone, text),
                Waiting::Undo(text, undo) => toasts.offer_undo(text, undo),
            }
        }
    }

    /// Scribe quits: what waits is dropped, and so is all that comes.
    pub fn end(&self) {
        let waiting = self.lock().take();
        drop(waiting);
    }
}

impl Notices for WindowNotices {
    fn say(&self, tone: Tone, text: String) {
        self.add(Waiting::Say(tone, text));
    }

    fn offer_undo(&self, text: String, undo: Box<dyn FnOnce() + Send>) {
        self.add(Waiting::Undo(text, undo));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    /// Counts how often it was dropped.
    struct Dropped(Arc<AtomicUsize>);

    impl Drop for Dropped {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn a_quit_ends_every_offer_at_once() {
        let woken = Arc::new(AtomicUsize::new(0));
        let count = woken.clone();
        let notices = WindowNotices::new(move || {
            count.fetch_add(1, Ordering::SeqCst);
        });
        let dropped = Arc::new(AtomicUsize::new(0));
        let offer = |notices: &WindowNotices| {
            let held = Dropped(dropped.clone());
            notices.offer_undo("2 phrases deleted.".into(), Box::new(move || drop(held)));
        };
        offer(&notices);
        assert_eq!(woken.load(Ordering::SeqCst), 1);
        assert_eq!(dropped.load(Ordering::SeqCst), 0, "it waits to be shown");
        notices.end();
        assert_eq!(dropped.load(Ordering::SeqCst), 1);
        offer(&notices);
        assert_eq!(dropped.load(Ordering::SeqCst), 2, "too late to be shown");
        assert_eq!(woken.load(Ordering::SeqCst), 1);
    }
}
