//! When the keyboard watchers (`hotkeys`, Windows only) look at the keys.
//!
//! A watcher reads whether its keys are down (`GetAsyncKeyState`) again and
//! again, every 10 or 30 ms. That is what sees a release at once and never
//! leaves a key stuck: it reads how the keyboard is, not what it was told
//! happened. But nothing can change while nobody touches the keyboard, and
//! together the two watchers woke the processor about 130 times a second all
//! day for it.
//!
//! So a watcher looks as often as ever while its key or chord is held
//! (whatever Windows says or does not say happened), and for [`AWAKE`] after
//! any key moved. Otherwise it rests until a key moves, and looks once every
//! [`SAFETY_LOOK`] anyway. Where key events cannot be relied on
//! (`platform::hears_keys`), it never rests.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// How long a watcher keeps looking after a key moved. Windows can tell of a
/// key a moment before `GetAsyncKeyState` knows it: other programs' keyboard
/// hooks run in between.
pub(crate) const AWAKE: Duration = Duration::from_millis(500);
/// The longest a watcher rests, in case a key moved and nobody told.
pub(crate) const SAFETY_LOOK: Duration = Duration::from_secs(1);

/// Tells the resting watchers that a key moved: that one did, never which.
pub(crate) struct KeyActivity {
    moved: Mutex<Moved>,
    changed: Condvar,
}

struct Moved {
    count: u64,
    last: Option<Instant>,
}

impl KeyActivity {
    pub(crate) const fn new() -> Self {
        Self {
            moved: Mutex::new(Moved {
                count: 0,
                last: None,
            }),
            changed: Condvar::new(),
        }
    }

    /// A key moved, or there is another reason to look now.
    pub(crate) fn note(&self) {
        let mut moved = self.lock();
        moved.count += 1;
        moved.last = Some(Instant::now());
        self.changed.notify_all();
    }

    fn count(&self) -> u64 {
        self.lock().count
    }

    fn just_moved(&self) -> bool {
        self.lock().last.is_some_and(|last| last.elapsed() < AWAKE)
    }

    /// Waits until a key has moved since `seen` was counted, `limit` at most.
    fn rest(&self, seen: u64, limit: Duration) {
        let _ = self
            .changed
            .wait_timeout_while(self.lock(), limit, |moved| moved.count == seen);
    }

