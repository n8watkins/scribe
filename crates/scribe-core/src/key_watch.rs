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
//!
//! Should the key events stop without Windows saying so, the registered
//! hotkey of the toggle key still wakes its watcher
//! (`hotkeys::handle_shortcut`), so a short tap is not missed. A chord of
//! modifiers has no hotkey Windows could register; there the safety look sees
//! it, up to [`SAFETY_LOOK`] late. A chord is held while the user speaks, so
//! it is seen, and once it is, its release is seen at the full rate.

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

/// How soon Windows is asked for the key events again while it refuses them.
const ASK_AGAIN: Duration = Duration::from_secs(1);

/// What the watchers in `hotkeys` rest on.
pub(crate) static KEYS: KeyActivity = KeyActivity::new();

/// Tests that count looks on, or wake, the shared [`KEYS`] take this lock.
#[cfg(test)]
pub(crate) static KEYS_IN_A_TEST: Mutex<()> = Mutex::new(());

/// Paces asking for the key events while they do not come: watchers that
/// cannot rest look about 130 times a second, and each look would ask.
pub(crate) struct Asking {
    state: Mutex<Asked>,
}

struct Asked {
    last: Option<Instant>,
    refused: bool,
}

impl Asking {
    pub(crate) const fn new() -> Self {
        Self {
            state: Mutex::new(Asked {
                last: None,
                refused: false,
            }),
        }
    }

    /// Whether to ask now: at once the first time, then every [`ASK_AGAIN`].
    pub(crate) fn due(&self) -> bool {
        let mut asked = self.lock();
        let due = asked.last.is_none_or(|last| last.elapsed() >= ASK_AGAIN);
        if due {
            asked.last = Some(Instant::now());
        }
        due
    }

    /// Notes the answer. True for the first refusal in a row, the one to log.
    pub(crate) fn answered(&self, granted: bool) -> bool {
        let mut asked = self.lock();
        let first = !granted && !asked.refused;
        asked.refused = !granted;
        first
    }

    fn lock(&self) -> MutexGuard<'_, Asked> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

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

    /// Calls `look` until it answers false: every `near` for [`AWAKE`] after a
    /// key moved, else as soon as one moves, and every `limit` anyway, so
    /// that nothing depends on the key events. For a watcher that runs only
    /// for as long as a recording does.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) fn look_while(
        &self,
        near: Duration,
        limit: Duration,
        mut look: impl FnMut() -> bool,
    ) {
        loop {
            // Counted before the look, so a key that moves after it ends the
            // rest.
            let seen = self.count();
            if !look() {
                return;
            }
            if self.just_moved() {
                thread::sleep(near);
            } else {
                self.rest(seen, limit);
            }
        }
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

    /// The two watchers while Windows refuses the key events: they look at
    /// the full rate, but ask about once a second and log the refusal once.
    #[test]
    fn refused_key_events_are_asked_for_once_a_second_and_logged_once() {
        let keys = KeyActivity::new();
        let asking = Asking::new();
        let (asked, logged) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let hears = || {
            if asking.due() {
                asked.fetch_add(1, Ordering::SeqCst);
                if asking.answered(false) {
                    logged.fetch_add(1, Ordering::SeqCst);
                }
            }
            false
        };
        let stop = AtomicBool::new(false);
        let looks = AtomicUsize::new(0);
        thread::scope(|scope| {
            for interval in [TOGGLE, CHORD] {
                let (keys, hears, stop, looks) = (&keys, &hears, &stop, &looks);
                scope.spawn(move || {
                    watch(keys, hears, interval, stop, || {
                        looks.fetch_add(1, Ordering::SeqCst);
                        false
                    })
                });
            }
            let _end = End(&stop, &keys);
            thread::sleep(Duration::from_millis(2_500));
        });
        let looks = looks.load(Ordering::SeqCst);
        let asked = asked.load(Ordering::SeqCst);
        let logged = logged.load(Ordering::SeqCst);
        assert!(looks >= 50, "only {looks} looks");
        assert!(
            (2..=3).contains(&asked) && logged == 1,
            "asked {asked} times and logged {logged} times in 2.5 seconds"
        );
        // Granted, then lost again: that is a new refusal to log.
        assert!(!asking.answered(true));
        assert!(asking.answered(false));
        assert!(!asking.answered(false));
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
