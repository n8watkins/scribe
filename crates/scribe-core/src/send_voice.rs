//! "Add Shift to send your voice": whether a dictation goes out as text or as
//! its recording, decided by the Shift key while it records.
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
//! during a dictation never turns it into a sound file ([`Choice`]).
//!
//! Alt chooses too: a tap saves the dictation as a note, the next one makes
//! it a dictation again ([`NoteTap`]), whatever happens to its text. A note
//! is saved, never pasted, so it wins over voice.
//!
//! The keyboard is read only while a recording that could go out as voice or
//! become a note runs, by one thread that ends with it ([`watch`]), and only
//! in an app that sends voice ([`crate::host::Host::sends_voice`]) or has the
//! note key ([`crate::host::Host::has_note_key`]) and takes hotkeys. Only
//! Windows can read it (`platform::keys_down`); elsewhere every dictation is
//! text.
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
    note_tap::NoteTap,
    settings::OutputMode,
};

/// How often the keys are looked at while a recording runs and none moves.
const POLL: Duration = Duration::from_millis(20);

/// How often after one moved, which is told of at once: a tap of Alt can be
/// over in 30 ms, and its menu must be kept shut before that.
#[cfg(windows)]
const NEAR: Duration = Duration::from_millis(5);

/// The longest a tap of Shift or Alt takes, a slow one included. Held longer,
/// it is used for something, maybe for something that can't be seen here: the
/// mouse wheel is no key.
pub(crate) const TAP: Duration = Duration::from_millis(400);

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
            NoVoice::NotKept => "Typed instead · no recording kept",
            NoVoice::Failed => "Typed instead · no voice file",
            NoVoice::ClipboardInUse => "Typed instead · clipboard in use",
            NoVoice::Terminal => "Typed instead · terminals take text",
            NoVoice::NotTaken => "Typed instead · this app takes text",
            NoVoice::Unsure => "Typed too · voice may not be there",
        }
    }

    /// In a sentence, before the one about the text.
    pub fn message(self) -> &'static str {
        match self {
            NoVoice::NotKept => {
                "Scribe sent text instead of your voice, because Save audio clips is off."
            }
            NoVoice::Failed => {
                "Scribe sent text instead of your voice, because it couldn't make the sound file."
            }
            NoVoice::ClipboardInUse => {
                "Scribe sent text instead of your voice, because it couldn't use the clipboard."
            }
            NoVoice::Terminal => {
                "Scribe sent text instead of your voice, because terminals don't take sound files."
            }
            NoVoice::NotTaken => {
                "Scribe sent text instead of your voice, because this app didn't take the sound file."
            }
            NoVoice::Unsure => {
                "Scribe couldn't tell whether this app took your voice, so it sent the text too."
            }
        }
    }
}

/// The keys and mouse buttons that are down, by their Windows key codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Keys([u64; 4]);

/// Shift, and the left and the right one.
const SHIFT: [u8; 3] = [0x10, 0xA0, 0xA1];
/// Alt, and the left and the right one.
const ALT: [u8; 3] = [0x12, 0xA4, 0xA5];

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

    pub(crate) fn alt(self) -> bool {
        self.any(&ALT)
    }

    /// The modifiers among them. Windows has a code for either Ctrl or Alt, and
    /// one each for the left and the right one; for Win only those two.
    pub(crate) fn modifiers(self) -> hotkeys::ModifierChord {
        hotkeys::ModifierChord {
            ctrl: self.any(&[0x11, 0xA2, 0xA3]),
            shift: self.shift(),
            alt: self.alt(),
            win: self.any(&[0x5B, 0x5C]),
        }
    }

    /// Every key but Shift.
    fn others(self) -> Self {
        self.but(&SHIFT)
    }

    /// Every key but Alt.
    pub(crate) fn but_alt(self) -> Self {
        self.but(&ALT)
    }

    fn but(mut self, keys: &[u8]) -> Self {
        for key in keys {
            self.0[usize::from(key >> 6)] &= !(1 << (key & 63));
        }
        self
    }

    pub(crate) fn both(self, other: Self) -> Self {
        Self(std::array::from_fn(|i| self.0[i] & other.0[i]))
    }

    pub(crate) fn without(self, other: Self) -> Self {
        Self(std::array::from_fn(|i| self.0[i] & !other.0[i]))
    }

    pub(crate) fn is_empty(self) -> bool {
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

/// What becomes of one recording. A note wins over voice.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Goes {
    voice: bool,
    note: bool,
}

