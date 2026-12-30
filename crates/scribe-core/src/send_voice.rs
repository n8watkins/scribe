//! What becomes of the recording that runs: text, a note, or its audio. One of
//! the three at a time, as the pill shows it, and the one it is at the stop
//! counts.
//!
//! Two letters choose while it records (`letter_keys` takes them from the app
//! in front): Q makes it a note, or text again when it is one, A makes it
//! audio, or text again ([`choose`]). It goes on recording. The same letters
//! tapped while the toggle key is held stop it as that, whatever it was, or
//! start one as that ([`Intent::ToggleNote`], [`Intent::ToggleVoice`]).
//!
//! Shift, from before the letters, still chooses between text and voice:
//!
//! - Shift held when hold-to-talk starts a recording: voice. With the toggle
//!   key Shift types "~", which is not for Scribe
//!   ([`hotkeys::toggle_press_is_ours`]); but where that key acts as it comes
//!   up, a Shift pressed after it and still held by then counts.
//! - Shift held when the person stops it, or let go by itself just before
//!   ([`LET_GO_TOGETHER`]): voice.
//! - Shift tapped in between: the other one of the two, however soon the stop
//!   follows. A tap is Shift down and up again within [`TAP`], with no other
//!   key or mouse button down with it, nor down when it is seen up, apart from
//!   the keys that started the recording.
//! - Shift held longer by itself changes nothing once it is let go. Until then
//!   it is voice, because a stop then would find it held.
//!
//! What the pill shows is what is sent ([`VoiceSendEvent::Recording`]), and
//! nothing else is asked. Shift used for something else while a recording runs
//! (a capital letter, Shift+click, Ctrl+Shift) counts for nothing, so typing
//! during a dictation never turns it into a sound file ([`Choice`]). A note is
//! saved, never pasted, so Shift changes nothing while it is one.
//!
//! The keyboard is read, and the letters are taken, only while a recording
//! that could go out as voice or become a note runs, by one thread that ends
//! with it ([`watch`]), and only in an app that sends voice
//! ([`crate::host::Host::sends_voice`]) or has the letters
//! ([`crate::host::Host::letters_choose`]) and takes hotkeys. Only Windows can
//! read it (`platform::keys_down`); elsewhere every dictation is text.
//!
//! A second dictation can record while the first is being finished
//! (`next_dictation`), so each choice belongs to its recording's session, is
//! final at that recording's stop, and is taken by its output ([`take`]).
//! Whether it is a note is part of the stopped recording from then on
//! ([`SendVoice::is_note`]).

use std::{
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant},
};

use global_hotkey::hotkey::HotKey;
use serde::Serialize;

use crate::{
    app_state::AppStatus,
    core::Core,
    dictation_worker::Intent,
    events::{CoreEvent, RecordingNotePayload},
    hotkeys,
    letter_keys::{self, Letter, Works},
    settings::{AppSettings, OutputMode},
};

/// How often the keys are looked at while a recording runs.
const POLL: Duration = Duration::from_millis(20);

/// The longest a tap of Shift takes, a slow one included. Held longer, it is
/// used for something, maybe for something that can't be seen here: the mouse
/// wheel is no key.
const TAP: Duration = Duration::from_millis(400);

/// A Shift held for longer than a tap and let go this shortly before a stop
/// was held at the end: a chord's keys never come up at the same moment.
const LET_GO_TOGETHER: Duration = Duration::from_millis(150);

/// Choices kept for outputs that have not come yet. Two recordings can wait at
/// most; one that is never output (too short, nothing heard) is pushed out.
const KEPT: usize = 4;

/// What the voice of a dictation came to, for the pill.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "state",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum VoiceSendEvent {
    /// The recording that runs would go out as voice now, or as text again.
    Recording { voice: bool },
    /// The app in front took the recording.
    Sent {
        transcript_id: String,
        duration_ms: u64,
        bytes: u64,
    },
    /// The voice could not be sent, so the text goes out as usual.
    TextInstead { transcript_id: String, why: NoVoice },
}

/// Why a dictation meant as voice went out as text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NoVoice {
    /// "Save audio clips" is off, so there is no recording to send.
    NotKept,
    /// This recording is not on the PC any more, or never was: its timer or
    /// the user deleted it, or saving audio was off when it was made.
    Gone,
    /// The file could not be made.
    Failed,
    /// Another program had the clipboard, or what is on it could not have been
    /// put back.
    ClipboardInUse,
    /// A terminal is in front: it has no use for a sound file.
    Terminal,
    /// The app in front did not read the file.
    NotTaken,
    /// Something read the file, but not the app in front as far as Scribe can
    /// tell. The text follows, so nothing is lost.
    Unsure,
}

impl NoVoice {
    /// In a few words, for the pill.
    pub fn label(self) -> &'static str {
        match self {
            NoVoice::NotKept | NoVoice::Gone => "Typed instead · no recording kept",
            NoVoice::Failed => "Typed instead · no audio file",
            NoVoice::ClipboardInUse => "Typed instead · clipboard in use",
            NoVoice::Terminal => "Typed instead · terminals take text",
            NoVoice::NotTaken => "Typed instead · this app takes text",
            NoVoice::Unsure => "Typed too · audio may not be there",
        }
    }

    /// In a sentence, before the one about the text.
    pub fn message(self) -> &'static str {
        match self {
            NoVoice::NotKept => {
                "Scribe sent text instead of your audio, because saving audio is turned off."
            }
            NoVoice::Gone => {
                "Scribe sent text instead of your audio, because no recording of it is kept on this PC."
            }
            NoVoice::Failed => {
                "Scribe sent text instead of your audio, because it couldn't make the sound file."
            }
            NoVoice::ClipboardInUse => {
                "Scribe sent text instead of your audio, because it couldn't use the clipboard."
            }
            NoVoice::Terminal => {
                "Scribe sent text instead of your audio, because terminals don't take sound files."
            }
            NoVoice::NotTaken => {
                "Scribe sent text instead of your audio, because this app didn't take the sound file."
            }
            NoVoice::Unsure => {
                "Scribe couldn't tell whether this app took your audio, so it sent the text too."
            }
        }
    }
}

/// The keys and mouse buttons that are down, by their Windows key codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Keys([u64; 4]);

/// Shift, and the left and the right one.
const SHIFT: [u8; 3] = [0x10, 0xA0, 0xA1];

impl Keys {
    pub fn press(&mut self, key: u8) {
        self.0[usize::from(key >> 6)] |= 1 << (key & 63);
    }

    fn holds(self, key: u8) -> bool {
        self.0[usize::from(key >> 6)] & (1 << (key & 63)) != 0
    }

    fn any(self, keys: &[u8]) -> bool {
        keys.iter().any(|key| self.holds(*key))
    }

    fn shift(self) -> bool {
        self.any(&SHIFT)
    }

    /// The modifiers among them. Windows has a code for either Ctrl or Alt, and
    /// one each for the left and the right one; for Win only those two.
    pub(crate) fn modifiers(self) -> hotkeys::ModifierChord {
        hotkeys::ModifierChord {
            ctrl: self.any(&[0x11, 0xA2, 0xA3]),
            shift: self.shift(),
            alt: self.any(&[0x12, 0xA4, 0xA5]),
            win: self.any(&[0x5B, 0x5C]),
        }
    }

    /// Every key but Shift.
    fn others(mut self) -> Self {
        for key in SHIFT {
            self.0[usize::from(key >> 6)] &= !(1 << (key & 63));
        }
        self
    }

    fn both(self, other: Self) -> Self {
        Self(std::array::from_fn(|i| self.0[i] & other.0[i]))
    }

