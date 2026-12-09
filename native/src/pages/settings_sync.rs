//! How a page keeps the stored settings it shows in step with the engine,
//! when its own saves, its reads and other windows' saves cross.
//!
//! The engine announces every save, a page's own and every other
//! window's, as `SettingsChanged` before the save returns, in the order
//! the saves are stored (it emits under its settings write lock,
//! `scribe_core::settings_store`). So the last event a page heard is what
//! is stored. A save's answer or a read of the settings, by contrast, is
//! the stored settings at the moment it was made, and it reaches the page
//! later, on the page's thread: another window can save in between, and
//! showing the older answer would undo that window's change on this page.
//! (A save that stores more than the one value changed, the custom theme's
//! five colors, is made from the stored settings under the engine's write
//! lock for the same reason: `pages::appearance::engine::Change::Custom`.)
//!
//! [`SettingsSync`] is the rule each page's model follows:
//!
//! - an event is shown at once, unless a save of the page is running; then
//!   it is kept, and shown when the last save is answered, in place of the
//!   answer (the engine announced the save before it answered, so the last
//!   event is never older than the answer);
//! - a read (the page opening, Refresh, the reload after an action) is
//!   shown only if no event was heard since it was asked for, and no save
//!   is running;
//! - a read dropped only because a save was running is made again when
//!   that save is refused and no event came meanwhile: otherwise the page
//!   would keep showing what it had before its first read (the defaults).

/// What a page's model keeps of the settings events it heard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsSync<S> {
    heard: u64,
    newest: Option<S>,
    /// A read came back while a save ran and was not shown, and nothing
    /// from the engine has been shown since.
    dropped: bool,
}

impl<S> Default for SettingsSync<S> {
    fn default() -> Self {
        Self {
            heard: 0,
            newest: None,
            dropped: false,
        }
    }
}

impl<S> SettingsSync<S> {
    /// How many events were heard: a read is asked for with this number,
    /// and shown only if it is still the same when the read comes back.
    pub fn heard(&self) -> u64 {
        self.heard
    }

    /// A settings event, with whether a save of the page is running: the
    /// settings to show now, or `None` while the save runs (they are kept
    /// for its answer).
    pub fn event(&mut self, settings: S, saving: bool) -> Option<S> {
        self.heard += 1;
        // The engine's settings are on their way to the page.
        self.dropped = false;
        if saving {
            self.newest = Some(settings);
            None
        } else {
            Some(settings)
        }
    }

    /// A save starts while none was running.
    pub fn save_started(&mut self) {
        self.newest = None;
    }

    /// The last running save was answered: `stored` when it was saved,
    /// `None` when it was refused. What to show: the last event heard while
    /// the saves ran, else the answer.
    pub fn answered(&mut self, stored: Option<S>) -> Option<S> {
        let shown = self.newest.take().or(stored);
        if shown.is_some() {
            self.dropped = false;
        }
        shown
    }

    /// Once the last running save was answered: whether a read must be made
    /// again, as one was dropped while it ran and the save was refused with
    /// no event since, so nothing the page shows came from the engine.
    pub fn read_again(&mut self) -> bool {
        std::mem::take(&mut self.dropped)
    }

    /// A read asked for when [`Self::heard`] was `asked`, with whether a
    /// save is running: the settings to show, or `None` when an event came
    /// since (it is newer) or a save runs (its answer comes next; if it is
    /// refused with no event, [`Self::read_again`] says so).
    pub fn read(&mut self, settings: S, asked: u64, saving: bool) -> Option<S> {
        if self.heard != asked {
            return None;
        }
        if saving {
            self.dropped = true;
            return None;
        }
        self.dropped = false;
        Some(settings)
    }
}

/// For the pages' tests: a place where a test engine stops once, to let
/// another window save while a read or a save of the page is out.
#[cfg(test)]
pub(crate) mod pause {
    use std::sync::{Mutex, mpsc};
    use std::time::Duration;

    #[derive(Default)]
    pub struct Pause(Mutex<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>>);

    impl Pause {
        /// The next call that reaches [`Self::here`] stops there: the first
        /// channel says it stopped, the second lets it go on.
        pub fn arm(&self) -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
            let (stopped, stop) = mpsc::channel();
            let (go, wait) = mpsc::channel();
            *self.0.lock().unwrap() = Some((stopped, wait));
            (stop, go)
        }

        pub fn here(&self) {
            let armed = self.0.lock().unwrap().take();
            if let Some((stopped, go)) = armed {
                let _ = stopped.send(());
                let _ = go.recv_timeout(Duration::from_secs(10));
            }
        }
    }

    /// Waits for an armed call to stop.
    pub fn stopped(stopped: &mpsc::Receiver<()>) {
        stopped
            .recv_timeout(Duration::from_secs(10))
            .expect("the engine call stopped");
    }
}

#[cfg(test)]
mod tests {
    use super::SettingsSync;

    #[test]
    fn events_show_at_once_unless_a_save_runs() {
        let mut sync = SettingsSync::default();
        assert_eq!(sync.event("a", false), Some("a"));
        sync.save_started();
        assert_eq!(sync.event("b", true), None);
        assert_eq!(sync.event("c", true), None);
        // The last event heard while saving wins over the answer.
        assert_eq!(sync.answered(Some("answer")), Some("c"));
        // With no event while saving, the answer is shown.
        sync.save_started();
        assert_eq!(sync.answered(Some("answer")), Some("answer"));
        sync.save_started();
        assert_eq!(sync.answered(None), None);
    }

    #[test]
    fn a_read_older_than_an_event_is_not_shown() {
        let mut sync = SettingsSync::default();
        let asked = sync.heard();
        assert_eq!(sync.read("read", asked, false), Some("read"));
        assert_eq!(sync.read("read", asked, true), None, "a save runs");
        sync.event("newer", false);
        assert_eq!(sync.read("read", asked, false), None);
        assert_eq!(sync.read("read", sync.heard(), false), Some("read"));
    }

    #[test]
    fn a_read_dropped_for_a_refused_save_is_made_again() {
        let mut sync = SettingsSync::default();
        let asked = sync.heard();
        sync.save_started();
        assert_eq!(sync.read("read", asked, true), None, "a save runs");
        // Refused, no event: nothing from the engine was shown.
        assert_eq!(sync.answered(None), None);
        assert!(sync.read_again());
        assert!(!sync.read_again(), "once");
        // Saved: the answer is the engine's.
        sync.save_started();
        assert_eq!(sync.read("read", asked, true), None);
        assert_eq!(sync.answered(Some("answer")), Some("answer"));
        assert!(!sync.read_again());
        // Refused, but an event came: it is the engine's.
        sync.save_started();
        assert_eq!(sync.read("read", asked, true), None);
        sync.event("event", true);
        assert_eq!(sync.answered(None), Some("event"));
        assert!(!sync.read_again());
    }

    #[test]
    fn an_event_before_a_save_started_is_not_kept_for_it() {
        let mut sync = SettingsSync::default();
        sync.event("old", true);
        sync.save_started();
        assert_eq!(sync.answered(Some("answer")), Some("answer"));
    }
}
