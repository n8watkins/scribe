//! "Tap Alt for a note": whether the dictation that records is saved as a
//! note, decided by the Alt key as [`crate::send_voice`] looks at the keys.
//!
//! A tap is Alt down and up again within [`TAP`], with no other key or mouse
//! button down with it, nor down when it is seen up, apart from the keys that
//! started the recording. It turns the dictation into a note, and the next one
//! turns it back. Alt used for something else (Alt+Tab, AltGr, Alt+click)
//! counts for nothing.
//!
//! Alt pressed and let go alone opens the menu of the app in front, which
//! takes the keyboard from its text. So each Alt that goes down while a
//! dictation records is told of at once ([`NoteTap::look`]), and a key that
//! does nothing is tapped while it is still held
//! (`platform::keep_menu_shut`). An Alt that could not be kept from the menu
//! is no tap ([`NoteTap::spoil`]).

use std::time::Instant;

use crate::send_voice::{Keys, TAP};

/// Note or dictation for one recording, as its keys go by.
#[derive(Debug, Clone, Copy)]
pub(crate) struct NoteTap {
    note: bool,
    /// When Alt went down, while it is down.
    down: Option<Instant>,
    /// This hold of Alt has done its work, or belongs to another key.
    used: bool,
    /// Keys down since the start: the ones that started the recording.
    own: Keys,
}

impl NoteTap {
    pub(crate) fn start(keys: Keys, now: Instant) -> Self {
        Self {
            note: false,
            down: keys.alt().then_some(now),
            used: true,
            own: keys.but_alt(),
        }
    }

    /// Takes in the keys that are down `now`. True when Alt just went down
    /// and letting go of it would open a menu. Not with Ctrl or Win, which
    /// open none: AltGr is Ctrl and Alt, and types a character with the key
    /// that follows.
    pub(crate) fn look(&mut self, keys: Keys, now: Instant) -> bool {
        self.own = self.own.both(keys);
        let others = keys.but_alt().without(self.own);
        let alt = keys.alt();
        let pressed = alt && self.down.is_none();
        if pressed {
            self.down = Some(now);
            self.used = false;
        }
        let Some(down) = self.down else {
            return false;
        };
        // Also at the look that sees Alt up: a key first seen there went down
        // before Alt came up, as far as anyone can tell.
        self.used |= !others.is_empty();
        if alt {
            let with = others.modifiers();
            return pressed && !with.ctrl && !with.win;
        }
        self.down = None;
        if !self.used && now.duration_since(down) < TAP {
            self.note = !self.note;
        }
        false
    }

    /// The Alt that is held is no tap, whatever follows.
    pub(crate) fn spoil(&mut self) {
        self.used = true;
    }

    /// The note key was pressed: a note, whatever Alt did before.
    pub(crate) fn make_note(&mut self) {
        self.note = true;
        self.used = true;
    }