    fn without(self, other: Self) -> Self {
        Self(std::array::from_fn(|i| self.0[i] & !other.0[i]))
    }

    fn is_empty(self) -> bool {
        self.0 == [0; 4]
    }
}

/// The toggle key, which stops the recording.
#[derive(Debug, Clone, Copy)]
struct Toggle {
    key: u8,
    /// Shift with it stops it too, as voice: the app in front does not get the
    /// two ([`grab`]).
    with_shift: bool,
}

/// Text or voice for one recording, as its keys go by.
#[derive(Debug, Clone, Copy)]
struct Choice {
    /// Voice, whatever Shift does now.
    voice: bool,
    /// When Shift went down, while it is down.
    down: Option<Instant>,
    /// This hold of Shift has done its work, or belongs to another key.
    used: bool,
    /// Keys down since the start: the ones that started the recording. They
    /// are no use of Shift, so a tap of it counts during a hold of Ctrl+Win.
    own: Keys,
    /// When Shift was last let go after a hold of its own, too long for a tap.
    let_go: Option<Instant>,
    /// The toggle key, its presses judged as its watcher judges them.
    toggle: hotkeys::ToggleKey,
}

impl Choice {
    /// `voice`: Shift was held with the key that started the recording.
    fn start(voice: bool, keys: Keys, now: Instant) -> Self {
        Self {
            voice,
            down: keys.shift().then_some(now),
            used: true,
            own: keys.others(),
            let_go: None,
            toggle: hotkeys::ToggleKey::default(),
        }
    }

    /// Takes in the keys that are down `now`. Shift with a press of `toggle`
    /// that is for Scribe is a stop that means voice.
    fn look(&mut self, keys: Keys, toggle: Option<Toggle>, now: Instant) {
        self.own = self.own.both(keys);
        let others = keys.others().without(self.own);
        let shift = keys.shift();
        if shift && self.down.is_none() {
            self.down = Some(now);
            self.used = false;
            self.let_go = None;
        }
        // Shift still counts at the look that sees it up: a key first seen
        // there went down before Shift came up, as far as anyone can tell.
        if let Some(Toggle { key, with_shift }) = toggle {
            let held = hotkeys::ModifierChord {
                shift: self.down.is_some(),
                ..keys.modifiers()
            };
            let ours = || hotkeys::toggle_press_is_ours(held, with_shift);
            self.toggle.look(others.holds(key), ours);
        }
        let Some(down) = self.down else {
            return;
        };
        if self.toggle.is_held() && (shift || !self.used) {
            self.voice = true;
        }
        self.used |= !others.is_empty();
        if shift {
            return;
        }
        self.down = None;
        if self.used {
            return;
        }
        if now.duration_since(down) < TAP {
            self.voice = !self.voice;
        } else {
            self.let_go = Some(now);
        }
    }

    /// A letter says it: a Shift from before has no more say, held or not.
    fn set(&mut self, voice: bool) {
        self.voice = voice;
        self.let_go = None;
        self.used = true;
    }

    /// What a stop now would send, and what the pill shows.
    fn is_voice(&self) -> bool {
        self.voice || (self.down.is_some() && !self.used)
    }

    /// What the stop at `now` sends.
    fn at_stop(&self, now: Instant) -> bool {
        self.is_voice()
            || self
                .let_go
                .is_some_and(|at| now.duration_since(at) < LET_GO_TOGETHER)
    }
}

/// What becomes of one recording.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Goes {
    #[default]
    Text,
    Note,
    Voice,
}

impl Goes {
    fn as_note(note: bool) -> Self {
        if note {
            Self::Note
        } else {
            Self::Text
        }
    }
}

/// What the pill has to hear, if anything: what a recording was, and is now.
type News = Option<(Goes, Goes)>;

/// A recording whose choice is still open.
#[derive(Debug)]
struct Open {
    session_id: String,
    /// Saved as a note, whatever `choice` says.
    note: bool,
    /// Text or voice, when the text would be pasted.
    choice: Option<Choice>,
    toggle: Option<Toggle>,
    /// Hold-to-talk records it.
    held: bool,
    /// The letters that switch it.
    works: Works,
}

impl Open {
    fn goes_with(&self, voice: impl FnOnce(&Choice) -> bool) -> Goes {
        match &self.choice {
            _ if self.note => Goes::Note,
            Some(choice) if voice(choice) => Goes::Voice,
            _ => Goes::Text,
        }
    }

    /// What a stop now would do with it, and what the pill shows.
    fn goes(&self) -> Goes {
        self.goes_with(Choice::is_voice)
    }

    /// A letter says what it is. Voice only if the text would be pasted.
    fn set(&mut self, goes: Goes) {
        if goes == Goes::Voice && self.choice.is_none() {
            return;
        }
        self.note = goes == Goes::Note;
        if let Some(choice) = &mut self.choice {
            choice.set(goes == Goes::Voice);
        }
    }

    /// Takes in the keys that are down `now`.
    fn look(&mut self, keys: Keys, now: Instant) {
        if let Some(choice) = &mut self.choice {
            choice.look(keys, self.toggle, now);
        }
    }
}

/// A recording the pill does not show yet, because the dictation before it is
/// still being finished.
#[derive(Debug)]
struct Unseen {
    session_id: String,
    /// What the pill takes it for when it shows it.
    began: Goes,
}

#[derive(Debug, Default)]
struct State {
    /// The next recording starts as voice: Shift was held with the press that
    /// starts it, or the press was of A.
    start: bool,
    /// The next recording is held to talk.
    hold: bool,
    open: Option<Open>,
    decided: Vec<(String, Goes)>,
    unseen: Option<Unseen>,
}

impl State {
    fn is_unseen(&self, session_id: &str) -> bool {
        let unseen = self.unseen.as_ref();
        unseen.is_some_and(|unseen| unseen.session_id == session_id)
    }

    /// What the pill has to hear when it shows the recording.
    fn news(&self, session_id: &str, before: Goes, after: Goes) -> News {
        (before != after && !self.is_unseen(session_id)).then_some((before, after))
    }

    /// Has `change` say something new about the open recording.
    fn change(&mut self, change: impl FnOnce(&mut Open)) -> News {
        let open = self.open.as_mut()?;
        let before = open.goes();
        change(open);
        let after = open.goes();
        let session_id = open.session_id.clone();
        self.news(&session_id, before, after)
    }

    /// The stop of the open recording: its choice is final, and `asked`
    /// whatever it was, when the stop says one. Returns what the pill needs to
    /// hear when it shows another one.
    fn decide(&mut self, keys: Option<Keys>, now: Instant, asked: Option<Goes>) -> News {
        let mut open = self.open.take()?;
        let shown = open.goes();
        if let Some(keys) = keys {
            open.look(keys, now);
        }
        if let Some(goes) = asked {
            open.set(goes);
        }
        let goes = open.goes_with(|choice| choice.at_stop(now));
        let news = self.news(&open.session_id, shown, goes);
        self.decided.push((open.session_id, goes));
        if self.decided.len() > KEPT {
            self.decided.remove(0);
        }
        news
    }

    /// The recording `session_id`, while its choice is open.
    fn open(&mut self, session_id: &str) -> Option<&mut Open> {
        self.open
            .as_mut()
            .filter(|open| open.session_id == session_id)
    }

    /// What becomes of the recording `session_id`, open or decided.
    fn goes(&self, session_id: &str) -> Option<Goes> {
        let open = self.open.iter().map(|open| (&open.session_id, open.goes()));
        let decided = self.decided.iter().map(|(id, goes)| (id, *goes));
        open.chain(decided)
            .find(|(id, _)| *id == session_id)
            .map(|(_, goes)| goes)
    }
}

