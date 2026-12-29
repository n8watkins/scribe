//! Q and A, the two letters that say what a recording becomes: a note, or its
//! audio instead of its text (`send_voice` keeps that choice).
//!
//! - While a recording runs that can still change, a tap switches it: Q to a
//!   note, or back to text when it is one, A to audio, or back to text
//!   ([`send_voice::choose`]). It goes on recording.
//! - While the toggle key is held, a tap says it in one move: with nothing
//!   recording it starts a note (Q) or a dictation that goes out as audio (A),
//!   else it stops the recording as that. The first letter of a hold counts,
//!   and the toggle key's release then does nothing.
//!
//! The app in front must not get those letters, so they are registered with
//! the system, and only for as long as one of the two reasons lasts
//! ([`sync`]). By themselves: Shift+A, Ctrl+A and Ctrl+Q stay the app's. Only
//! while hold-to-talk records are its modifiers down all the time, so there
//! they are registered with exactly those. The system may refuse one (another
//! program has it, or Windows itself, as Ctrl+Win+Q for Quick Assist): it is
//! logged, the other one works, and nothing tells the person to press it
//! ([`Works`]).
//!
//! A is taken only when audio can be sent ([`send_voice::can_send`]). In an
//! app where they don't choose ([`crate::host::Host::letters_choose`]) there is
//! only the toggle key's Q.

use std::sync::{Mutex, MutexGuard, PoisonError};

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use serde::Serialize;

use crate::{core::Core, send_voice};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Letter {
    /// Q.
    Note,
    /// A.
    Voice,
}

impl Letter {
    pub(crate) const ALL: [Self; 2] = [Self::Note, Self::Voice];

    fn code(self) -> Code {
        match self {
            Self::Note => Code::KeyQ,
            Self::Voice => Code::KeyA,
        }
    }

    /// The letter with `modifiers` held, none for the letter alone.
    pub(crate) fn key(self, modifiers: Modifiers) -> HotKey {
        HotKey::new(Some(modifiers), self.code())
    }

    fn name(self) -> &'static str {
        match self {
            Self::Note => "Q",
            Self::Voice => "A",
        }
    }
}

/// Which letters switch the recording that runs, because the system let Scribe
/// have them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Works {
    pub note: bool,
    pub voice: bool,
}

/// What a tap of a letter is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tap {
    /// With the toggle key held: start or stop as this.
    Hold,
    /// While something records: switch.
    Switch,
    /// Nothing: a second letter of a hold, or one that came too late.
    Nothing,
}

#[derive(Debug, Default)]
struct State {
    /// The toggle key is held; true once a letter was tapped with it.
    hold: Option<bool>,
    /// The recording that can still change, and the modifiers held for as long
    /// as it runs.
    recording: Option<(String, Modifiers)>,
    /// What is registered, or being registered.
    taken: Vec<(Letter, HotKey)>,
}

impl State {
    /// The keys that `letter` is wanted as now.
    fn wanted(&self, letter: Letter) -> Vec<HotKey> {
        let held = self.hold.map(|_| Modifiers::empty());
        let recording = self.recording.iter().map(|(_, modifiers)| *modifiers);
        let mut keys: Vec<_> = held.into_iter().chain(recording).collect();
        keys.dedup();
        keys.into_iter()
            .map(|modifiers| letter.key(modifiers))
            .collect()
    }
}