    fn lock(&self) -> MutexGuard<'_, Moved> {
        self.moved.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Calls `look` until `stop` is set: every `interval` while it answers true
/// (its key or chord is down), while keys move, or while `hears` says key
/// events cannot be relied on; else when a key moves. Whoever sets `stop`
/// calls [`KeyActivity::note`] after it, so a resting watcher ends at once.
pub(crate) fn watch(
    keys: &KeyActivity,
    hears: impl Fn() -> bool,
    interval: Duration,
    stop: &AtomicBool,
    mut look: impl FnMut() -> bool,
) {
    while !stop.load(Ordering::SeqCst) {
        // Counted before the look, so a key that moves after it ends the rest.
        let seen = keys.count();
        let held = look();
        if held || keys.just_moved() || !hears() {
            thread::sleep(interval);
        } else {
            keys.rest(seen, SAFETY_LOOK);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    /// The two watchers' intervals in `hotkeys`.
    const TOGGLE: Duration = Duration::from_millis(10);
    const CHORD: Duration = Duration::from_millis(30);

    /// Ends the watcher when dropped, so a failed check fails the test instead
    /// of waiting for the watcher forever.
    struct End<'a>(&'a AtomicBool, &'a KeyActivity);

    impl Drop for End<'_> {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
            self.1.note();
        }
    }

    /// Runs `during` beside a watcher whose key is down while `down` is set,
    /// and hands it the number of looks so far.
    fn beside_a_watcher(
        keys: &KeyActivity,
        hears: bool,
        interval: Duration,
        down: &AtomicBool,
        during: impl FnOnce(&AtomicUsize),
    ) {
        let stop = AtomicBool::new(false);
        let looks = AtomicUsize::new(0);
        thread::scope(|scope| {
            scope.spawn(|| {
                watch(
                    keys,
                    || hears,
                    interval,
                    &stop,
                    || {
                        looks.fetch_add(1, Ordering::SeqCst);
                        down.load(Ordering::SeqCst)
                    },
                );
            });
            let _end = End(&stop, keys);
            during(&looks);
        });
    }

    fn looks_in(looks: &AtomicUsize, time: Duration) -> usize {
        let before = looks.load(Ordering::SeqCst);
        thread::sleep(time);
        looks.load(Ordering::SeqCst) - before
    }

    /// With nobody at the keyboard the two watchers together hardly wake.
    #[test]
    fn at_rest_the_watchers_look_about_once_a_second() {
        let keys = KeyActivity::new();
        let up = AtomicBool::new(false);
        let mut total = 0;
        beside_a_watcher(&keys, true, TOGGLE, &up, |toggle| {
            beside_a_watcher(&keys, true, CHORD, &up, |chord| {
                let before = chord.load(Ordering::SeqCst);
                total = looks_in(toggle, Duration::from_secs(2));
                total += chord.load(Ordering::SeqCst) - before;
            });
        });
        assert!(total <= 8, "{total} looks in 2 seconds with no key touched");
    }

    /// A key that moves is looked at right away, then at the full rate long
    /// enough for Windows to catch up, and then the watcher rests again.
    #[test]
    fn a_key_that_moves_wakes_the_watcher_at_once() {
        let keys = KeyActivity::new();
        let up = AtomicBool::new(false);
        beside_a_watcher(&keys, true, TOGGLE, &up, |looks| {
            thread::sleep(Duration::from_millis(100));
            let before = looks.load(Ordering::SeqCst);
            let moved = Instant::now();
            keys.note();
            while looks.load(Ordering::SeqCst) == before {
                thread::yield_now();
            }
            let woke = moved.elapsed();
            assert!(woke < Duration::from_millis(500), "woke after {woke:?}");
            let awake = looks_in(looks, Duration::from_millis(300));
            assert!(awake >= 5, "{awake} looks in 300 ms after a key moved");
            thread::sleep(AWAKE);
            let rested = looks_in(looks, Duration::from_millis(500));
            assert!(rested <= 2, "{rested} looks after the keys went quiet");
        });
    }

    /// While the key is held the watcher needs no event: a release nobody
    /// told of is seen as soon as before.
    #[test]
    fn a_held_key_is_watched_without_any_event() {
        let keys = KeyActivity::new();
        let down = AtomicBool::new(true);
        beside_a_watcher(&keys, true, TOGGLE, &down, |looks| {
            thread::sleep(Duration::from_millis(100));
            let held = looks_in(looks, Duration::from_millis(500));
            assert!(held >= 10, "{held} looks in 500 ms with the key held");
        });
    }

    /// Where key events cannot be relied on, nothing is different from before.
    #[test]
    fn without_key_events_the_watcher_never_rests() {
        let keys = KeyActivity::new();
        let up = AtomicBool::new(false);
        beside_a_watcher(&keys, false, TOGGLE, &up, |looks| {
            let looked = looks_in(looks, Duration::from_millis(500));
            assert!(looked >= 10, "{looked} looks in 500 ms");
        });
    }

    /// A rebind stops the watchers and waits for them: a rest ends then.
    #[test]
    fn a_resting_watcher_stops_at_once() {
        let keys = KeyActivity::new();
        let up = AtomicBool::new(false);
        let mut stopping = Instant::now();
        beside_a_watcher(&keys, true, TOGGLE, &up, |_| {
            thread::sleep(Duration::from_millis(100));
            stopping = Instant::now();
        });
        let took = stopping.elapsed();
        assert!(took < Duration::from_millis(500), "stopped after {took:?}");
    }
}