/// Which dictations go out as voice, and which are saved as notes; held by
/// the engine.
#[derive(Default)]
pub struct SendVoice {
    state: Mutex<State>,
    /// Tests: the keys that are down, in place of the machine's keyboard.
    #[cfg(test)]
    pub(crate) test_keys: Mutex<Option<Keys>>,
    /// The one test of the real keyboard (`letter_keys_proof`): it is read.
    #[cfg(test)]
    pub(crate) test_on_real_keys: std::sync::atomic::AtomicBool,
}

impl SendVoice {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn keys(&self) -> Option<Keys> {
        #[cfg(test)]
        if !self.on_real_keys() {
            return *self.test_keys.lock().unwrap();
        }
        crate::platform::keys_down()
    }

    #[cfg(test)]
    fn on_real_keys(&self) -> bool {
        self.test_on_real_keys
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Whether what was recorded as `session_id` is saved as a note, if that
    /// was chosen here: None leaves it what it was started as. Asked as its
    /// recording is stopped, so before [`take`].
    pub(crate) fn is_note(&self, session_id: &str) -> Option<bool> {
        let goes = self.lock().goes(session_id)?;
        Some(goes == Goes::Note)
    }
}

/// Whether a dictation's text is pasted. Where it is only copied or saved, its
/// recording is not sent either.
fn pastes(settings: &AppSettings) -> bool {
    matches!(
        settings.output_mode,
        OutputMode::AutoPaste | OutputMode::CopyAndPaste
    )
}

/// Whether a dictation can go out as voice with the settings as they are: it
/// is pasted, and its recording is kept ([`NoVoice::NotKept`]).
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn can_send(core: &Core) -> bool {
    core.host().sends_voice()
        && core
            .backend()
            .db()
            .and_then(|db| db.get_settings())
            .is_ok_and(|settings| pastes(&settings) && settings.save_audio_clips)
}

/// The keys, when this app may read them for this.
fn keys_of(core: &Core) -> Option<Keys> {
    let host = core.host();
    let chooses = host.sends_voice() || host.letters_choose();
    if !chooses || !host.hotkeys_enabled() {
        return None;
    }
    core.backend().send_voice().keys()
}

/// Whether Shift with the toggle key stops the recording that runs, as voice:
/// while its choice is open and the app in front does not get the two
/// ([`grab`]). Any other time they type "~" there.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn shift_stops(core: &Core) -> bool {
    records(core)
        && core
            .backend()
            .send_voice()
            .lock()
            .open
            .as_ref()
            .and_then(|open| open.toggle)
            .is_some_and(|toggle| toggle.with_shift)
}

/// The person asks for `intent`: a stop makes the choice of the recording that
/// runs final, a start remembers whether it is one of voice.
pub(crate) fn asked(core: &Core, intent: Intent) {
    let keys = keys_of(core);
    let runtime = core.hotkey_runtime();
    let sends_voice = core.host().sends_voice();
    let records = records(core);
    let mut state = core.backend().send_voice().lock();
    // One that ended by itself is not what this press stops.
    let mut changed = if records {
        None
    } else {
        state.decide(None, Instant::now(), None)
    };
    match intent {
        Intent::Toggle
        | Intent::ToggleNote
        | Intent::ToggleTransform
        | Intent::ToggleVoice
        | Intent::Stop
            if state.open.is_some() =>
        {
            let goes = match intent {
                Intent::ToggleNote if core.host().letters_choose() => Some(Goes::Note),
                Intent::ToggleVoice => Some(Goes::Voice),
                _ => None,
            };
            changed = state.decide(keys, Instant::now(), goes);
        }
        // With a transform recording it is only a stop.
        Intent::ToggleVoice if !records => {
            state.start = sends_voice;
            state.hold = false;
        }
        Intent::Toggle | Intent::StartHold if state.open.is_none() => {
            state.hold = intent == Intent::StartHold;
            state.start = sends_voice
                && hotkeys::shift_is_free(runtime, state.hold)
                && keys.is_some_and(Keys::shift);
        }
        Intent::Cancel => state.open = None,
        Intent::StartFromTray | Intent::ToggleNote => {
            state.start = false;
            state.hold = false;
        }
        _ => {}
    }
    drop(state);
    tell(core, changed);
}

/// The recording `session_id` ends without a key press (silence, the time
/// limit, a lost microphone, a button): what the pill shows is what is sent.
/// Asked for one that ended before, it leaves the one that runs alone.
pub(crate) fn ended(core: &Core, session_id: &str) {
    let keys = keys_of(core);
    let changed = {
        let mut state = core.backend().send_voice().lock();
        if state.open(session_id).is_none() {
            return;
        }
        state.decide(keys, Instant::now(), None)
    };
    tell(core, changed);
}

/// [`began`] for a recording that starts while the dictation before it is
/// being finished: the pill hears of it once it [`shows`] it.
pub(crate) fn began_unseen(core: &Core, session_id: &str, is_note: bool) {
    core.backend().send_voice().lock().unseen = Some(Unseen {
        session_id: session_id.to_string(),
        began: Goes::as_note(is_note),
    });
    began(core, session_id, is_note);
}

/// The pill shows the recording that waited: it hears what becomes of it, and
/// which letters switch it.
pub(crate) fn shows(core: &Core) {
    let (news, works) = {
        let mut state = core.backend().send_voice().lock();
        let Some(Unseen { session_id, began }) = state.unseen.take() else {
            return;
        };
        let goes = state.goes(&session_id).unwrap_or(began);
        let works = state.open(&session_id).map(|open| open.works);
        (state.news(&session_id, began, goes), works)
    };
    tell(core, news);
    if let Some(works) = works.filter(|works| *works != Works::default()) {
        core.emit(CoreEvent::LetterKeys(works));
    }
}

/// A dictation or a note (never a transform or a test clip) records as
/// `session_id`: from now on Q and A choose, and Shift, if its text would be
/// pasted.
pub(crate) fn began(core: &Core, session_id: &str, is_note: bool) {
    let Some(keys) = keys_of(core) else {
        return;
    };
    let notes = core.host().letters_choose();
    if is_note && !notes {
        return;
    }
    let pastes = core
        .backend()
        .db()
        .and_then(|db| db.get_settings())
        .is_ok_and(|settings| pastes(&settings));
    let runtime = core.hotkey_runtime();
    let voices = core.host().sends_voice() && pastes;
    let toggle = hotkeys::toggle_key(runtime);
    let news = {
        let mut state = core.backend().send_voice().lock();
        // A second start of a recording that runs is not a start.
        if state.goes(session_id).is_some() {
            return;
        }
        let voice = std::mem::take(&mut state.start) && !is_note;
        let held = std::mem::take(&mut state.hold);
        // Without either, there is nothing to choose.
        if !voices && !notes {
            state.open = None;
            return;
        }
        let open = Open {
            session_id: session_id.to_string(),
            note: is_note,
            choice: voices.then(|| Choice::start(voice, keys, Instant::now())),
            toggle: toggle.map(|(_, key)| Toggle {
                key,
                with_shift: false,
            }),
            held,
            works: Works::default(),
        };
        let goes = open.goes();
        state.open = Some(open);
        state.news(session_id, Goes::as_note(is_note), goes)
    };
    tell(core, news);
    // Tests look themselves (`look`).
    if !cfg!(test) {
        let core = core.clone();
        let session_id = session_id.to_string();
        let watching = std::thread::Builder::new()
            .name("scribe-send-voice".to_string())
            .spawn(move || watch(&core, &session_id));
        if let Err(error) = watching {
            log::warn!("No key can change this recording: {error}");
        }
    }
}