/// What the pill has to hear, if anything.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct News {
    voice: Option<bool>,
    note: Option<bool>,
}

/// A recording whose choice is still open.
#[derive(Debug)]
struct Open {
    session_id: String,
    /// Text or voice, when the text would be pasted.
    choice: Option<Choice>,
    toggle: Option<Toggle>,
    /// Note or dictation, where Alt chooses.
    note: Option<NoteTap>,
}

impl Open {
    /// What a stop now would do with it, and what the pill shows.
    fn goes(&self) -> Goes {
        Goes {
            voice: self.choice.is_some_and(|choice| choice.is_voice()),
            note: self.note.is_some_and(|note| note.is_note()),
        }
    }

    /// Takes in the keys that are down `now`. True when a menu has to be kept
    /// shut ([`NoteTap::look`]).
    fn look(&mut self, keys: Keys, now: Instant) -> bool {
        if let Some(choice) = &mut self.choice {
            choice.look(keys, self.toggle, now);
        }
        self.note.as_mut().is_some_and(|note| note.look(keys, now))
    }
}

#[derive(Debug, Default)]
struct State {
    /// Shift was held with the press that starts the next recording.
    start: bool,
    open: Option<Open>,
    decided: Vec<(String, Goes)>,
    /// The session of a recording the pill does not show yet, because the
    /// dictation before it is still being finished.
    unseen: Option<String>,
}

impl State {
    /// What the pill has to hear when it shows the recording.
    fn news(&self, session_id: &str, before: Goes, after: Goes) -> News {
        if self.unseen.as_deref() == Some(session_id) {
            return News::default();
        }
        News {
            voice: (before.voice != after.voice).then_some(after.voice),
            note: (before.note != after.note).then_some(after.note),
        }
    }