    pub(crate) fn is_note(&self) -> bool {
        self.note
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const ALT: u8 = 0xA4;
    const ALT_GR: u8 = 0xA5;
    const CTRL: u8 = 0xA2;
    const WIN: u8 = 0x5B;
    const SHIFT: u8 = 0xA0;
    const TAB: u8 = 0x09;
    const TOGGLE: u8 = 0xC0;
    const MOUSE: u8 = 0x01;

    fn keys(down: &[u8]) -> Keys {
        let mut keys = Keys::default();
        for key in down {
            keys.press(*key);
        }
        keys
    }

    /// Whether the recording that starts with `down[0]` is a note after the
    /// rest of `down`, looks a tenth of a second apart, and how often a menu
    /// had to be kept shut.
    fn after(down: &[&[u8]]) -> (bool, usize) {
        let (first, rest) = down.split_first().unwrap();
        let mut now = Instant::now();
        let mut tap = NoteTap::start(keys(first), now);
        let mut menus = 0;
        for keys_down in rest {
            now += Duration::from_millis(100);
            menus += usize::from(tap.look(keys(keys_down), now));
        }
        (tap.is_note(), menus)
    }

    #[test]
    fn a_tap_of_alt_makes_a_note_and_a_second_one_a_dictation_again() {
        for own in [&[] as &[u8], &[TOGGLE], &[CTRL, WIN]] {
            for alt in [ALT, ALT_GR] {
                let tap: &[u8] = &[own, &[alt]].concat();
                assert_eq!(after(&[own, tap, own]), (true, 1));
                assert_eq!(after(&[own, tap, tap, own]), (true, 1));
                assert_eq!(after(&[own, tap, own, tap, own]), (false, 2));
                assert_eq!(after(&[own, tap, own, tap, own, tap, own]), (true, 3));
            }
        }
        // Not before Alt is up: it may yet be for another key.
        assert_eq!(after(&[&[], &[ALT]]), (false, 1));
        // The key that started it let go in between.
        assert_eq!(after(&[&[TOGGLE], &[TOGGLE, ALT], &[ALT], &[]]), (true, 1));
    }

    #[test]
    fn alt_for_another_key_changes_nothing() {
        for other in [TAB, MOUSE, SHIFT, TOGGLE] {
            assert!(!after(&[&[], &[ALT], &[ALT, other], &[ALT], &[]]).0);
            assert!(!after(&[&[], &[ALT, other], &[]]).0, "{other}");
            assert!(!after(&[&[], &[other], &[ALT, other], &[]]).0, "{other}");
            // Pressed quickly, first seen as Alt comes up.
            assert!(!after(&[&[], &[ALT], &[other], &[]]).0, "{other}");
            // A note stays one.
            let tapped: &[&[u8]] = &[&[], &[ALT], &[], &[ALT], &[ALT, other], &[]];
            assert!(after(tapped).0, "{other}");
        }
    }

    /// AltGr is Ctrl and Alt: no menu opens, and a key tapped in between
    /// could spoil the character it types.
    #[test]
    fn alt_gr_is_left_alone() {
        assert_eq!(after(&[&[], &[CTRL, ALT_GR], &[]]), (false, 0));
        assert_eq!(after(&[&[], &[CTRL], &[CTRL, ALT_GR], &[]]), (false, 0));
        assert_eq!(after(&[&[], &[WIN, ALT], &[]]), (false, 0));
    }

    #[test]
    fn the_alt_that_started_the_recording_is_no_tap() {
        assert_eq!(after(&[&[ALT, TAB], &[ALT], &[]]), (false, 0));
        assert_eq!(after(&[&[ALT], &[], &[ALT], &[]]), (true, 1));
    }

    #[test]
    fn a_long_hold_is_no_tap() {
        let start = Instant::now();
        for (held, note) in [(5, true), (399, true), (400, false), (3_000, false)] {
            let mut tap = NoteTap::start(keys(&[]), start);
            assert!(tap.look(keys(&[ALT]), start));
            tap.look(keys(&[]), start + Duration::from_millis(held));
            assert_eq!(tap.is_note(), note, "{held} ms");
        }
    }

    /// Where the menu could not be kept shut, the tap was the app's.
    #[test]
    fn a_spoiled_tap_changes_nothing_and_the_next_one_counts() {
        let now = Instant::now();
        let mut tap = NoteTap::start(keys(&[]), now);
        assert!(tap.look(keys(&[ALT]), now));
        tap.spoil();
        tap.look(keys(&[]), now);
        assert!(!tap.is_note());
        tap.look(keys(&[ALT]), now);
        tap.look(keys(&[]), now);
        assert!(tap.is_note());
    }

    /// The note key: Alt is down for it, and is no tap when it comes up.
    #[test]
    fn the_note_key_makes_a_note_of_either() {
        let now = Instant::now();
        for tapped in [false, true] {
            let mut tap = NoteTap::start(keys(&[]), now);
            if tapped {
                tap.look(keys(&[ALT]), now);
                tap.look(keys(&[]), now);
            }
            tap.look(keys(&[ALT]), now);
            tap.make_note();
            tap.look(keys(&[]), now);
            assert!(tap.is_note());
        }
    }
}