/// Follows the keys until the recording's choice is final. Meanwhile Q and A
/// are Scribe's, and so is Shift+toggle key, as the toggle key alone always
/// is, for a dictation that Shift can change.
pub(crate) fn watch(core: &Core, session_id: &str) {
    // Q and A first: they are taken as soon as the recording runs.
    let _letters = take_letters(core, session_id);
    let shift = {
        let mut state = core.backend().send_voice().lock();
        let open = state.open(session_id);
        open.is_some_and(|open| open.choice.is_some() && !open.note)
    };
    let grabbed = hotkeys::toggle_key(core.hotkey_runtime())
        .filter(|_| shift)
        .and_then(|toggle| grab(core, session_id, toggle));
    while look(core, session_id) {
        std::thread::sleep(POLL);
    }
    if let Some(shortcut) = grabbed {
        if let Err(error) = core.host().unregister_shortcut(shortcut) {
            log::error!("Could not release Shift with the toggle key: {error}");
        }
    }
}

/// Takes Q and A from the app in front until what is returned is dropped, and
/// tells the pill which ones work. None in an app without them.
fn take_letters<'a>(core: &'a Core, session_id: &'a str) -> Option<letter_keys::Taken<'a>> {
    let choices = core.backend().send_voice();
    let held = {
        let mut state = choices.lock();
        state.open(session_id)?.held
    };
    if !core.host().letters_choose() {
        return None;
    }
    let letters = letter_keys::take(core, session_id, held);
    let tells = {
        let mut state = choices.lock();
        let seen = !state.is_unseen(session_id);
        let open = state.open(session_id);
        open.map(|open| open.works = letters.works).is_some() && seen
    };
    if tells && letters.works != Works::default() {
        core.emit(CoreEvent::LetterKeys(letters.works));
    }
    Some(letters)
}

/// Takes Shift with the toggle key from the app in front: it stops the
/// dictation, and its character must not land there. Returns the shortcut to
/// release. Refused (another program has it), it goes on typing its character
/// and is no stop.
fn grab(core: &Core, session_id: &str, (shortcut, key): (HotKey, u8)) -> Option<HotKey> {
    let shortcut = hotkeys::with_shift(shortcut);
    if let Err(error) = core.host().register_shortcut(shortcut) {
        log::info!("Shift with the toggle key types its character: {error}");
        return None;
    }
    let mut state = core.backend().send_voice().lock();
    if let Some(open) = state.open(session_id) {
        open.toggle = Some(Toggle {
            key,
            with_shift: true,
        });
    }
    Some(shortcut)
}

/// One look at the keys. False once there is nothing more to choose.
pub(crate) fn look(core: &Core, session_id: &str) -> bool {
    if !records(core) {
        // Its choice stays, for an output that is on its way.
        return false;
    }
    let keys = keys_of(core);
    let news = {
        let mut state = core.backend().send_voice().lock();
        if state.open(session_id).is_none() {
            return false;
        }
        state.change(|open| {
            if let Some(keys) = keys {
                open.look(keys, Instant::now());
            }
        })
    };
    tell(core, news);
    true
}

/// A letter was tapped while something records: it becomes that, or text again
/// when it is that already. It goes on recording.
pub(crate) fn choose(core: &Core, letter: Letter) {
    if !records(core) || !core.host().letters_choose() {
        return;
    }
    let chosen = match letter {
        Letter::Note => Goes::Note,
        Letter::Voice => Goes::Voice,
    };
    let mut state = core.backend().send_voice().lock();
    let news = state.change(|open| {
        let again = open.goes() == chosen;
        open.set(if again { Goes::Text } else { chosen });
    });
    drop(state);
    tell(core, news);
}

/// Whether anything records: the dictation, or the one that waits for it.
fn records(core: &Core) -> bool {
    core.backend().next_dictation().waits()
        || core
            .backend()
            .app_state()
            .is_ok_and(|machine| *machine.status() == AppStatus::Recording)
}

/// Tells the pill. What the recording is now comes first, and what it is no
/// more after it, so that the pill never shows it as text in between.
fn tell(core: &Core, news: News) {
    let Some((was, is)) = news else {
        return;
    };
    for (goes, on) in [(is, true), (was, false)] {
        match goes {
            Goes::Text => {}
            Goes::Note => core.emit(CoreEvent::RecordingNote(RecordingNotePayload { note: on })),
            Goes::Voice => core.emit(CoreEvent::VoiceSend(VoiceSendEvent::Recording {
                voice: on,
            })),
        }
    }
}