/// Held by the hotkey runtime.
#[derive(Default)]
pub(crate) struct LetterKeys {
    state: Mutex<State>,
    /// Only one [`sync`] at a time, so the last one leaves what is wanted.
    syncing: Mutex<()>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl LetterKeys {
    /// The toggle key went down.
    pub(crate) fn begin_hold(&self) {
        lock(&self.state).hold = Some(false);
    }

    /// The toggle key came up. Whether a letter was tapped with it.
    pub(crate) fn end_hold(&self) -> bool {
        lock(&self.state).hold.take().unwrap_or(false)
    }

    /// `session_id` records, with `modifiers` held for as long as it does.
    fn begin_recording(&self, session_id: &str, modifiers: Modifiers) {
        lock(&self.state).recording = Some((session_id.to_string(), modifiers));
    }

    /// `session_id` can't change any more. Leaves a later recording alone.
    fn end_recording(&self, session_id: &str) {
        lock(&self.state)
            .recording
            .take_if(|(id, _)| id == session_id);
    }

    /// The letter that `id` is the shortcut of, while it is taken.
    pub(crate) fn letter(&self, id: u32) -> Option<Letter> {
        let taken = lock(&self.state).taken.clone();
        let mut taken = taken.into_iter();
        taken
            .find(|(_, key)| key.id() == id)
            .map(|(letter, _)| letter)
    }

    /// What a tap now is for.
    pub(crate) fn tap(&self) -> Tap {
        let mut state = lock(&self.state);
        match state.hold {
            Some(true) => Tap::Nothing,
            Some(false) => {
                state.hold = Some(true);
                Tap::Hold
            }
            None if state.recording.is_some() => Tap::Switch,
            None => Tap::Nothing,
        }
    }

    /// The letters taken with `modifiers`.
    fn works(&self, modifiers: Modifiers) -> Works {
        let state = lock(&self.state);
        let has = |letter: Letter| state.taken.contains(&(letter, letter.key(modifiers)));
        Works {
            note: has(Letter::Note),
            voice: has(Letter::Voice),
        }
    }
}

/// Registers the letters that are wanted now and releases the others. On an
/// engine thread, never the one that delivers key events: the host may wait
/// for that one ([`crate::host::Host::register_shortcut`]).
pub(crate) fn sync(core: &Core) {
    let keys = core.hotkey_runtime().letters();
    let host = core.host();
    let _alone = lock(&keys.syncing);
    // Q first: whether A is taken is read from the settings.
    for letter in Letter::ALL {
        let wanted = || lock(&keys.state).wanted(letter);
        if letter == Letter::Note || (!wanted().is_empty() && send_voice::can_send(core)) {
            for key in wanted() {
                let mut state = lock(&keys.state);
                if state.taken.contains(&(letter, key)) {
                    continue;
                }
                // Known before it is registered: its first press may come at
                // once.
                state.taken.push((letter, key));
                drop(state);
                if let Err(error) = host.register_shortcut(key) {
                    log::warn!("{}: {error}", refused(letter));
                    lock(&keys.state)
                        .taken
                        .retain(|taken| *taken != (letter, key));
                }
            }
        }
        // Read again: a hold may have ended meanwhile.
        let wanted = wanted();
        let mut unwanted = lock(&keys.state).taken.clone();
        unwanted.retain(|(of, key)| *of == letter && !wanted.contains(key));
        for (_, key) in unwanted {
            match host.unregister_shortcut(key) {
                Ok(()) => lock(&keys.state).taken.retain(|(_, taken)| *taken != key),
                // Kept, so that the next sync tries again.
                Err(error) => log::error!("Could not release {}: {error}", letter.name()),
            }
        }
    }
}

/// `app/e2e/windows/run.py` looks for the one about Q.
fn refused(letter: Letter) -> &'static str {
    match letter {
        Letter::Note => "Note chord unavailable: could not grab Q",
        Letter::Voice => "Audio key unavailable: could not grab A",
    }
}

/// [`sync`] on a thread of its own.
pub(crate) fn sync_soon(core: &Core) {
    let core = core.clone();
    let syncing = std::thread::Builder::new()
        .name("scribe-letter-keys".to_string())
        .spawn(move || sync(&core));
    if let Err(error) = syncing {
        log::error!("Could not take or release Q and A: {error}");
    }
}

/// The letters for one recording, let go when this is dropped.
pub(crate) struct Taken<'a> {
    core: &'a Core,
    session_id: &'a str,
    pub(crate) works: Works,
}

/// Takes the letters while `session_id` can change. `held`: hold-to-talk
/// records it.
pub(crate) fn take<'a>(core: &'a Core, session_id: &'a str, held: bool) -> Taken<'a> {
    let runtime = core.hotkey_runtime();
    let modifiers = if held {
        runtime.hold_to_talk_modifiers()
    } else {
        Modifiers::empty()
    };
    let letters = runtime.letters();
    letters.begin_recording(session_id, modifiers);
    let mut taken = Taken {
        core,
        session_id,
        works: Works::default(),
    };
    sync(core);
    taken.works = letters.works(modifiers);
    taken
}