    /// The stop of the open recording: its choice is final. Returns what the
    /// pill needs to hear when it shows the other one.
    fn decide(&mut self, keys: Option<Keys>, now: Instant) -> News {
        let Some(mut open) = self.open.take() else {
            return News::default();
        };
        let shown = open.goes();
        if let Some(keys) = keys {
            open.look(keys, now);
        }
        let goes = Goes {
            voice: open.choice.is_some_and(|choice| choice.at_stop(now)),
            ..open.goes()
        };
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
    /// Tests: a menu can't be kept shut.
    #[cfg(test)]
    test_menu_opens: std::sync::atomic::AtomicBool,
    /// The one test of the real keyboard (`note_key_proof`): it is read, and
    /// menus are kept shut on it.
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

    /// Keeps the Alt that is held from opening a menu
    /// (`platform::keep_menu_shut`). False when it may still open one.
    pub(crate) fn keep_menu_shut(&self) -> bool {
        #[cfg(test)]
        if !self.on_real_keys() {
            return !self
                .test_menu_opens
                .load(std::sync::atomic::Ordering::SeqCst);
        }
        crate::platform::keep_menu_shut()
    }

    #[cfg(test)]
    fn on_real_keys(&self) -> bool {
        self.test_on_real_keys
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Whether the dictation recorded as `session_id` is saved as a note
    /// because of Alt or the note key. Asked as its recording is stopped, so
    /// before [`take`].
    pub(crate) fn is_note(&self, session_id: &str) -> bool {
        self.lock().goes(session_id).is_some_and(|goes| goes.note)
    }
}

/// The keys, when this app may read them for this.
fn keys_of(core: &Core) -> Option<Keys> {
    let host = core.host();
    let chooses = host.sends_voice() || host.has_note_key();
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
/// runs final, a start remembers whether Shift was held.
pub(crate) fn asked(core: &Core, intent: Intent) {
    let keys = keys_of(core);
    let runtime = core.hotkey_runtime();
    let sends_voice = core.host().sends_voice();
    let records = records(core);
    let mut state = core.backend().send_voice().lock();
    // One that ended by itself is not what this press stops.
    let mut changed = if records {
        News::default()
    } else {
        state.decide(None, Instant::now())
    };
    match intent {
        Intent::Toggle | Intent::ToggleNote | Intent::ToggleTransform | Intent::Stop
            if state.open.is_some() =>
        {
            changed = state.decide(keys, Instant::now());
        }
        Intent::Toggle | Intent::StartHold if state.open.is_none() => {
            state.start = sends_voice
                && hotkeys::shift_is_free(runtime, intent == Intent::StartHold)
                && keys.is_some_and(Keys::shift);
        }
        Intent::Cancel => state.open = None,
        Intent::StartFromTray => state.start = false,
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
        state.decide(keys, Instant::now())
    };
    tell(core, changed);
}

/// [`began`] for a recording that starts while the dictation before it is
/// being finished: the pill hears of it once it [`shows`] it.
pub(crate) fn began_unseen(core: &Core, session_id: &str) {
    core.backend().send_voice().lock().unseen = Some(session_id.to_string());
    began(core, session_id);
}

/// The pill shows the recording that waited: it hears what becomes of it.
pub(crate) fn shows(core: &Core) {
    let news = {
        let mut state = core.backend().send_voice().lock();
        let Some(session_id) = state.unseen.take() else {
            return;
        };
        let goes = state.goes(&session_id).unwrap_or_default();
        state.news(&session_id, Goes::default(), goes)
    };
    tell(core, news);
}

/// A dictation (never a note or a transform) records as `session_id`: from
/// now on Alt chooses, and Shift if its text would be pasted.
pub(crate) fn began(core: &Core, session_id: &str) {
    let Some(keys) = keys_of(core) else {
        return;
    };
    let pastes = core
        .backend()
        .db()
        .and_then(|db| db.get_settings())
        .is_ok_and(|settings| {
            matches!(
                settings.output_mode,
                OutputMode::AutoPaste | OutputMode::CopyAndPaste
            )
        });
    let runtime = core.hotkey_runtime();
    let voices = core.host().sends_voice() && pastes;
    let notes = core.host().has_note_key() && hotkeys::alt_is_free(runtime);
    let toggle = hotkeys::toggle_key(runtime);
    let news = {
        let mut state = core.backend().send_voice().lock();
        // A second start of a recording that runs is not a start.
        if state.goes(session_id).is_some() {
            return;
        }
        let voice = std::mem::take(&mut state.start) && voices;
        let now = Instant::now();
        state.open = (voices || notes).then(|| Open {
            session_id: session_id.to_string(),
            choice: voices.then(|| Choice::start(voice, keys, now)),
            note: notes.then(|| NoteTap::start(keys, now)),
            toggle: toggle.map(|(_, key)| Toggle {
                key,
                with_shift: false,
            }),
        });
        let goes = Goes { voice, note: false };
        state.news(session_id, Goes::default(), goes)
    };
    if !voices && !notes {
        return;
    }
    tell(core, news);
    // Tests look themselves (`look`).
    if !cfg!(test) {
        let core = core.clone();
        let session_id = session_id.to_string();
        let watching = std::thread::Builder::new()
            .name("scribe-send-voice".to_string())
            .spawn(move || watch(&core, &session_id));
        if let Err(error) = watching {
            log::warn!("Shift and Alt can't change this dictation: {error}");
        }
    }
}

/// Follows the keys until the recording's choice is final. Meanwhile
/// Shift+toggle key is Scribe's, as the toggle key alone always is, if Shift
/// has a choice to make.
pub(crate) fn watch(core: &Core, session_id: &str) {
    let mut state = core.backend().send_voice().lock();
    let voices = state
        .open(session_id)
        .is_some_and(|open| open.choice.is_some());
    drop(state);
    let grabbed = hotkeys::toggle_key(core.hotkey_runtime())
        .filter(|_| voices)
        .and_then(|toggle| grab(core, session_id, toggle));
    #[cfg(windows)]
    {
        crate::platform::listen_for_keys();
        crate::platform::keys().look_while(NEAR, POLL, || look(core, session_id));
    }
    #[cfg(not(windows))]
    while look(core, session_id) {
        std::thread::sleep(POLL);
    }
    if let Some(shortcut) = grabbed {
        if let Err(error) = core.host().unregister_shortcut(shortcut) {
            log::error!("Could not release Shift with the toggle key: {error}");
        }
    }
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
    let choices = core.backend().send_voice();
    let (news, menu) = {
        let mut state = choices.lock();
        let Some(open) = state.open(session_id) else {
            return false;
        };
        let before = open.goes();
        let menu = keys.is_some_and(|keys| open.look(keys, Instant::now()));
        let after = open.goes();
        (state.news(session_id, before, after), menu)
    };
    // First of all: Alt may be let go any moment.
    if menu && !choices.keep_menu_shut() {
        let mut state = choices.lock();
        if let Some(note) = state.open(session_id).and_then(|open| open.note.as_mut()) {
            note.spoil();
        }
    }
    tell(core, news);
    true
}

/// The note key was pressed: the dictation that records, if one does, is
/// saved as a note by the stop that follows. A note stays one, and nothing
/// else that records can become one.
pub(crate) fn make_note(core: &Core) {
    if !records(core) {
        return;
    }
    let news = {
        let mut state = core.backend().send_voice().lock();
        let Some(open) = &mut state.open else {
            return;
        };
        let before = open.goes();
        if let Some(note) = &mut open.note {
            note.make_note();
        }
        let after = open.goes();
        let session_id = open.session_id.clone();
        state.news(&session_id, before, after)
    };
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

fn tell(core: &Core, news: News) {
    if let Some(voice) = news.voice {
        core.emit(CoreEvent::VoiceSend(VoiceSendEvent::Recording { voice }));
    }
    if let Some(note) = news.note {
        core.emit(CoreEvent::RecordingNote(RecordingNotePayload { note }));
    }
}

/// Whether the dictation recorded as `session_id` goes out as voice, which a
/// note never does. Asked once, by its output.
pub(crate) fn take(core: &Core, session_id: &str) -> bool {
    let mut state = core.backend().send_voice().lock();
    if state.open(session_id).is_some() {
        state.decide(None, Instant::now());
    }
    let found = state.decided.iter().position(|(id, _)| id == session_id);
    found.is_some_and(|at| {
        let (_, goes) = state.decided.remove(at);
        goes.voice && !goes.note
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{app_state::AppEvent, core::test_core::TestCore, host::Failing};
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
            began_unseen(core, "two");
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
            assert!(!shift_stops(core), "a note, say");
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

    const ALT_KEY: u8 = 0xA4;

    /// [`recording`] in an app with the note key.
    fn recording_with_a_note_key() -> TestCore {
        let test = recording();
        test.host.turn_note_key_on();
        test
    }

    fn tap_alt(core: &Core, session_id: &str) {
        for down in [&[ALT_KEY] as &[u8], &[]] {
            press(core, down);
            assert!(look(core, session_id));
        }
    }

    fn told_of_notes(test: &TestCore) -> Vec<bool> {
        let events = test.host.events();
        let told = events.iter().filter_map(|event| match event {
            CoreEvent::RecordingNote(payload) => Some(payload.note),
            _ => None,
        });
        told.collect()
    }

    fn is_note(core: &Core, session_id: &str) -> bool {
        core.backend().send_voice().is_note(session_id)
    }

    #[test]
    fn a_tap_of_alt_makes_a_note_and_the_next_one_a_dictation() {
        let test = recording_with_a_note_key();
        let core = &test.core;
        asked(core, Intent::Toggle);
        began(core, "one");
        tap_alt(core, "one");
        assert_eq!(told_of_notes(&test), [true]);
        assert!(is_note(core, "one"));
        tap_alt(core, "one");
        assert_eq!(told_of_notes(&test), [true, false]);
        assert!(!is_note(core, "one"));
        tap_alt(core, "one");
        asked(core, Intent::Toggle);
        assert!(is_note(core, "one"), "and still after the stop");
        assert!(!is_note(core, "two"));
        assert!(told(&test).is_empty(), "text or voice never changed");
        test.core.shutdown();
    }

    #[test]
    fn a_note_wins_over_voice_whichever_came_first() {
        for alt_first in [false, true] {
            let test = recording_with_a_note_key();
            let core = &test.core;
            began(core, "one");
            if alt_first {
                tap_alt(core, "one");
            }
            for down in [&[SHIFT_KEY] as &[u8], &[]] {
                press(core, down);
                look(core, "one");
            }
            if !alt_first {
                tap_alt(core, "one");
            }
            asked(core, Intent::Toggle);
            assert!(is_note(core, "one"));
            assert!(!take(core, "one"), "never sent as voice");
            assert_eq!(
                (told(&test), told_of_notes(&test)),
                (vec![true], vec![true])
            );
            test.core.shutdown();
        }
    }

    /// Alt+backquote while a dictation records. While a note does, or nothing
    /// at all, there is nothing to change.
    #[test]
    fn the_note_key_saves_the_dictation_that_records_as_a_note() {
        let test = recording_with_a_note_key();
        let core = &test.core;
        make_note(core);
        began(core, "one");
        press(core, &[ALT_KEY, TOGGLE]);
        make_note(core);
        make_note(core);
        assert_eq!(told_of_notes(&test), [true], "told once");
        asked(core, Intent::ToggleNote);
        assert!(is_note(core, "one"));
        test.core.shutdown();
    }

    /// The menu of the app in front may open: that Alt was the app's.
    #[test]
    fn an_alt_that_may_open_a_menu_makes_no_note() {
        let test = recording_with_a_note_key();
        let core = &test.core;
        let opens = &core.backend().send_voice().test_menu_opens;
        began(core, "one");
        opens.store(true, std::sync::atomic::Ordering::SeqCst);
        tap_alt(core, "one");
        assert!(told_of_notes(&test).is_empty());
        opens.store(false, std::sync::atomic::Ordering::SeqCst);
        tap_alt(core, "one");
        assert_eq!(told_of_notes(&test), [true]);
        test.core.shutdown();
    }

    #[test]
    fn a_note_among_waiting_recordings_is_told_of_when_the_pill_shows_it() {
        let test = recording_with_a_note_key();
        let core = &test.core;
        began_unseen(core, "two");
        tap_alt(core, "two");
        assert!(told_of_notes(&test).is_empty());
        shows(core);
        assert_eq!(told_of_notes(&test), [true]);
        test.core.shutdown();
    }

    /// Alt works whatever becomes of the text; Shift only for a paste.
    #[test]
    fn alt_makes_a_note_of_a_dictation_that_is_not_pasted() {
        let test = recording_with_a_note_key();
        let core = &test.core;
        let mut settings = core.backend().db().unwrap().get_settings().unwrap();
        settings.output_mode = OutputMode::SaveOnly;
        core.backend()
            .db()
            .unwrap()
            .save_settings(&settings)
            .unwrap();
        press(core, &[SHIFT_KEY]);
        asked(core, Intent::StartHold);
        press(core, &[]);
        began(core, "one");
        tap_alt(core, "one");
        asked(core, Intent::Stop);
        assert!(is_note(core, "one"));
        assert!(told(&test).is_empty());
        test.core.shutdown();
    }

    #[test]
    fn without_the_note_key_or_hotkeys_alt_does_nothing() {
        for no_hotkeys in [false, true] {
            let test = if no_hotkeys {
                recording_with_a_note_key()
            } else {
                recording()
            };
            if no_hotkeys {
                test.host.turn_hotkeys_off();
            }
            let core = &test.core;
            began(core, "one");
            for down in [&[ALT_KEY] as &[u8], &[]] {
                press(core, down);
                look(core, "one");
            }
            asked(core, Intent::Toggle);
            assert!(!is_note(core, "one"));
            assert!(told_of_notes(&test).is_empty());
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