/// Whether the dictation recorded as `session_id` goes out as voice, which a
/// note never does. Asked once, by its output.
pub(crate) fn take(core: &Core, session_id: &str) -> bool {
    let mut state = core.backend().send_voice().lock();
    if state.open(session_id).is_some() {
        state.decide(None, Instant::now(), None);
    }
    let found = state.decided.iter().position(|(id, _)| id == session_id);
    found.is_some_and(|at| state.decided.remove(at).1 == Goes::Voice)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        app_state::AppEvent,
        core::test_core::TestCore,
        host::{Failing, Host as _},
    };
    use global_hotkey::hotkey::Code;

    const SHIFT_KEY: u8 = 0xA0;
    const CTRL: u8 = 0x11;
    const ALT: u8 = 0x12;
    const WIN: u8 = 0x5B;
    const TOGGLE: u8 = 0xC0;
    const A: u8 = 0x41;
    const MOUSE: u8 = 0x01;

    fn keys(down: &[u8]) -> Keys {
        let mut keys = Keys::default();
        for key in down {
            keys.press(*key);
        }
        keys
    }

    /// What is sent when the recording starts with `down[0]` (as voice when
    /// `voice`) and is stopped with the last of `down`, looks a tenth of a
    /// second apart: Shift down for one to three of them is a tap.
    fn sent(voice: bool, down: &[&[u8]]) -> bool {
        sent_when(true, voice, down)
    }

    /// [`sent`], when Shift with the toggle key is Scribe's (`with_shift`) or
    /// types its character.
    fn sent_when(with_shift: bool, voice: bool, down: &[&[u8]]) -> bool {
        let toggle = Toggle {
            key: TOGGLE,
            with_shift,
        };
        let (first, rest) = down.split_first().unwrap();
        let mut now = Instant::now();
        let mut choice = Choice::start(voice, keys(first), now);
        for keys_down in rest {
            now += Duration::from_millis(100);
            choice.look(keys(keys_down), Some(toggle), now);
        }
        choice.at_stop(now)
    }

    #[test]
    fn shift_with_the_start_or_the_stop_sends_voice() {
        // Hold-to-talk.
        assert!(!sent(false, &[&[CTRL, WIN], &[CTRL, WIN], &[CTRL]]));
        let with_shift: &[u8] = &[CTRL, WIN, SHIFT_KEY];
        assert!(sent(true, &[with_shift, with_shift, &[CTRL]]));
        assert!(sent(true, &[with_shift, &[CTRL, WIN], &[]]));
        assert!(sent(false, &[&[CTRL, WIN], with_shift]));
        assert!(sent(false, &[&[CTRL, WIN], with_shift, &[CTRL, SHIFT_KEY]]));
        // The toggle key.
        assert!(!sent(false, &[&[], &[TOGGLE], &[]]));
        assert!(sent(true, &[&[SHIFT_KEY], &[], &[TOGGLE], &[]]));
        assert!(sent(
            false,
            &[&[], &[SHIFT_KEY], &[SHIFT_KEY, TOGGLE], &[SHIFT_KEY], &[]]
        ));
        // Both: still voice, not a switch back.
        assert!(sent(
            true,
            &[&[], &[SHIFT_KEY], &[SHIFT_KEY, TOGGLE], &[TOGGLE], &[]]
        ));
    }

    #[test]
    fn a_tap_of_shift_switches_and_a_second_one_switches_back() {
        let hold: &[u8] = &[CTRL, WIN];
        let tap: &[u8] = &[CTRL, WIN, SHIFT_KEY];
        assert!(sent(false, &[hold, tap, hold, hold]));
        assert!(!sent(false, &[hold, tap, hold, tap, hold, hold]));
        // Started as voice: letting go of that Shift is no tap, the next is.
        assert!(sent(true, &[tap, hold, hold]));
        assert!(!sent(true, &[tap, hold, tap, hold, hold]));
    }

    #[test]
    fn shift_for_another_key_changes_nothing() {
        for other in [A, MOUSE, CTRL] {
            assert!(!sent(false, &[&[], &[SHIFT_KEY, other], &[]]), "{other}");
            assert!(!sent(false, &[&[], &[SHIFT_KEY], &[SHIFT_KEY, other], &[]]));
            assert!(!sent(false, &[&[], &[other], &[SHIFT_KEY, other], &[]]));
            // Shift kept down for the next capital, or let go last.
            assert!(!sent(
                false,
                &[&[], &[SHIFT_KEY, other], &[SHIFT_KEY], &[SHIFT_KEY]]
            ));
            assert!(sent(true, &[&[], &[SHIFT_KEY, other], &[SHIFT_KEY], &[]]));
        }
    }

    /// Typed quickly, a capital's letter is down for the first time at the
    /// look that sees Shift up.
    #[test]
    fn a_key_first_seen_as_shift_comes_up_was_pressed_with_it() {
        for voice in [false, true] {
            for other in [A, MOUSE, CTRL] {
                let capital: &[&[u8]] = &[&[], &[SHIFT_KEY], &[other], &[]];
                assert_eq!(sent(voice, capital), voice, "{other}");
                // Shift down again for the next one.
                let two: &[&[u8]] = &[&[], &[SHIFT_KEY], &[other], &[SHIFT_KEY], &[other], &[]];
                assert_eq!(sent(voice, two), voice, "{other}");
            }
            // The toggle key: a stop with Shift.
            assert!(sent(voice, &[&[], &[SHIFT_KEY], &[TOGGLE], &[]]));
            // Unless that Shift was for a letter.
            let typed: &[&[u8]] = &[&[], &[SHIFT_KEY, A], &[TOGGLE], &[]];
            assert_eq!(sent(voice, typed), voice);
        }
    }

    /// Ctrl+Shift+backquote opens a terminal in VS Code, also when Ctrl is let
    /// go first: the app gets it, and it is no stop.
    #[test]
    fn the_toggle_key_with_more_than_shift_is_no_stop() {
        for voice in [false, true] {
            for more in [CTRL, ALT, WIN] {
                let all: &[u8] = &[more, SHIFT_KEY, TOGGLE];
                let typed: &[&[u8]] = &[&[], &[more, SHIFT_KEY], all, &[SHIFT_KEY, TOGGLE], &[]];
                assert_eq!(sent(voice, typed), voice, "{more}");
            }
            // Nor is it one while Ctrl+Win is held to talk.
            let typed: &[u8] = &[CTRL, WIN, SHIFT_KEY, TOGGLE];
            assert_eq!(sent(voice, &[&[CTRL, WIN], typed, &[CTRL, WIN]]), voice);
        }
    }

    /// Where Shift with the toggle key is not Scribe's, it types "~". The key
    /// alone stops the recording there too, and Shift can still join it.
    #[test]
    fn a_typed_tilde_changes_nothing() {
        let both: &[u8] = &[SHIFT_KEY, TOGGLE];
        for voice in [false, true] {
            let slowly: &[&[u8]] = &[&[], &[SHIFT_KEY], both, &[SHIFT_KEY], &[]];
            let shift_up_first: &[&[u8]] = &[&[], both, &[TOGGLE], &[]];
            let quickly: &[&[u8]] = &[&[], &[SHIFT_KEY], &[TOGGLE], &[]];
            for typed in [slowly, shift_up_first, quickly] {
                assert_eq!(sent_when(false, voice, typed), voice);
            }
            assert!(sent_when(
                false,
                voice,
                &[&[], &[TOGGLE], both, &[SHIFT_KEY]]
            ));
        }
    }

    #[test]
    fn a_modifier_is_known_by_each_of_its_codes() {
        let codes: [(&[u8], &str); 4] = [
            (&[0x11, 0xA2, 0xA3], "Ctrl"),
            (&[0x10, 0xA0, 0xA1], "Shift"),
            (&[0x12, 0xA4, 0xA5], "Alt"),
            (&[0x5B, 0x5C], "Win"),
        ];
        for (codes, modifier) in codes {
            for code in codes {
                assert_eq!(keys(&[*code]).modifiers().label(), modifier, "{code:#x}");
            }
        }
        assert_eq!(keys(&[A, MOUSE, TOGGLE]).modifiers().label(), "");
    }

    /// Shift by itself for `held` ms during hold-to-talk: what the pill shows
    /// while it is down and once it is up, and what a stop `after` ms later
    /// sends.
    fn shift_alone(voice: bool, held: u64, after: u64) -> [bool; 3] {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let talk = keys(&[CTRL, WIN]);
        let mut choice = Choice::start(voice, talk, start);
        choice.look(keys(&[CTRL, WIN, SHIFT_KEY]), None, at(1_000));
        let down = choice.is_voice();
        choice.look(talk, None, at(1_000 + held));
        let up = choice.is_voice();
        [down, up, choice.at_stop(at(1_000 + held + after))]
    }

    #[test]
    fn a_tap_is_final_however_soon_the_stop_follows() {
        for after in [0, 5, 140, 5_000] {
            assert_eq!(shift_alone(true, 80, after), [true, false, false]);
            assert_eq!(shift_alone(false, 80, after), [true, true, true]);
        }
    }

    #[test]
    fn a_long_hold_let_go_with_the_stop_was_held_at_the_end() {
        for voice in [false, true] {
            for after in [0, 5, 140] {
                assert_eq!(shift_alone(voice, 2_000, after), [true, voice, true]);
            }
        }
    }

    /// Shift with the mouse wheel, which can't be seen.
    #[test]
    fn a_long_hold_let_go_before_the_end_changes_nothing() {
        for voice in [false, true] {
            for after in [150, 5_000] {
                assert_eq!(shift_alone(voice, 2_000, after), [true, voice, voice]);
            }
        }
    }

    #[test]
    fn shift_held_past_the_length_of_a_tap_is_no_tap() {
        assert_eq!(shift_alone(false, 399, 5_000), [true, true, true]);
        assert_eq!(shift_alone(false, 400, 5_000), [true, false, false]);
    }

    /// A long hold was not the end once Shift goes down again after it.
    #[test]
    fn what_shift_does_after_a_long_hold_decides() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        // A tap back to text, and a capital during one that is text.
        let after: [(bool, &[u8]); 2] = [(true, &[SHIFT_KEY]), (false, &[SHIFT_KEY, A])];
        for (voice, again) in after {
            let mut choice = Choice::start(voice, keys(&[]), start);
            choice.look(keys(&[SHIFT_KEY]), None, at(1_000));
            choice.look(keys(&[]), None, at(3_000));
            assert!(choice.at_stop(at(3_020)));
            choice.look(keys(again), None, at(3_040));
            choice.look(keys(&[]), None, at(3_080));
            assert!(!choice.at_stop(at(3_100)));
        }
    }

    /// A dictation, as most here are.
    fn began(core: &Core, session_id: &str) {
        super::began(core, session_id, false);
    }

    fn press(core: &Core, down: &[u8]) {
        *core.backend().send_voice().test_keys.lock().unwrap() = Some(keys(down));
    }

    /// A keyboard, and an engine that records.
    fn recording() -> TestCore {
        let test = TestCore::new();
        test.host.turn_voice(true);
        press(&test.core, &[]);
        let state = test.core.backend();
        state
            .transition_app_state(AppEvent::StartRecording)
            .unwrap();
        test
    }

    fn told(test: &TestCore) -> Vec<bool> {
        let events = test.host.events();
        let told = events.iter().filter_map(|event| match event {
            CoreEvent::VoiceSend(VoiceSendEvent::Recording { voice }) => Some(*voice),
            _ => None,
        });
        told.collect()
    }

    #[test]
    fn the_pill_hears_of_each_change_at_once() {
        let test = recording();
        let core = &test.core;
        asked(core, Intent::StartHold);
        began(core, "one");
        assert!(told(&test).is_empty(), "text is what the pill shows anyway");
        press(core, &[SHIFT_KEY]);
        assert!(look(core, "one"));
        assert!(look(core, "one"));
        assert_eq!(told(&test), [true]);
        press(core, &[SHIFT_KEY, A]);
        look(core, "one");
        assert_eq!(told(&test), [true, false]);
        press(core, &[]);
        asked(core, Intent::Stop);
        assert!(!look(core, "one"), "the choice is final");
        assert!(!take(core, "one"));
        test.core.shutdown();
    }

    #[test]
    fn each_of_two_recordings_keeps_its_own_choice() {
        let test = recording();
        let core = &test.core;
        press(core, &[SHIFT_KEY]);
        asked(core, Intent::StartHold);
        began(core, "one");
        assert_eq!(told(&test), [true]);
        asked(core, Intent::Stop);
        // The next one starts, as text, before the first is output.
        press(core, &[]);
        asked(core, Intent::Toggle);
        began(core, "two");
        assert!(take(core, "one"));
        assert!(!take(core, "one"), "asked once");
        // A late stop of the first one is not the end of the second.
        ended(core, "one");
        press(core, &[SHIFT_KEY]);
        look(core, "two");
        press(core, &[]);
        look(core, "two");
        assert_eq!(told(&test), [true, true]);
        ended(core, "two");
        assert!(take(core, "two"));
        assert!(!take(core, "never recorded"));
        test.core.shutdown();
    }

    /// The pill still shows the dictation before: green for the one that
    /// waits would tell of the wrong one.
    #[test]
    fn a_recording_that_waits_is_told_of_when_the_pill_shows_it() {
        let shift: &[u8] = &[SHIFT_KEY];
        for (stopped, tapped) in [(false, false), (true, false), (false, true)] {
            let test = recording();
            let core = &test.core;
            press(core, shift);
            asked(core, Intent::Toggle);
            began_unseen(core, "two", false);
            if tapped {
                for down in [&[], shift, &[]] {
                    press(core, down);
                    look(core, "two");
                }
            }
            if stopped {
                asked(core, Intent::Stop);
            }
            assert!(told(&test).is_empty());
            shows(core);
            let voice: &[bool] = if tapped { &[] } else { &[true] };
            assert_eq!(told(&test), voice);
            shows(core);
            assert_eq!(told(&test), voice, "told once");
            if !tapped {
                assert!(take(core, "two"));
            }
            test.core.shutdown();
        }
    }

    /// The microphone failed: the next press starts, whatever was open.
    #[test]
    fn a_press_after_a_recording_that_ended_by_itself_is_a_start() {
        let test = recording();
        let core = &test.core;
        began(core, "one");
        let state = core.backend();
        state.transition_app_state(AppEvent::StopRecording).unwrap();
        press(core, &[SHIFT_KEY]);
        asked(core, Intent::Toggle);
        began(core, "two");
        assert!(!take(core, "one"));
        assert!(take(core, "two"));
        test.core.shutdown();
    }

    /// With the toggle key that is as it comes up: Shift went down after it.
    #[test]
    fn a_start_counts_the_shift_held_as_its_key_acts() {
        let test = recording();
        let core = &test.core;
        press(core, &[SHIFT_KEY]);
        asked(core, Intent::Toggle);
        press(core, &[]);
        // Asked to start again while it starts: the same recording.
        began(core, "one");
        began(core, "one");
        assert_eq!(told(&test), [true]);
        asked(core, Intent::Toggle);
        assert!(take(core, "one"));
        // Not left over for a start from the tray.
        press(core, &[SHIFT_KEY]);
        asked(core, Intent::StartFromTray);
        press(core, &[]);
        began(core, "two");
        ended(core, "two");
        assert!(!take(core, "two"));
        test.core.shutdown();
    }

    /// The default toggle key, as [`grab`] takes it.
    fn backquote() -> (HotKey, u8) {
        (HotKey::new(None, Code::Backquote), TOGGLE)
    }

    /// Any other time Shift with the toggle key types "~".
    #[test]
    fn shift_with_the_toggle_key_stops_only_while_the_choice_is_open() {
        for end in ["stopped", "ended by itself", "discarded"] {
            let test = recording();
            let core = &test.core;
            assert!(!shift_stops(core), "a transform, say");
            began(core, "one");
            assert!(!shift_stops(core), "the app still gets it");

            let shortcut = grab(core, "one", backquote()).unwrap();
            assert_eq!(shortcut, hotkeys::with_shift(backquote().0));
            assert!(core.host().is_shortcut_registered(shortcut));
            assert!(shift_stops(core));

            match end {
                "stopped" => {
                    press(core, &[SHIFT_KEY, TOGGLE]);
                    asked(core, Intent::Toggle);
                    assert!(take(core, "one"), "as voice");
                }
                "ended by itself" => {
                    let state = core.backend();
                    state.transition_app_state(AppEvent::StopRecording).unwrap();
                }
                _ => asked(core, Intent::Cancel),
            }
            assert!(!shift_stops(core), "{end}");
            test.core.shutdown();
        }
    }

    /// Another program has Shift with the toggle key.
    #[test]
    fn where_shift_with_the_toggle_key_is_refused_it_types_its_character() {
        let test = recording();
        let core = &test.core;
        began(core, "one");
        test.host.fail(Failing::RegisterShortcut);
        assert_eq!(grab(core, "one", backquote()), None);
        assert!(!shift_stops(core));
        for down in [&[SHIFT_KEY] as &[u8], &[SHIFT_KEY, TOGGLE], &[]] {
            press(core, down);
            look(core, "one");
        }
        asked(core, Intent::Stop);
        assert!(!take(core, "one"));
        test.core.shutdown();
    }

    #[test]
    fn a_discarded_recording_leaves_no_choice() {
        let test = recording();
        let core = &test.core;
        began(core, "one");
        asked(core, Intent::Cancel);
        assert!(!look(core, "one"));
        assert!(!take(core, "one"));
        test.core.shutdown();
    }

    /// [`recording`] in an app where Q and A choose, as the native one.
    fn recording_with_letters() -> TestCore {
        let test = recording();
        test.host.turn_letters_on();
        test
    }

    const Q: Letter = Letter::Note;
    const A_KEY: Letter = Letter::Voice;

    /// What the pill shows after each thing it was told, starting from what
    /// it shows when the recording begins.
    fn shown(test: &TestCore, began_as: Goes) -> Vec<Goes> {
        let (mut voice, mut note) = (false, began_as == Goes::Note);
        let mut shown = vec![began_as];
        for event in test.host.events() {
            match event {
                CoreEvent::VoiceSend(VoiceSendEvent::Recording { voice: on }) => voice = on,
                CoreEvent::RecordingNote(payload) => note = payload.note,
                _ => continue,
            }
            // As the pill draws it: a note first.
            let now = match (note, voice) {
                (true, _) => Goes::Note,
                (_, true) => Goes::Voice,
                _ => Goes::Text,
            };
            if shown.last() != Some(&now) {
                shown.push(now);
            }
        }
        shown
    }

    /// What was decided for `session_id`.
    fn became(core: &Core, session_id: &str) -> Goes {
        let is_note = core.backend().send_voice().is_note(session_id).unwrap();
        let voice = take(core, session_id);
        assert!(!(is_note && voice), "a note is never sent as voice");
        match (is_note, voice) {
            (true, _) => Goes::Note,
            (_, true) => Goes::Voice,
            _ => Goes::Text,
        }
    }

    /// One at a time, and the same letter again goes back to text, whether it
    /// began as a dictation or as a note. The pill sees each change once, and
    /// never text in between two others.
    #[test]
    fn q_and_a_switch_between_text_note_and_audio() {
        use Goes::{Note, Text, Voice};
        let cases: [(bool, &[Letter], &[Goes]); 9] = [
            (false, &[], &[Text]),
            (false, &[Q], &[Text, Note]),
            (false, &[Q, Q], &[Text, Note, Text]),
            (false, &[A_KEY, A_KEY], &[Text, Voice, Text]),
            (
                false,
                &[Q, A_KEY, Q, A_KEY],
                &[Text, Note, Voice, Note, Voice],
            ),
            (false, &[A_KEY, Q, Q], &[Text, Voice, Note, Text]),
            (true, &[], &[Note]),
            (true, &[Q], &[Note, Text]),
            (true, &[A_KEY, A_KEY, Q], &[Note, Voice, Text, Note]),
        ];
        for (is_note, taps, states) in cases {
            for by_itself in [false, true] {
                let test = recording_with_letters();
                let core = &test.core;
                super::began(core, "one", is_note);
                for (at, letter) in taps.iter().enumerate() {
                    choose(core, *letter);
                    assert_eq!(shown(&test, states[0]), states[..at + 2], "{taps:?}");
                    assert!(look(core, "one"), "it goes on recording");
                }
                if by_itself {
                    ended(core, "one");
                } else {
                    asked(core, Intent::Toggle);
                }
                assert_eq!(shown(&test, states[0]), states, "{taps:?}");
                assert_eq!(became(core, "one"), *states.last().unwrap(), "{taps:?}");
                choose(core, Q);
                assert_eq!(shown(&test, states[0]), states, "too late");
                test.core.shutdown();
            }
        }
    }

    /// The letters tapped with the toggle key held set what they say, and never
    /// switch it off.
    #[test]
    fn a_stop_with_a_letter_is_that_whatever_it_was() {
        for is_note in [false, true] {
            for before in [None, Some(Q), Some(A_KEY)] {
                for (intent, goes) in [
                    (Intent::ToggleNote, Goes::Note),
                    (Intent::ToggleVoice, Goes::Voice),
                ] {
                    let test = recording_with_letters();
                    let core = &test.core;
                    super::began(core, "one", is_note);
                    if let Some(letter) = before {
                        choose(core, letter);
                    }
                    asked(core, intent);
                    let seen = shown(&test, Goes::as_note(is_note));
                    assert_eq!(*seen.last().unwrap(), goes);
                    assert_eq!(became(core, "one"), goes, "{is_note}, {before:?}");
                    // Nothing is left over for the next one.
                    began(core, "two");
                    asked(core, Intent::Toggle);
                    assert_eq!(became(core, "two"), Goes::Text);
                    test.core.shutdown();
                }
            }
        }
    }

    /// Shift has no say in a note, nor in what a letter chose while it was
    /// held; a later tap of it does.
    #[test]
    fn a_letter_overrules_the_shift_from_before() {
        let test = recording_with_letters();
        let core = &test.core;
        press(core, &[SHIFT_KEY]);
        asked(core, Intent::StartHold);
        began(core, "one");
        choose(core, A_KEY);
        look(core, "one");
        press(core, &[]);
        look(core, "one");
        choose(core, Q);
        for down in [&[SHIFT_KEY] as &[u8], &[]] {
            press(core, down);
            look(core, "one");
        }
        choose(core, Q);
        use Goes::{Note, Text, Voice};
        assert_eq!(shown(&test, Text), [Text, Voice, Text, Note, Text]);
        for down in [&[SHIFT_KEY] as &[u8], &[]] {
            press(core, down);
            look(core, "one");
        }
        asked(core, Intent::Stop);
        assert_eq!(became(core, "one"), Voice);
        test.core.shutdown();
    }

    fn save(core: &Core, change: impl FnOnce(&mut AppSettings)) {
        let db = core.backend().db().unwrap();
        let mut settings = db.get_settings().unwrap();
        change(&mut settings);
        db.save_settings(&settings).unwrap();
    }

    /// Which of Q and A Scribe has, by themselves.
    fn taken(test: &TestCore) -> [bool; 2] {
        Letter::ALL.map(|letter| {
            let key = letter.key(global_hotkey::hotkey::Modifiers::empty());
            test.host.is_shortcut_registered(key)
        })
    }

    fn wait_for(what: &str, right: impl Fn() -> bool) {
        let started = Instant::now();
        while !right() {
            assert!(started.elapsed() < Duration::from_secs(10), "{what}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Whole recordings: the letters are Scribe's from the start to whatever
    /// ends it, and the pill hears which ones work.
    #[test]
    fn the_letters_are_let_go_with_every_end_of_the_recording() {
        for is_note in [false, true] {
            for end in ["stopped", "ended by itself", "discarded", "failed"] {
                let test = recording_with_letters();
                let core = &test.core;
                super::began(core, "one", is_note);
                std::thread::scope(|scope| {
                    scope.spawn(|| watch(core, "one"));
                    wait_for("the letters", || taken(&test) == [true, true]);
                    let state = core.backend();
                    match end {
                        "stopped" => asked(core, Intent::Toggle),
                        "ended by itself" => ended(core, "one"),
                        "discarded" => asked(core, Intent::Cancel),
                        _ => {
                            state.transition_app_state(AppEvent::StopRecording).unwrap();
                        }
                    }
                });
                assert_eq!(taken(&test), [false, false], "{end}");
                let events = test.host.events();
                let works = events.iter().filter_map(|event| match event {
                    CoreEvent::LetterKeys(works) => Some((works.note, works.voice)),
                    _ => None,
                });
                assert!(works.eq([(true, true)]), "{end}");
                test.core.shutdown();
            }
        }
    }

    /// Nothing is pasted, or no recording is kept: A types its letter, and the
    /// pill never tells anyone to press it.
    #[test]
    fn a_is_not_taken_when_no_audio_can_be_sent() {
        for copies in [false, true] {
            let test = recording_with_letters();
            let core = &test.core;
            save(core, |settings| {
                if copies {
                    settings.output_mode = OutputMode::CopyClipboard;
                } else {
                    settings.save_audio_clips = false;
                }
            });
            began(core, "one");
            std::thread::scope(|scope| {
                scope.spawn(|| watch(core, "one"));
                let told = || {
                    let events = test.host.events();
                    let works = events.iter().find_map(|event| match event {
                        CoreEvent::LetterKeys(works) => Some(*works),
                        _ => None,
                    });
                    works
                };
                wait_for("the pill to hear", || told().is_some());
                assert_eq!(taken(&test), [true, false]);
                assert_eq!(
                    told(),
                    Some(Works {
                        note: true,
                        voice: false
                    })
                );
                asked(core, Intent::Cancel);
            });
            test.core.shutdown();
        }
    }

    /// Q works whatever becomes of the text.
    #[test]
    fn q_makes_a_note_of_a_dictation_that_is_not_pasted() {
        let test = recording_with_letters();
        let core = &test.core;
        save(core, |settings| settings.output_mode = OutputMode::SaveOnly);
        press(core, &[SHIFT_KEY]);
        asked(core, Intent::StartHold);
        press(core, &[]);
        began(core, "one");
        choose(core, A_KEY);
        assert_eq!(shown(&test, Goes::Text), [Goes::Text]);
        choose(core, Q);
        asked(core, Intent::Stop);
        assert_eq!(became(core, "one"), Goes::Note);
        assert!(told(&test).is_empty());
        test.core.shutdown();
    }

    /// The pill still shows the dictation before the one that waits: once it
    /// shows that one, it hears what became of it meanwhile.
    #[test]
    fn a_waiting_recording_that_was_switched_is_told_of_when_the_pill_shows_it() {
        use Goes::{Note, Text, Voice};
        let cases: [(bool, &[Letter], Goes); 5] = [
            (false, &[Q], Note),
            (false, &[Q, A_KEY], Voice),
            (true, &[], Note),
            (true, &[Q], Text),
            (true, &[A_KEY], Voice),
        ];
        for (is_note, taps, goes) in cases {
            let test = recording_with_letters();
            let core = &test.core;
            began_unseen(core, "two", is_note);
            for letter in taps {
                choose(core, *letter);
            }
            std::thread::scope(|scope| {
                scope.spawn(|| watch(core, "two"));
                let works = || {
                    let mut state = core.backend().send_voice().lock();
                    state.open("two").map(|open| open.works)
                };
                wait_for("the letters", || works().unwrap() != Works::default());
                assert!(test.host.events().is_empty());
                shows(core);
                asked(core, Intent::Toggle);
            });
            let events = test.host.events();
            let letters = |event: &&CoreEvent| matches!(event, CoreEvent::LetterKeys(_));
            assert_eq!(events.iter().filter(letters).count(), 1);
            let seen = shown(&test, Goes::as_note(is_note));
            assert_eq!(*seen.last().unwrap(), goes, "{is_note}, {taps:?}");
            assert_eq!(became(core, "two"), goes, "{is_note}, {taps:?}");
            test.core.shutdown();
        }
    }

    /// Where the letters don't choose, or without hotkeys, a recording is what
    /// it was started as.
    #[test]
    fn without_the_letters_or_hotkeys_nothing_is_switched() {
        for no_hotkeys in [false, true] {
            let test = if no_hotkeys {
                recording_with_letters()
            } else {
                recording()
            };
            if no_hotkeys {
                test.host.turn_hotkeys_off();
            }
            let core = &test.core;
            for (id, is_note) in [("one", false), ("two", true)] {
                super::began(core, id, is_note);
                watch_until_stopped(core, id);
                let note = core.backend().send_voice().is_note(id);
                assert_ne!(note, Some(true), "{id}");
                assert!(!take(core, id), "{id}");
            }
            assert_eq!(test.host.calls(), []);
            assert!(test.host.events().is_empty());
            test.core.shutdown();
        }
    }

    /// Q and A are tapped, and Q ends it with the toggle key.
    fn watch_until_stopped(core: &Core, session_id: &str) {
        std::thread::scope(|scope| {
            scope.spawn(|| watch(core, session_id));
            for letter in Letter::ALL {
                choose(core, letter);
            }
            asked(core, Intent::ToggleNote);
        });
    }

    /// A with nothing recording: voice from the start, for the pill too. A
    /// tap of Shift makes it text again, and A at the end voice once more.
    #[test]
    fn a_starts_a_dictation_as_voice_that_shift_can_change() {
        for (shift_taps, a_stops, voice) in [
            (0, false, true),
            (1, false, false),
            (2, false, true),
            (1, true, true),
        ] {
            let test = recording();
            let core = &test.core;
            let state = core.backend();
            state
                .transition_app_state(AppEvent::CancelRecording)
                .unwrap();
            asked(core, Intent::ToggleVoice);
            state
                .transition_app_state(AppEvent::StartRecording)
                .unwrap();
            // The keys of the press are still down.
            press(core, &[TOGGLE, A]);
            began(core, "one");
            assert_eq!(told(&test), [true]);
            for down in [&[TOGGLE] as &[u8], &[]] {
                press(core, down);
                look(core, "one");
            }
            for _ in 0..shift_taps {
                for down in [&[SHIFT_KEY] as &[u8], &[]] {
                    press(core, down);
                    look(core, "one");
                }
            }
            press(core, &[TOGGLE, A]);
            asked(
                core,
                if a_stops {
                    Intent::ToggleVoice
                } else {
                    Intent::Toggle
                },
            );
            assert_eq!(*told(&test).last().unwrap(), voice, "{shift_taps} taps");
            assert_eq!(take(core, "one"), voice, "{shift_taps} taps, A {a_stops}");
            test.core.shutdown();
        }
    }

    /// A while a dictation records, whatever Shift did or does: voice, and
    /// the pill hears it once.
    #[test]
    fn a_sends_the_dictation_that_records_as_voice() {
        for tapped in [false, true] {
            let test = recording();
            let core = &test.core;
            asked(core, Intent::Toggle);
            began(core, "one");
            if tapped {
                for down in [&[SHIFT_KEY] as &[u8], &[]] {
                    press(core, down);
                    look(core, "one");
                }
            }
            press(core, &[TOGGLE, A]);
            look(core, "one");
            asked(core, Intent::ToggleVoice);
            assert_eq!(told(&test), [true], "told once");
            assert!(take(core, "one"));
            // Nothing is left over for the next one.
            press(core, &[]);
            asked(core, Intent::Toggle);
            began(core, "two");
            asked(core, Intent::Toggle);
            assert!(!take(core, "two"));
            test.core.shutdown();
        }
    }

    /// The text is only copied or saved, or the app sends no voice: a stop,
    /// or a start, like the toggle key's.
    #[test]
    fn a_is_the_toggle_key_where_nothing_is_sent_as_voice() {
        for mode in [Some(OutputMode::CopyClipboard), None] {
            let test = recording();
            let core = &test.core;
            if let Some(mode) = &mode {
                let db = core.backend().db().unwrap();
                let mut settings = db.get_settings().unwrap();
                settings.output_mode = mode.clone();
                db.save_settings(&settings).unwrap();
            } else {
                test.host.turn_voice(false);
            }
            assert!(!can_send(core));
            for id in ["one", "two"] {
                asked(core, Intent::ToggleVoice);
                began(core, id);
                asked(core, Intent::ToggleVoice);
                assert!(!take(core, id), "{mode:?}");
            }
            assert!(told(&test).is_empty(), "{mode:?}");
            test.core.shutdown();
        }
    }

    #[test]
    fn without_a_paste_or_without_the_feature_every_dictation_is_text() {
        let mut test = recording();
        for case in ["saved only", "copied only", "off", "no hotkeys"] {
            let core = &test.core;
            let mut settings = core.backend().db().unwrap().get_settings().unwrap();
            settings.output_mode = match case {
                "saved only" => OutputMode::SaveOnly,
                "copied only" => OutputMode::CopyClipboard,
                _ => OutputMode::AutoPaste,
            };
            core.backend()
                .db()
                .unwrap()
                .save_settings(&settings)
                .unwrap();
            if case == "off" {
                test.host.turn_voice(false);
            }
            if case == "no hotkeys" {
                test.host.turn_hotkeys_off();
            }
            press(core, &[SHIFT_KEY]);
            asked(core, Intent::StartHold);
            began(core, "one");
            asked(core, Intent::Stop);
            assert!(!take(core, "one"), "{case}");
            assert!(told(&test).is_empty(), "{case}");
            test.core.shutdown();
            test = recording();
        }
        test.core.shutdown();
    }
}