impl Drop for Taken<'_> {
    fn drop(&mut self) {
        let letters = self.core.hotkey_runtime().letters();
        letters.end_recording(self.session_id);
        sync(self.core);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        core::test_core::TestCore,
        host::{Failing, Host as _, HostCall},
        settings::{HotkeySettings, OutputMode},
    };

    const NONE: Modifiers = Modifiers::empty();
    const BOTH: Works = Works {
        note: true,
        voice: true,
    };

    /// The native app.
    fn engine() -> TestCore {
        let test = TestCore::new();
        test.host.turn_voice(true);
        test.host.turn_letters_on();
        test
    }

    /// Which of the two are Scribe's with `modifiers`.
    fn registered(test: &TestCore, modifiers: Modifiers) -> [bool; 2] {
        Letter::ALL.map(|letter| test.host.is_shortcut_registered(letter.key(modifiers)))
    }

    fn letters(test: &TestCore) -> &LetterKeys {
        test.core.hotkey_runtime().letters()
    }

    #[test]
    fn a_hold_of_the_toggle_key_takes_both_until_it_ends() {
        let test = engine();
        letters(&test).begin_hold();
        sync(&test.core);
        assert_eq!(
            test.host.calls(),
            Letter::ALL.map(|letter| HostCall::RegisterShortcut(letter.key(NONE)))
        );
        for letter in Letter::ALL {
            let id = letter.key(NONE).id();
            assert_eq!(letters(&test).letter(id), Some(letter));
        }
        assert!(!letters(&test).end_hold(), "neither was tapped");
        sync(&test.core);
        assert_eq!(registered(&test, NONE), [false, false]);
        assert_eq!(letters(&test).letter(Letter::Note.key(NONE).id()), None);
        assert!(test.host.events().is_empty());
        test.core.shutdown();
    }

    /// Most holds are taps, over before the first letter is asked for.
    #[test]
    fn a_hold_that_is_over_takes_nothing() {
        let test = engine();
        letters(&test).begin_hold();
        letters(&test).end_hold();
        sync(&test.core);
        assert!(test.host.calls().is_empty());
        test.core.shutdown();
    }

    /// Ctrl+A, Ctrl+Q and Shift+A stay the app's: only the letters by
    /// themselves are asked for.
    #[test]
    fn a_recording_takes_the_plain_letters_and_nothing_else() {
        let test = engine();
        let taken = take(&test.core, "one", false);
        assert_eq!(taken.works, BOTH);
        assert_eq!(letters(&test).tap(), Tap::Switch);
        assert_eq!(letters(&test).tap(), Tap::Switch, "as often as wanted");
        drop(taken);
        let asked = Letter::ALL.map(|letter| letter.key(NONE));
        assert_eq!(
            test.host.calls(),
            [
                HostCall::RegisterShortcut(asked[0]),
                HostCall::RegisterShortcut(asked[1]),
                HostCall::UnregisterShortcut(asked[0]),
                HostCall::UnregisterShortcut(asked[1]),
            ]
        );
        assert_eq!(letters(&test).tap(), Tap::Nothing);
        test.core.shutdown();
    }

    /// Its keys are down all the time, so a letter comes with them. Windows
    /// may keep Ctrl+Win+Q for Quick Assist.
    #[test]
    fn hold_to_talk_takes_them_with_its_own_modifiers() {
        for refused in [None, Some(Letter::Note), Some(Letter::Voice)] {
            let test = engine();
            let held = Modifiers::CONTROL | Modifiers::SUPER;
            let settings = HotkeySettings {
                hold_to_talk: "Ctrl+Win".into(),
                ..Default::default()
            };
            // Off Windows the chord itself can't be registered.
            let _ = crate::hotkeys::setup(&test.core, &settings, false);
            if let Some(letter) = refused {
                test.host.take_shortcut(letter.key(held));
            }
            let taken = take(&test.core, "one", true);
            let works = Works {
                note: refused != Some(Letter::Note),
                voice: refused != Some(Letter::Voice),
            };
            assert_eq!(taken.works, works);
            assert_eq!(registered(&test, held), [works.note, works.voice]);
            assert_eq!(registered(&test, NONE), [false, false]);
            drop(taken);
            assert_eq!(registered(&test, held), [false, false]);
            test.core.shutdown();
        }
    }

    #[test]
    fn a_letter_another_program_has_leaves_the_other() {
        for refused in Letter::ALL {
            let test = engine();
            test.host.take_shortcut(refused.key(NONE));
            let taken = take(&test.core, "one", false);
            let left = Letter::ALL.map(|letter| letter != refused);
            assert_eq!(registered(&test, NONE), left);
            assert_eq!([taken.works.note, taken.works.voice], left);
            assert_eq!(letters(&test).letter(refused.key(NONE).id()), None);
            drop(taken);
            assert_eq!(registered(&test, NONE), [false, false]);
            assert!(test.host.events().is_empty());
            test.core.shutdown();
        }
    }

    /// Else it types its character, as any other time.
    #[test]
    fn a_is_taken_only_when_audio_can_be_sent() {
        for (output_mode, save_audio_clips, sends) in [
            (OutputMode::AutoPaste, true, true),
            (OutputMode::CopyAndPaste, true, true),
            (OutputMode::CopyClipboard, true, false),
            (OutputMode::SaveOnly, true, false),
            (OutputMode::AutoPaste, false, false),
        ] {
            let test = engine();
            let what = format!("{output_mode:?}, clips {save_audio_clips}");
            {
                let db = test.core.backend().db().unwrap();
                let mut settings = db.get_settings().unwrap();
                settings.output_mode = output_mode;
                settings.save_audio_clips = save_audio_clips;
                db.save_settings(&settings).unwrap();
            }
            letters(&test).begin_hold();
            sync(&test.core);
            assert_eq!(registered(&test, NONE), [true, sends], "{what}");
            letters(&test).end_hold();
            let taken = take(&test.core, "one", false);
            assert_eq!(registered(&test, NONE), [true, sends], "{what}");
            assert_eq!(taken.works.voice, sends, "{what}");
            drop(taken);
            test.core.shutdown();
        }
    }

    /// The first letter of the hold stops the recording; the keys stay taken
    /// for whichever of the two lasts longer.
    #[test]
    fn a_hold_while_a_recording_runs_shares_its_letters() {
        let test = engine();
        let taken = take(&test.core, "one", false);
        letters(&test).begin_hold();
        sync(&test.core);
        assert_eq!(letters(&test).tap(), Tap::Hold);
        assert_eq!(letters(&test).tap(), Tap::Nothing);
        drop(taken);
        assert_eq!(registered(&test, NONE), [true, true]);
        assert!(letters(&test).end_hold());
        sync(&test.core);
        assert_eq!(registered(&test, NONE), [false, false]);
        assert_eq!(test.host.calls().len(), 4, "each asked for once");
        test.core.shutdown();
    }

    /// The next recording starts before the watch of the last one has ended.
    #[test]
    fn the_end_of_one_recording_leaves_the_letters_of_the_next() {
        let test = engine();
        let one = take(&test.core, "one", false);
        let two = take(&test.core, "two", false);
        drop(one);
        assert_eq!(registered(&test, NONE), [true, true]);
        assert_eq!(letters(&test).tap(), Tap::Switch);
        drop(two);
        assert_eq!(registered(&test, NONE), [false, false]);
        test.core.shutdown();
    }

    #[test]
    fn a_letter_that_could_not_be_released_is_tried_again() {
        let test = engine();
        let taken = take(&test.core, "one", false);
        test.host.fail(Failing::UnregisterShortcut);
        drop(taken);
        assert_eq!(letters(&test).tap(), Tap::Nothing, "it does nothing");
        let asked = |test: &TestCore| test.host.calls().len();
        assert_eq!(asked(&test), 4);
        sync(&test.core);
        assert_eq!(asked(&test), 6);
        test.core.shutdown();
    }
}
