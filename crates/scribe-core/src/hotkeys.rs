use std::{
    collections::{HashMap, HashSet},
    str::FromStr,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};

#[cfg(any(windows, test))]
use global_hotkey::hotkey::Code;
use global_hotkey::{
    hotkey::{HotKey, Modifiers},
    GlobalHotKeyEvent, HotKeyState,
};
use serde::Serialize;

use crate::{
    ambient::{is_set_up, pages::DELETE_LAST_ROUTE},
    audio,
    core::Core,
    dictation_worker::{self, Intent},
    error::CommandError,
    events::{CoreEvent, HotkeyRegistrationFailedPayload},
    host::Host,
    hotkey_uses::{self, HotkeyUse},
    letter_keys::{self, Letter, LetterKeys, Tap},
    settings::{AppSettings, HotkeySettings, TriggerEdge},
    settings_store,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum HotkeyAction {
    HoldToTalk,
    ToggleDictation,
    PasteLastTranscript,
    OpenDashboard,
    DiscardDictation,
    TransformSelection,
    PasteLastAudio,
    PasteLastNote,
    /// Turns all-day listening on and off.
    ToggleListening,
    /// Deletes the last 10 minutes of all-day listening.
    DeleteLastMinutes,
}

impl HotkeyAction {
    pub fn parse(value: &str) -> Result<Self, CommandError> {
        match value {
            "holdToTalk" | "hold_to_talk" | "hold-to-talk" => Ok(Self::HoldToTalk),
            "toggleDictation" | "toggle_dictation" | "toggle-dictation" => {
                Ok(Self::ToggleDictation)
            }
            "pasteLastTranscript" | "paste_last_transcript" | "paste-last-transcript" => {
                Ok(Self::PasteLastTranscript)
            }
            "openDashboard" | "open_dashboard" | "open-dashboard" => Ok(Self::OpenDashboard),
            "discardDictation" | "discard_dictation" | "discard-dictation" => {
                Ok(Self::DiscardDictation)
            }
            "transformSelection" | "transform_selection" | "transform-selection" => {
                Ok(Self::TransformSelection)
            }
            "pasteLastAudio" | "paste_last_audio" | "paste-last-audio" => Ok(Self::PasteLastAudio),
            "pasteLastNote" | "paste_last_note" | "paste-last-note" => Ok(Self::PasteLastNote),
            "toggleListening" | "toggle_listening" | "toggle-listening" => {
                Ok(Self::ToggleListening)
            }
            "deleteLastMinutes" | "delete_last_minutes" | "delete-last-minutes" => {
                Ok(Self::DeleteLastMinutes)
            }
            _ => Err(CommandError::new(
                "invalid_hotkey_action",
                format!("Unknown hotkey action '{}'.", value),
            )),
        }
    }

    pub fn event_name(self) -> &'static str {
        match self {
            Self::HoldToTalk => "hold_to_talk",
            Self::ToggleDictation => "toggle_dictation",
            Self::PasteLastTranscript => "paste_last_transcript",
            Self::OpenDashboard => "open_dashboard",
            Self::DiscardDictation => "discard_dictation",
            Self::TransformSelection => "transform_selection",
            Self::PasteLastAudio => "paste_last_audio",
            Self::PasteLastNote => "paste_last_note",
            Self::ToggleListening => "toggle_listening",
            Self::DeleteLastMinutes => "delete_last_minutes",
        }
    }

    /// Whether this action may have no shortcut. The others always have one.
    pub fn can_be_unset(self) -> bool {
        matches!(self, Self::PasteLastAudio | Self::PasteLastNote) || self.is_for_listening()
    }

    /// Whether this action is part of all-day listening ([`actions`]).
    pub fn is_for_listening(self) -> bool {
        matches!(self, Self::ToggleListening | Self::DeleteLastMinutes)
    }

    /// Whether this action has no shortcut, which is no failure.
    pub fn is_unset(self, hotkeys: &HotkeySettings) -> bool {
        self.can_be_unset() && self.shortcut(hotkeys).trim().is_empty()
    }

    /// Its shortcut, empty when it has none.
    pub fn shortcut(self, hotkeys: &HotkeySettings) -> &str {
        match self {
            Self::HoldToTalk => &hotkeys.hold_to_talk,
            Self::ToggleDictation => &hotkeys.toggle_dictation,
            Self::PasteLastTranscript => &hotkeys.paste_last_transcript,
            Self::OpenDashboard => &hotkeys.open_dashboard,
            Self::DiscardDictation => &hotkeys.discard_dictation,
            Self::TransformSelection => &hotkeys.transform_selection,
            Self::PasteLastAudio => hotkeys.paste_last_audio.as_deref().unwrap_or_default(),
            Self::PasteLastNote => hotkeys.paste_last_note.as_deref().unwrap_or_default(),
            Self::ToggleListening => hotkeys.toggle_listening.as_deref().unwrap_or_default(),
            Self::DeleteLastMinutes => hotkeys.delete_last_minutes.as_deref().unwrap_or_default(),
        }
    }

    pub fn set_shortcut(self, hotkeys: &mut HotkeySettings, shortcut: String) {
        match self {
            Self::HoldToTalk => hotkeys.hold_to_talk = shortcut,
            Self::ToggleDictation => hotkeys.toggle_dictation = shortcut,
            Self::PasteLastTranscript => hotkeys.paste_last_transcript = shortcut,
            Self::OpenDashboard => hotkeys.open_dashboard = shortcut,
            Self::DiscardDictation => hotkeys.discard_dictation = shortcut,
            Self::TransformSelection => hotkeys.transform_selection = shortcut,
            Self::PasteLastAudio => hotkeys.paste_last_audio = Some(shortcut),
            Self::PasteLastNote => hotkeys.paste_last_note = Some(shortcut),
            Self::ToggleListening => hotkeys.toggle_listening = Some(shortcut),
            Self::DeleteLastMinutes => hotkeys.delete_last_minutes = Some(shortcut),
        }
    }

    /// The key edge this action acts on, or None for Hold-to-Talk, which is
    /// push-to-talk and inherently uses both edges (press starts, release
    /// stops) rather than a single configurable edge.
    pub fn trigger(self, hotkeys: &HotkeySettings) -> Option<TriggerEdge> {
        match self {
            Self::HoldToTalk => None,
            Self::ToggleDictation => Some(hotkeys.toggle_dictation_trigger),
            Self::PasteLastTranscript => Some(hotkeys.paste_last_transcript_trigger),
            Self::OpenDashboard => Some(hotkeys.open_dashboard_trigger),
            Self::DiscardDictation => Some(hotkeys.discard_dictation_trigger),
            Self::TransformSelection => Some(hotkeys.transform_selection_trigger),
            Self::PasteLastAudio => Some(hotkeys.paste_last_audio_trigger),
            Self::PasteLastNote => Some(hotkeys.paste_last_note_trigger),
            Self::ToggleListening => Some(hotkeys.toggle_listening_trigger),
            Self::DeleteLastMinutes => Some(hotkeys.delete_last_minutes_trigger),
        }
    }

    /// Sets this action's trigger edge. Returns false for Hold-to-Talk, which
    /// is push-to-talk and has no single-edge option, without modifying anything.
    pub fn set_trigger(self, hotkeys: &mut HotkeySettings, edge: TriggerEdge) -> bool {
        match self {
            Self::HoldToTalk => false,
            Self::ToggleDictation => {
                hotkeys.toggle_dictation_trigger = edge;
                true
            }
            Self::PasteLastTranscript => {
                hotkeys.paste_last_transcript_trigger = edge;
                true
            }
            Self::OpenDashboard => {
                hotkeys.open_dashboard_trigger = edge;
                true
            }
            Self::DiscardDictation => {
                hotkeys.discard_dictation_trigger = edge;
                true
            }
            Self::TransformSelection => {
                hotkeys.transform_selection_trigger = edge;
                true
            }
            Self::PasteLastAudio => {
                hotkeys.paste_last_audio_trigger = edge;
                true
            }
            Self::PasteLastNote => {
                hotkeys.paste_last_note_trigger = edge;
                true
            }
            Self::ToggleListening => {
                hotkeys.toggle_listening_trigger = edge;
                true
            }
            Self::DeleteLastMinutes => {
                hotkeys.delete_last_minutes_trigger = edge;
                true
            }
        }
    }
}

/// Every action, in the order the Hotkeys page lists them. What an app has of
/// them: [`actions`].
const HOTKEY_ACTIONS: [HotkeyAction; 10] = [
    HotkeyAction::HoldToTalk,
    HotkeyAction::ToggleDictation,
    HotkeyAction::PasteLastTranscript,
    HotkeyAction::PasteLastAudio,
    HotkeyAction::PasteLastNote,
    HotkeyAction::OpenDashboard,
    HotkeyAction::DiscardDictation,
    HotkeyAction::TransformSelection,
    HotkeyAction::ToggleListening,
    HotkeyAction::DeleteLastMinutes,
];

/// The actions of an app that listens all day or doesn't
/// ([`Host::listens_all_day`]), in the order the Hotkeys page lists them.
///
/// An app without all-day listening has no keys for it: the two are given no
/// shortcut, not registered and not listed, whatever is stored. An app with it
/// lists them from the start, and registers them once it is set up
/// ([`why_off`]).
pub fn actions(listens_all_day: bool) -> impl Iterator<Item = HotkeyAction> {
    HOTKEY_ACTIONS
        .into_iter()
        .filter(move |action| listens_all_day || !action.is_for_listening())
}

fn actions_of(host: &dyn Host) -> impl Iterator<Item = HotkeyAction> {
    actions(host.listens_all_day())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyStatus {
    pub bindings: Vec<HotkeyBindingStatus>,
    /// True when the hold-toggle-key + tap-Q note chord is currently usable:
    /// Toggle acts on release AND its bind is a pollable single key. The UI
    /// uses this to explain why the note chord is on or off.
    pub note_chord_active: bool,
    /// Whether this system has the note chord at all (it needs the Windows
    /// key watcher), so the UI doesn't offer it where it can't work.
    pub note_chord_supported: bool,
    /// Modifier-only hold chords (Ctrl+Shift) need the native key watcher,
    /// which only Windows has; the Hotkeys page explains it there.
    pub hold_release_verification_required: bool,
    /// What delivers the hotkeys: "native" (Windows, macOS, X11 sessions),
    /// "portal" (the desktop's GlobalShortcuts portal on Wayland) or
    /// "x11OnWayland" (X11 grabs on a Wayland desktop without that portal,
    /// which only fire while an X11 app has focus).
    pub backend: &'static str,
    /// The portal's progress when `backend` is "portal".
    pub portal_state: Option<PortalState>,
    /// The portal can open the desktop's shortcut settings for Scribe.
    pub portal_configurable: bool,
    /// On Linux, the command a desktop keyboard shortcut can run to control
    /// Scribe, without the action (`<command> toggle`).
    pub control_command: Option<String>,
}

/// Where the desktop's GlobalShortcuts portal stands (Wayland).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PortalState {
    Starting,
    Unavailable,
    Declined,
    Active,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyBindingStatus {
    pub action: HotkeyAction,
    pub shortcut: String,
    pub normalized_shortcut: Option<String>,
    /// Which key edge this bind acts on, or None for Hold-to-Talk (a hold).
    pub trigger: Option<TriggerEdge>,
    /// False without an error or a `disabled_reason` too when `shortcut` is
    /// empty: the action has none.
    pub registered: bool,
    pub error: Option<String>,
    /// Set when the binding is intentionally not registered (Transform
    /// Selection while Local AI is off, the two of all-day listening before
    /// it is set up), so the UI shows why instead of a registration failure.
    pub disabled_reason: Option<String>,
    /// The keys the desktop assigned, when the GlobalShortcuts portal owns
    /// the hotkeys (as the desktop words them, such as "Ctrl+Alt+Space").
    pub system_trigger: Option<String>,
}

/// One hotkey binding that could not be registered. Serialized into the
/// "scribe:hotkey-registration-failed" event payload, so `action`
/// serializes as the camelCase action name (e.g. "holdToTalk").
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyRegistrationFailure {
    pub action: HotkeyAction,
    pub shortcut: String,
    pub message: String,
}

/// Notifies the frontend that one or more hotkey bindings could not be
/// registered. No-op when `failures` is empty. Of the shortcuts Scribe gave
/// people by itself ([`give_new_keys`]) only the Hotkeys page tells: a key they
/// never asked for must not greet them with a notice at every start.
pub fn emit_registration_failures(host: &dyn Host, failures: &[HotkeyRegistrationFailure]) {
    for failure in failures {
        log::error!(
            "Hotkey registration failed for {:?} ({}): {}",
            failure.action,
            failure.shortcut,
            failure.message
        );
    }

    let told: Vec<_> = failures
        .iter()
        .filter(|failure| !failure.action.can_be_unset())
        .cloned()
        .collect();
    if told.is_empty() {
        return;
    }
    host.emit(CoreEvent::HotkeyRegistrationFailed(
        HotkeyRegistrationFailedPayload { failures: told },
    ));
}

/// The `scribe:hotkey-action` event for an action's event name (or
/// `note_dictation` for the note chord).
fn hotkey_action_event(name: &str) -> CoreEvent {
    CoreEvent::HotkeyAction(name.to_string())
}

/// A shortcut made up exclusively of modifier keys (e.g. "Ctrl+Shift").
/// The global-shortcut plugin cannot register these because they have no key
/// code, so on Windows a polling watcher thread drives them instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct ModifierChord {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub win: bool,
}

impl ModifierChord {
    fn is_empty(self) -> bool {
        !(self.ctrl || self.shift || self.alt || self.win)
    }

    /// Canonical user-facing label, e.g. "Ctrl+Shift" or "Ctrl+Alt+Win".
    pub fn label(self) -> String {
        let mut parts = Vec::new();
        if self.ctrl {
            parts.push("Ctrl");
        }
        if self.shift {
            parts.push("Shift");
        }
        if self.alt {
            parts.push("Alt");
        }
        if self.win {
            parts.push("Win");
        }
        parts.join("+")
    }

    fn modifiers(self) -> Modifiers {
        let mut modifiers = Modifiers::empty();
        modifiers.set(Modifiers::CONTROL, self.ctrl);
        modifiers.set(Modifiers::SHIFT, self.shift);
        modifiers.set(Modifiers::ALT, self.alt);
        modifiers.set(Modifiers::SUPER, self.win);
        modifiers
    }
}

/// Either a shortcut the global-shortcut plugin can register, or a
/// modifier-only chord handled by the Windows chord watcher.
#[derive(Debug, Clone, Copy)]
pub enum ParsedShortcut {
    Plugin(HotKey),
    ModifierChord(ModifierChord),
}

impl ParsedShortcut {
    fn binding_key(&self) -> BindingKey {
        match self {
            Self::Plugin(shortcut) => BindingKey::Plugin(shortcut.id()),
            Self::ModifierChord(chord) => BindingKey::Chord(*chord),
        }
    }
}

/// Identity used for duplicate detection across both shortcut kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum BindingKey {
    Plugin(u32),
    Chord(ModifierChord),
}

struct ChordWatcherHandle {
    stop: Arc<AtomicBool>,
    thread: std::thread::JoinHandle<()>,
}

impl ChordWatcherHandle {
    /// Stops the watcher and waits for it, a resting one too.
    fn end(self) {
        self.stop.store(true, Ordering::SeqCst);
        #[cfg(windows)]
        crate::platform::keys().note();
        let _ = self.thread.join();
    }
}

/// The registered hotkeys and their live state, held by `core::Core`. A
/// cheap handle: clones share one [`HotkeyRuntime`].
#[derive(Clone, Default)]
pub struct HotkeyRuntimeState(Arc<HotkeyRuntime>);

impl std::ops::Deref for HotkeyRuntimeState {
    type Target = HotkeyRuntime;

    fn deref(&self) -> &HotkeyRuntime {
        &self.0
    }
}

#[derive(Default)]
#[cfg_attr(not(windows), allow(dead_code))]
pub struct HotkeyRuntime {
    actions_by_id: Mutex<HashMap<u32, HotkeyAction>>,
    pressed_actions: Mutex<HashSet<HotkeyAction>>,
    /// Per-action trigger edge, cached from settings at registration time so
    /// per-keystroke dispatch never has to read the database.
    triggers: Mutex<HashMap<HotkeyAction, TriggerEdge>>,
    chord_bindings: Mutex<Vec<(ModifierChord, HotkeyAction)>>,
    chord_watcher: Mutex<Option<ChordWatcherHandle>>,
    registration_errors: Mutex<HashMap<HotkeyAction, String>>,
    /// Q and A, registered only while they have something to say.
    letters: LetterKeys,
    /// Native watcher that polls the toggle key (press AND release edges).
    /// The plugin's own release comes from a slower poll and says nothing of
    /// the note chord, so its events never toggle. The plugin registration is
    /// kept so the OS suppresses the keystroke, and its press wakes a resting
    /// watcher (`key_watch`).
    toggle_watcher: Mutex<Option<ChordWatcherHandle>>,
    /// True while the toggle watcher owns the toggle key; plugin events for
    /// ToggleDictation are ignored then.
    toggle_watched: AtomicBool,
    /// Mirrors the Local AI switch: Transform Selection is only registered
    /// while it is on, so its chord is free for other apps otherwise.
    transform_enabled: AtomicBool,
    /// Whether all-day listening is set up. Its two keys are only registered
    /// then, for the same reason: other apps use them too.
    listening_set_up: AtomicBool,
    /// The desktop's GlobalShortcuts portal delivers the hotkeys (native
    /// Wayland); nothing is registered with the global-shortcut plugin then.
    portal_owns_hotkeys: AtomicBool,
    /// The set the last registration registered, so a capture can release
    /// it and bring it back without reading the database.
    registered_set: Mutex<Option<HotkeySettings>>,
    /// The set released while a Hotkeys page records a new combination
    /// ([`suspend_for_capture`]); the next registration of a set,
    /// [`resume_after_capture`] or any other, ends it.
    capture_released: Mutex<Option<HotkeySettings>>,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl HotkeyRuntime {
    fn replace_bindings(&self, actions_by_id: HashMap<u32, HotkeyAction>) {
        if let Ok(mut bindings) = self.actions_by_id.lock() {
            *bindings = actions_by_id;
        }

        if let Ok(mut pressed) = self.pressed_actions.lock() {
            pressed.clear();
        }
    }

    fn action_for(&self, shortcut: &HotKey) -> Option<HotkeyAction> {
        self.actions_by_id
            .lock()
            .ok()
            .and_then(|bindings| bindings.get(&shortcut.id()).copied())
    }

    fn store_triggers(&self, triggers: HashMap<HotkeyAction, TriggerEdge>) {
        if let Ok(mut stored) = self.triggers.lock() {
            *stored = triggers;
        }
    }

    /// The cached trigger edge for `action`, defaulting to Press if absent
    /// (Hold-to-Talk has no entry and never calls this).
    fn trigger_for(&self, action: HotkeyAction) -> TriggerEdge {
        self.triggers
            .lock()
            .ok()
            .and_then(|triggers| triggers.get(&action).copied())
            .unwrap_or(TriggerEdge::Press)
    }

    fn mark_pressed_once(&self, action: HotkeyAction) -> bool {
        self.pressed_actions
            .lock()
            .map(|mut pressed| pressed.insert(action))
            .unwrap_or(false)
    }

    fn mark_released_once(&self, action: HotkeyAction) -> bool {
        self.pressed_actions
            .lock()
            .map(|mut pressed| pressed.remove(&action))
            .unwrap_or(false)
    }

    fn chord_is_registered(&self, chord: ModifierChord) -> bool {
        self.chord_bindings
            .lock()
            .map(|bindings| bindings.iter().any(|(bound, _)| *bound == chord))
            .unwrap_or(false)
    }

    fn store_chord_bindings(&self, bindings: Vec<(ModifierChord, HotkeyAction)>) {
        if let Ok(mut stored) = self.chord_bindings.lock() {
            *stored = bindings;
        }
    }

    fn take_watcher(&self) -> Option<ChordWatcherHandle> {
        self.chord_watcher
            .lock()
            .ok()
            .and_then(|mut guard| guard.take())
    }

    fn store_registration_errors(&self, failures: &[HotkeyRegistrationFailure]) {
        if let Ok(mut errors) = self.registration_errors.lock() {
            *errors = failures
                .iter()
                .map(|failure| (failure.action, failure.message.clone()))
                .collect();
        }
    }

    pub(crate) fn letters(&self) -> &LetterKeys {
        &self.letters
    }

    /// The modifiers that are down for as long as Hold to talk records: all of
    /// a chord like Ctrl+Win, or the ones with its key.
    pub(crate) fn hold_to_talk_modifiers(&self) -> Modifiers {
        let shortcut = lock_or_recover(&self.registered_set)
            .as_ref()
            .and_then(|hotkeys| parse_shortcut(&hotkeys.hold_to_talk).ok());
        match shortcut {
            Some(ParsedShortcut::Plugin(shortcut)) => shortcut.mods,
            Some(ParsedShortcut::ModifierChord(chord)) => chord.modifiers(),
            None => Modifiers::empty(),
        }
    }

    fn registration_error_for(&self, action: HotkeyAction) -> Option<String> {
        self.registration_errors
            .lock()
            .ok()
            .and_then(|errors| errors.get(&action).cloned())
    }
}

/// Registers the hotkeys and fills in `core`'s hotkey runtime, which the
/// `Core` holds, so a key press that arrives the moment a hotkey is
/// registered finds it. The shell calls it on its main thread before the
/// event loop starts (the one registration allowed there). Whether all-day
/// listening is set up it reads from the stored settings itself.
pub fn setup(
    core: &Core,
    hotkeys: &HotkeySettings,
    transform_enabled: bool,
) -> Result<(), CommandError> {
    let runtime = core.hotkey_runtime();
    runtime
        .transform_enabled
        .store(transform_enabled, Ordering::SeqCst);
    let settings = core.backend().db().and_then(|db| db.get_settings());
    runtime
        .listening_set_up
        .store(settings.is_ok_and(|s| is_set_up(&s)), Ordering::SeqCst);
    validate_hotkeys(hotkeys)?;
    // Not from this crate's tests: there is one portal per process, so of tests
    // that run at once all but the first took it for the owner of their keys.
    #[cfg(target_os = "linux")]
    if !cfg!(test) {
        wayland::start_portal(core, hotkeys);
    }

    let failures = register_hotkey_set(core, hotkeys);
    if portal_owns_hotkeys(runtime) {
        log::info!("Hotkeys are delivered by the desktop's GlobalShortcuts portal");
        return Ok(());
    }
    let active = actions_of(core.host().as_ref())
        .filter(|action| why_off(runtime, *action).is_none())
        .filter(|action| !action.is_unset(hotkeys))
        .count();
    log::info!(
        "Registered {} of {} hotkey bindings",
        active - failures.len(),
        active
    );
    emit_registration_failures(core.host().as_ref(), &failures);

    Ok(())
}

/// A global-shortcut plugin event. The shell's handler drops events before
/// the `Core` exists.
pub fn handle_shortcut(core: &Core, shortcut: &HotKey, event: GlobalHotKeyEvent) {
    let runtime = core.hotkey_runtime();

    if let Some(letter) = runtime.letters.letter(shortcut.id()) {
        if event.state == HotKeyState::Pressed {
            match runtime.letters.tap() {
                Tap::Hold => handle_hold_letter(core, letter),
                Tap::Switch => crate::send_voice::choose(core, letter),
                Tap::Nothing => {}
            }
        }
        return;
    }

    let Some(action) = runtime.action_for(shortcut) else {
        // Shift with the toggle key, which `send_voice` registers while a
        // recording runs. It wakes a resting watcher as the key alone does
        // below.
        #[cfg(any(windows, test))]
        if event.state == HotKeyState::Pressed {
            crate::key_watch::KEYS.note();
        }
        return;
    };

    // The native toggle watcher owns the toggle key when it could be
    // mapped to a pollable virtual key; the plugin registration suppresses
    // the keystroke then. Its event is no press, but it has a resting watcher
    // look at the key now, should the key events have stopped coming.
    if action == HotkeyAction::ToggleDictation && runtime.toggle_watched.load(Ordering::SeqCst) {
        #[cfg(any(windows, test))]
        if event.state == HotKeyState::Pressed {
            crate::key_watch::KEYS.note();
        }
        return;
    }

    match event.state {
        HotKeyState::Pressed => {
            if !runtime.mark_pressed_once(action) {
                return;
            }
            handle_press_edge(core, action);
        }
        HotKeyState::Released => {
            if !runtime.mark_released_once(action) {
                return;
            }
            handle_release_edge(core, action);
        }
    }
}

/// Stops any running toggle-key watcher and starts a fresh one when the toggle
/// binding maps to a pollable virtual key, in both modes (see
/// `HotkeyRuntime::toggle_watcher`). In Release mode the watcher takes Q and A
/// (`letter_keys`) on key down and runs the toggle on key up (unless one of
/// them was tapped). In Press mode it runs the toggle on key down and takes
/// none.
fn configure_toggle_watcher(core: &Core, vk: Option<i32>, trigger: TriggerEdge) {
    let runtime = core.hotkey_runtime();

    if let Ok(mut guard) = runtime.toggle_watcher.lock() {
        if let Some(watcher) = guard.take() {
            watcher.end();
        }
    }
    runtime.toggle_watched.store(false, Ordering::SeqCst);

    #[cfg(windows)]
    if let Some(vk) = vk {
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        let thread_core = core.clone();
        let spawned = std::thread::Builder::new()
            .name("scribe-toggle-watcher".to_string())
            .spawn(move || run_toggle_watcher(thread_core, vk, trigger, thread_stop));
        match spawned {
            Ok(thread) => {
                runtime.toggle_watched.store(true, Ordering::SeqCst);
                if let Ok(mut guard) = runtime.toggle_watcher.lock() {
                    *guard = Some(ChordWatcherHandle { stop, thread });
                }
                log::info!(
                    "Toggle key watcher active (vk 0x{:X}, trigger {:?})",
                    vk,
                    trigger
                );
            }
            Err(error) => {
                log::error!("Failed to start toggle key watcher: {}", error);
            }
        }
    }

    #[cfg(not(windows))]
    {
        let _ = (vk, trigger);
    }
}

/// Whether a press of the toggle key is for Scribe while `held` is down with
/// it. Its watcher runs only for a key without modifiers, so with one the key
/// is something else: the default one types "~" with Shift and opens VS Code's
/// terminal with Ctrl, and the app in front gets that press. The exception is
/// Shift alone while it stops a recording as voice (`shift_stops`, see
/// [`crate::send_voice::shift_stops`]): the app does not get the two then.
pub(crate) fn toggle_press_is_ours(held: ModifierChord, shift_stops: bool) -> bool {
    let shift = ModifierChord {
        shift: true,
        ..ModifierChord::default()
    };
    held.is_empty() || (shift_stops && held == shift)
}

/// The toggle key, as the looks at it go by.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ToggleKey {
    /// While it is down: whether that press is for Scribe.
    press: Option<bool>,
}

impl ToggleKey {
    /// Takes in whether the key is `down` now. Returns its press or its
    /// release when that is for Scribe. `ours` says whether it is
    /// ([`toggle_press_is_ours`]) at the look that sees the key go down, and
    /// that holds until the key is up again, whatever else is pressed or let
    /// go by then.
    pub(crate) fn look(&mut self, down: bool, ours: impl FnOnce() -> bool) -> Option<TriggerEdge> {
        match (self.press, down) {
            (None, true) => {
                let ours = ours();
                self.press = Some(ours);
                ours.then_some(TriggerEdge::Press)
            }
            (Some(ours), false) => {
                self.press = None;
                ours.then_some(TriggerEdge::Release)
            }
            _ => None,
        }
    }

    /// Down, with a press that is for Scribe.
    pub(crate) fn is_held(self) -> bool {
        self.press == Some(true)
    }
}

/// Polls the toggle key while it is held or keys move, and rests otherwise
/// (`key_watch`). A press with a modifier held is left to the app in front
/// ([`toggle_press_is_ours`]). A lasting thread, so it owns its handle.
#[cfg(windows)]
fn run_toggle_watcher(core: Core, vk: i32, trigger: TriggerEdge, stop: Arc<AtomicBool>) {
    use crate::{key_watch, platform};
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;

    const POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(10);

    let mut key = ToggleKey::default();
    let look = || {
        let down = (unsafe { GetAsyncKeyState(vk) } as u16) & 0x8000 != 0;
        let edge = key.look(down, || {
            let held = platform::keys_down().unwrap_or_default().modifiers();
            toggle_press_is_ours(held, crate::send_voice::shift_stops(&core))
        });
        match (trigger, edge) {
            (TriggerEdge::Release, Some(TriggerEdge::Press)) => on_toggle_key_down(&core),
            (TriggerEdge::Release, Some(TriggerEdge::Release)) => on_toggle_key_up(&core),
            (TriggerEdge::Press, Some(TriggerEdge::Press)) => on_toggle_key_press(&core),
            _ => {}
        }
        down
    };
    platform::listen_for_keys();
    key_watch::watch(
        platform::keys(),
        platform::hears_keys,
        POLL_INTERVAL,
        &stop,
        look,
    );
    // Never leave a letter taken when the watcher is being replaced (only the
    // Release path ever takes them).
    if key.is_held() && trigger == TriggerEdge::Release {
        core.hotkey_runtime().letters.end_hold();
        letter_keys::sync_soon(&core);
    }
}

/// Release-mode key down: take the letters and signal the frontend. The actual
/// toggle waits for key up, so a letter tapped before that counts instead.
#[cfg_attr(not(windows), allow(dead_code))]
fn on_toggle_key_down(core: &Core) {
    core.emit(hotkey_action_event(
        HotkeyAction::ToggleDictation.event_name(),
    ));
    core.hotkey_runtime().letters.begin_hold();
    letter_keys::sync_soon(core);
}

#[cfg_attr(not(windows), allow(dead_code))]
fn on_toggle_key_up(core: &Core) {
    let fired = core.hotkey_runtime().letters.end_hold();
    letter_keys::sync_soon(core);
    // Q or A: the end-to-end tests look for these words.
    log::info!("Toggle key released (note chord fired: {})", fired);
    if !fired {
        ActionTarget::submit(core, Intent::Toggle);
    }
}

/// Press-mode key down: toggle immediately. No letters (there is no hold
/// window when the toggle fires on press).
/// Compiled everywhere so its tests run on every platform; only the Windows
/// toggle watcher calls it.
#[cfg_attr(not(windows), allow(dead_code))]
fn on_toggle_key_press(target: &(impl ActionTarget + ?Sized)) {
    log::info!("Toggle key pressed (trigger Press)");
    target.host().emit(hotkey_action_event(
        HotkeyAction::ToggleDictation.event_name(),
    ));
    target.submit(Intent::Toggle);
}

/// Maps a shortcut key code to the Windows virtual key the toggle watcher
/// polls. Covers the keys a toggle hotkey is realistically bound to; None
/// falls back to toggle-on-press without the letters.
#[cfg(windows)]
fn code_to_vk(code: Code) -> Option<i32> {
    let vk = match code {
        Code::Backquote => 0xC0,
        Code::KeyA => 0x41,
        Code::KeyB => 0x42,
        Code::KeyC => 0x43,
        Code::KeyD => 0x44,
        Code::KeyE => 0x45,
        Code::KeyF => 0x46,
        Code::KeyG => 0x47,
        Code::KeyH => 0x48,
        Code::KeyI => 0x49,
        Code::KeyJ => 0x4A,
        Code::KeyK => 0x4B,
        Code::KeyL => 0x4C,
        Code::KeyM => 0x4D,
        Code::KeyN => 0x4E,
        Code::KeyO => 0x4F,
        Code::KeyP => 0x50,
        Code::KeyQ => 0x51,
        Code::KeyR => 0x52,
        Code::KeyS => 0x53,
        Code::KeyT => 0x54,
        Code::KeyU => 0x55,
        Code::KeyV => 0x56,
        Code::KeyW => 0x57,
        Code::KeyX => 0x58,
        Code::KeyY => 0x59,
        Code::KeyZ => 0x5A,
        Code::Digit0 => 0x30,
        Code::Digit1 => 0x31,
        Code::Digit2 => 0x32,
        Code::Digit3 => 0x33,
        Code::Digit4 => 0x34,
        Code::Digit5 => 0x35,
        Code::Digit6 => 0x36,
        Code::Digit7 => 0x37,
        Code::Digit8 => 0x38,
        Code::Digit9 => 0x39,
        Code::F1 => 0x70,
        Code::F2 => 0x71,
        Code::F3 => 0x72,
        Code::F4 => 0x73,
        Code::F5 => 0x74,
        Code::F6 => 0x75,
        Code::F7 => 0x76,
        Code::F8 => 0x77,
        Code::F9 => 0x78,
        Code::F10 => 0x79,
        Code::F11 => 0x7A,
        Code::F12 => 0x7B,
        Code::Space => 0x20,
        Code::Minus => 0xBD,
        Code::Equal => 0xBB,
        Code::BracketLeft => 0xDB,
        Code::BracketRight => 0xDD,
        Code::Backslash => 0xDC,
        Code::Semicolon => 0xBA,
        Code::Quote => 0xDE,
        Code::Comma => 0xBC,
        Code::Period => 0xBE,
        Code::Slash => 0xBF,
        _ => return None,
    };
    Some(vk)
}

/// Whether the set can be used: every shortcut can be read, and no two are the
/// same. It looks at every action, also at one this app does not have: what
/// another version of Scribe stored must not clash the day it comes back.
pub fn validate_hotkeys(hotkeys: &HotkeySettings) -> Result<(), CommandError> {
    let mut seen = HashMap::<BindingKey, HotkeyAction>::new();

    for action in HOTKEY_ACTIONS {
        if action.is_unset(hotkeys) {
            continue;
        }
        let shortcut = action.shortcut(hotkeys);
        let parsed = parse_shortcut(shortcut)?;

        if let Some(previous_action) = seen.insert(parsed.binding_key(), action) {
            return Err(CommandError::new(
                "duplicate_hotkey",
                format!(
                    "{} is already assigned to {:?}. Choose a different hotkey.",
                    shortcut, previous_action
                ),
            ));
        }
    }

    Ok(())
}

/// Whether Delete the last 10 minutes is given Ctrl+Alt+Backspace. With `false`
/// here it starts without a shortcut, and the user can still give it one on
/// Hotkeys. Nothing else has to change.
const DELETE_LAST_MINUTES_GETS_A_KEY: bool = true;

/// Gives the actions that came later their first shortcuts (with Shift too in
/// Scribe Dev): Paste Last Audio Ctrl+Alt+A and Paste Last Note Ctrl+Alt+Q, and
/// in an app with all-day listening ([`actions`]) its own two, Ctrl+Alt+L to
/// turn it on and off and Ctrl+Alt+Backspace to delete the last 10 minutes
/// ([`DELETE_LAST_MINUTES_GETS_A_KEY`]). Those two are only chosen here, and
/// listed: until it is set up they stay free for other apps ([`why_off`]). One
/// stays without a shortcut when another action has those keys, or when they
/// type a character on one of the user's keyboard layouts, as AltGr+Q types "@"
/// on a German one: Windows reads AltGr as Ctrl+Alt, and Scribe would take that
/// character away.
///
/// Decided once, at the first start that has them and by Reset to defaults, and
/// saved either way, so a shortcut the user took away stays away. Only on
/// Windows, the one system where the layouts can be asked. True when anything
/// was decided; the caller saves the settings.
pub fn give_new_keys(hotkeys: &mut HotkeySettings, host: &dyn Host, dev: bool) -> bool {
    #[cfg(windows)]
    return give_new_keys_in(hotkeys, host, dev, crate::platform::types_a_character);
    #[cfg(not(windows))]
    {
        let _ = (hotkeys, host, dev);
        false
    }
}

/// [`give_new_keys`] with `types`: whether the key with this number (Windows'
/// virtual keys) types something with Ctrl and Alt held, and Shift when that is
/// true.
#[cfg_attr(not(windows), allow(dead_code))]
fn give_new_keys_in(
    hotkeys: &mut HotkeySettings,
    host: &dyn Host,
    dev: bool,
    types: impl Fn(u8, bool) -> bool,
) -> bool {
    const VK_BACK: u8 = 0x08;
    let mut decided = false;
    for action in actions_of(host) {
        let (given, key, number) = match action {
            HotkeyAction::PasteLastAudio => (&hotkeys.paste_last_audio, "A", b'A'),
            HotkeyAction::PasteLastNote => (&hotkeys.paste_last_note, "Q", b'Q'),
            HotkeyAction::ToggleListening => (&hotkeys.toggle_listening, "L", b'L'),
            HotkeyAction::DeleteLastMinutes if DELETE_LAST_MINUTES_GETS_A_KEY => {
                (&hotkeys.delete_last_minutes, "Backspace", VK_BACK)
            }
            _ => continue,
        };
        if given.is_some() {
            continue;
        }
        decided = true;
        let shortcut = if dev {
            format!("Ctrl+Alt+Shift+{key}")
        } else {
            format!("Ctrl+Alt+{key}")
        };
        let mut next = hotkeys.clone();
        action.set_shortcut(&mut next, shortcut.clone());
        let why_not = if validate_hotkeys(&next).is_err() {
            Some("another action has it")
        } else if types(number, dev) {
            Some("it types a character on one of the keyboard layouts")
        } else {
            None
        };
        match why_not {
            Some(why) => {
                log::info!("{action:?} starts without a shortcut, not {shortcut}: {why}");
                action.set_shortcut(hotkeys, String::new());
            }
            None => {
                log::info!("{action:?} starts as {shortcut}");
                *hotkeys = next;
            }
        }
    }
    decided
}

/// Why `action` is not registered at all now, in the words its row on Hotkeys
/// has for it, or None when it is. An action without a use leaves its keys to
/// other apps: Transform Selection while Local AI is off, and the two of all-day
/// listening until that is set up. Every other action always has one.
fn why_off(runtime: &HotkeyRuntime, action: HotkeyAction) -> Option<&'static str> {
    if action == HotkeyAction::TransformSelection {
        let on = runtime.transform_enabled.load(Ordering::SeqCst);
        (!on).then_some("Off while Local AI is off. Turn on Local AI to use it.")
    } else if action.is_for_listening() {
        let set_up = runtime.listening_set_up.load(Ordering::SeqCst);
        (!set_up).then_some(LISTENING_NOT_SET_UP)
    } else {
        None
    }
}

/// What the rows of all-day listening say before its setup.
pub const LISTENING_NOT_SET_UP: &str = "Works once all-day listening is set up";

/// Whether two settings differ in which actions have a use ([`why_off`]), so
/// that the hotkeys have to be registered anew.
pub(crate) fn uses_differ(a: &AppSettings, b: &AppSettings) -> bool {
    let uses = |settings: &AppSettings| (settings.notes_analysis_enabled, is_set_up(settings));
    uses(a) != uses(b)
}

/// Records which actions have a use with these settings ([`why_off`]). Callers
/// re-register the hotkey set (`replace_hotkeys`) afterwards for the change to
/// take effect.
pub(crate) fn follow_uses(core: &Core, settings: &AppSettings) {
    set_uses(
        core.hotkey_runtime(),
        settings.notes_analysis_enabled,
        is_set_up(settings),
    );
}

fn set_uses(runtime: &HotkeyRuntime, local_ai: bool, listening: bool) {
    runtime.transform_enabled.store(local_ai, Ordering::SeqCst);
    runtime.listening_set_up.store(listening, Ordering::SeqCst);
}

/// Swaps the registered hotkey set. Registration is best-effort per binding:
/// the returned vector lists the bindings in `next` that could not be
/// registered (working bindings stay registered). Returns Err only when
/// `next` fails validation, in which case nothing is changed. Runs on an
/// engine thread, never the shell's main thread (see [`Host::register_shortcut`]).
pub fn replace_hotkeys(
    core: &Core,
    previous: &HotkeySettings,
    next: &HotkeySettings,
) -> Result<Vec<HotkeyRegistrationFailure>, CommandError> {
    validate_hotkeys(next)?;

    unregister_hotkey_set(core.host().as_ref(), previous);

    Ok(register_hotkey_set(core, next))
}

/// Binds `shortcut` to `action` (the `rebind_hotkey` command, and the native
/// Hotkeys page), or takes its shortcut away when that is empty and the action
/// can do without ([`HotkeyAction::can_be_unset`]): checks the new set,
/// registers it, and saves it. When the changed binding is the one that could
/// not be registered, the previous set is registered again and its error
/// returned, so the working shortcut stays. Runs on an engine thread.
pub fn rebind(
    core: &Core,
    action: HotkeyAction,
    shortcut: String,
) -> Result<HotkeyStatus, CommandError> {
    let state = core.backend();
    let _writes = settings_store::lock(state.settings_writes());
    // An X11 grab needs a key and takes a bare key from every app.
    #[cfg(target_os = "linux")]
    if !(shortcut.trim().is_empty() && action.can_be_unset())
        && crate::settings::unusable_on_linux(&shortcut)
    {
        return Err(CommandError::new(
            "invalid_hotkey",
            "Linux needs a key with Ctrl, Alt or Super, such as Ctrl+Alt+Space. Function keys such as F9 also work alone.",
        ));
    }
    let mut settings = state.db()?.get_settings()?;
    let previous_hotkeys = settings.hotkeys.clone();
    let mut next_hotkeys = previous_hotkeys.clone();

    action.set_shortcut(&mut next_hotkeys, shortcut);
    validate_hotkeys(&next_hotkeys)?;
    let failures = replace_hotkeys(core, &previous_hotkeys, &next_hotkeys)?;

    // When the binding being changed is the one that failed, restore the
    // previous set (other bindings stay registered either way) and surface
    // the error inline to the rebind UI.
    if let Some(failure) = failures.iter().find(|failure| failure.action == action) {
        let message = failure.message.clone();
        let _ = replace_hotkeys(core, &next_hotkeys, &previous_hotkeys);
        return Err(CommandError::new("hotkey_registration_failed", message));
    }

    settings.hotkeys = next_hotkeys.clone();
    if let Err(error) = state.db()?.save_settings(&settings) {
        let _ = replace_hotkeys(core, &next_hotkeys, &previous_hotkeys);
        return Err(error);
    }

    settings_store::emit_changed(core.host().as_ref(), &settings);
    emit_registration_failures(core.host().as_ref(), &failures);
    status(core, &settings.hotkeys)
}

/// Sets whether a single-shot bind (Toggle, Paste, Open Dashboard) acts on key
/// press or release (the `set_hotkey_trigger` command, and the native Hotkeys
/// page). Rejected for Hold-to-Talk, which is push-to-talk. Re-runs
/// registration so the toggle watcher picks up the new edge, then persists.
pub fn set_trigger(
    core: &Core,
    action: HotkeyAction,
    trigger: TriggerEdge,
) -> Result<HotkeyStatus, CommandError> {
    let state = core.backend();
    let _writes = settings_store::lock(state.settings_writes());
    let mut settings = state.db()?.get_settings()?;
    let previous_hotkeys = settings.hotkeys.clone();
    let mut next_hotkeys = previous_hotkeys.clone();

    if !action.set_trigger(&mut next_hotkeys, trigger) {
        return Err(CommandError::new(
            "invalid_hotkey_trigger",
            "Hold-to-Talk is push-to-talk; it has no press/release option.",
        ));
    }

    validate_hotkeys(&next_hotkeys)?;
    let failures = replace_hotkeys(core, &previous_hotkeys, &next_hotkeys)?;

    settings.hotkeys = next_hotkeys.clone();
    if let Err(error) = state.db()?.save_settings(&settings) {
        let _ = replace_hotkeys(core, &next_hotkeys, &previous_hotkeys);
        return Err(error);
    }

    settings_store::emit_changed(core.host().as_ref(), &settings);
    emit_registration_failures(core.host().as_ref(), &failures);
    status(core, &settings.hotkeys)
}

/// Puts every hotkey back to the flavor's defaults (the
/// `reset_hotkeys_to_defaults` command, and the native Hotkeys page): the Dev
/// flavor resets to its non-conflicting binds, stable to the production
/// binds.
pub fn reset_to_defaults(core: &Core) -> Result<HotkeyStatus, CommandError> {
    let defaults = if core.flavor().is_dev() {
        HotkeySettings::dev_defaults()
    } else {
        crate::settings::AppSettings::default().hotkeys
    };
    store_default_set(core, defaults)
}

/// Swaps the registered set for `next_hotkeys` (a set of defaults), saves
/// it and marks the Dev flavor's one-shot seeding done, so it never puts the
/// Dev binds back on the next launch; a refused save registers the previous
/// set again. Shared by [`reset_to_defaults`] and the Dev flavor's "Load
/// production defaults" (the `load_production_hotkey_defaults` command, with
/// `AppSettings::default().hotkeys`). Blocks on the database: run it on an
/// engine thread.
pub fn store_default_set(
    core: &Core,
    mut next_hotkeys: HotkeySettings,
) -> Result<HotkeyStatus, CommandError> {
    // The production set can be loaded into Scribe Dev: its keys, not Dev's.
    let dev = next_hotkeys == HotkeySettings::dev_defaults();
    give_new_keys(&mut next_hotkeys, core.host().as_ref(), dev);
    let state = core.backend();
    let _writes = settings_store::lock(state.settings_writes());
    let mut settings = state.db()?.get_settings()?;
    let previous_hotkeys = settings.hotkeys.clone();

    validate_hotkeys(&next_hotkeys)?;
    let failures = replace_hotkeys(core, &previous_hotkeys, &next_hotkeys)?;

    settings.hotkeys = next_hotkeys.clone();
    settings.dev_hotkeys_seeded = true;
    if let Err(error) = state.db()?.save_settings(&settings) {
        let _ = replace_hotkeys(core, &next_hotkeys, &previous_hotkeys);
        return Err(error);
    }

    settings_store::emit_changed(core.host().as_ref(), &settings);
    emit_registration_failures(core.host().as_ref(), &failures);
    status(core, &settings.hotkeys)
}

/// Releases every hotkey while a Hotkeys page records a new combination, so
/// the keys pressed reach the page instead of starting a dictation: the
/// shortcuts with a key are unregistered and the chord and toggle-key
/// watchers stopped. [`resume_after_capture`], or any registration of a set
/// (a rebind), brings them back. Releases the set the engine registered
/// last, kept in memory, so nothing is read from the database. Does nothing
/// when the desktop's portal owns the hotkeys, when no set is registered (a
/// copy without hotkeys) or when they are released already. Runs on an
/// engine thread.
pub fn suspend_for_capture(core: &Core) {
    let state = core.backend();
    let _writes = settings_store::lock(state.settings_writes());
    capture_suspend_for(core, &CoreWatchers(core));
}

/// [`suspend_for_capture`] for any target: a Hold to talk held as the set
/// is released is stopped.
fn capture_suspend_for(target: &(impl ActionTarget + ?Sized), watchers: &impl Watchers) {
    if suspend_in(target.host(), target.runtime(), watchers) {
        stop_a_held_hold(target);
    }
}

/// [`resume_after_capture`] for any target, without the announcement.
fn capture_resume_for(
    target: &(impl ActionTarget + ?Sized),
    watchers: &impl Watchers,
) -> Vec<HotkeyRegistrationFailure> {
    // A hold can only be held here if it began before the capture; the
    // registration below forgets it, so it is stopped first.
    if capture_suspended(target.runtime())
        && target
            .runtime()
            .mark_released_once(HotkeyAction::HoldToTalk)
    {
        stop_a_held_hold(target);
    }
    resume_in(target.host(), target.runtime(), watchers)
}

/// Registers the set [`suspend_for_capture`] released again, from memory;
/// does nothing when nothing is released (a rebind registered a set
/// already). Returns the bindings that could not be registered, which are
/// also sent as [`CoreEvent::HotkeyRegistrationFailed`] as at start-up, so
/// the user hears of them. Runs on an engine thread.
pub fn resume_after_capture(core: &Core) -> Vec<HotkeyRegistrationFailure> {
    let state = core.backend();
    let _writes = settings_store::lock(state.settings_writes());
    let failures = capture_resume_for(core, &CoreWatchers(core));
    emit_registration_failures(core.host().as_ref(), &failures);
    failures
}

/// Stops a Hold to talk recording whose key was held as a capture released
/// or registered the hotkeys again: that forgets the held key and stops the
/// watcher that would see it let go, so its release would never come and
/// the recording would run on.
fn stop_a_held_hold(target: &(impl ActionTarget + ?Sized)) {
    log::info!("Hold to talk was held as the hotkeys were released: its recording stops");
    handle_release_edge(target, HotkeyAction::HoldToTalk);
}

/// Whether the hotkeys are released for a capture.
pub fn capture_suspended(runtime: &HotkeyRuntime) -> bool {
    lock_or_recover(&runtime.capture_released).is_some()
}

fn lock_or_recover<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The body of [`suspend_for_capture`] over the parts it uses.
/// True when Hold to talk was held: the caller stops its recording.
fn suspend_in(host: &dyn Host, runtime: &HotkeyRuntime, watchers: &impl Watchers) -> bool {
    if portal_owns_hotkeys(runtime) {
        return false;
    }
    let mut released = lock_or_recover(&runtime.capture_released);
    if released.is_some() {
        return false;
    }
    let Some(hotkeys) = lock_or_recover(&runtime.registered_set).clone() else {
        return false;
    };
    let hold_was_held = runtime.mark_released_once(HotkeyAction::HoldToTalk);
    unregister_hotkey_set(host, &hotkeys);
    runtime.replace_bindings(HashMap::new());
    watchers.configure_chords(Vec::new());
    watchers.configure_toggle(None, hotkeys.toggle_dictation_trigger);
    *released = Some(hotkeys);
    log::info!("Hotkeys released while a new combination is recorded");
    hold_was_held
}

/// The body of [`resume_after_capture`] over the parts it uses.
fn resume_in(
    host: &dyn Host,
    runtime: &HotkeyRuntime,
    watchers: &impl Watchers,
) -> Vec<HotkeyRegistrationFailure> {
    let Some(hotkeys) = lock_or_recover(&runtime.capture_released).clone() else {
        return Vec::new();
    };
    let failures = register_hotkey_set_in(host, runtime, watchers, &hotkeys);
    if failures.is_empty() {
        log::info!("Hotkeys registered again after recording a combination");
    } else {
        log::warn!(
            "After recording a combination, {} hotkeys could not be registered again",
            failures.len()
        );
    }
    failures
}

/// What [`register_bindings`] registered and what the watchers need.
struct Registration {
    failures: Vec<HotkeyRegistrationFailure>,
    chord_bindings: Vec<(ModifierChord, HotkeyAction)>,
    toggle_vk: Option<i32>,
}

/// Registers every binding in `hotkeys`: shortcuts with a key through the
/// host, modifier-only chords through the Windows chord watcher. Each binding
/// is attempted independently; failures are collected and returned while
/// every binding that did register stays registered.
fn register_hotkey_set(core: &Core, hotkeys: &HotkeySettings) -> Vec<HotkeyRegistrationFailure> {
    register_hotkey_set_in(
        core.host().as_ref(),
        core.hotkey_runtime(),
        &CoreWatchers(core),
        hotkeys,
    )
}

/// The body of [`register_hotkey_set`]: registers the bindings, then
/// configures the chord watcher, then the toggle watcher. Tests pass their
/// own [`Watchers`], so no test starts a keyboard-polling thread.
fn register_hotkey_set_in(
    host: &dyn Host,
    runtime: &HotkeyRuntime,
    watchers: &impl Watchers,
    hotkeys: &HotkeySettings,
) -> Vec<HotkeyRegistrationFailure> {
    // Whatever set is registered now, a capture's release is over.
    *lock_or_recover(&runtime.capture_released) = None;
    if !host.hotkeys_enabled() {
        // A copy without global hotkeys: nothing is grabbed, and no watcher
        // reads the keyboard. Any watcher left running is stopped.
        runtime.replace_bindings(HashMap::new());
        runtime.store_registration_errors(&[]);
        *lock_or_recover(&runtime.registered_set) = None;
        watchers.configure_chords(Vec::new());
        watchers.configure_toggle(None, hotkeys.toggle_dictation_trigger);
        return Vec::new();
    }
    let registration = register_bindings(host, runtime, hotkeys);
    *lock_or_recover(&runtime.registered_set) = Some(hotkeys.clone());

    watchers.configure_chords(registration.chord_bindings);

    // The toggle key gets a native press/release watcher whenever its binding
    // maps to a pollable virtual key (see configure_toggle_watcher), in both
    // modes. The watcher fires on the edge the toggle trigger selects.
    watchers.configure_toggle(registration.toggle_vk, hotkeys.toggle_dictation_trigger);

    registration.failures
}

/// Configures the two key watchers a registration asks for (Windows only;
/// elsewhere they only record that nothing is watched).
trait Watchers {
    /// Stops the chord watcher and starts one on `bindings` when there are any.
    fn configure_chords(&self, bindings: Vec<(ModifierChord, HotkeyAction)>);
    /// Stops the toggle watcher and starts one on `vk` when it is set.
    fn configure_toggle(&self, vk: Option<i32>, trigger: TriggerEdge);
}

/// The real watchers, run on the `Core` they poll for.
struct CoreWatchers<'a>(&'a Core);

impl Watchers for CoreWatchers<'_> {
    fn configure_chords(&self, bindings: Vec<(ModifierChord, HotkeyAction)>) {
        configure_chord_watcher(self.0, bindings);
    }

    fn configure_toggle(&self, vk: Option<i32>, trigger: TriggerEdge) {
        configure_toggle_watcher(self.0, vk, trigger);
    }
}

/// The host and runtime half of [`register_hotkey_set`]: registers the
/// shortcuts with a key and records the bindings, and says which chords and
/// toggle key the watchers must poll.
fn register_bindings(
    host: &dyn Host,
    runtime: &HotkeyRuntime,
    hotkeys: &HotkeySettings,
) -> Registration {
    let mut actions_by_id = HashMap::<u32, HotkeyAction>::new();
    let mut chord_bindings = Vec::<(ModifierChord, HotkeyAction)>::new();
    let mut failures = Vec::<HotkeyRegistrationFailure>::new();
    let mut record_failure = |action: HotkeyAction, shortcut: &str, message: String| {
        failures.push(HotkeyRegistrationFailure {
            action,
            shortcut: shortcut.to_string(),
            message,
        });
    };

    if portal_owns_hotkeys(runtime) {
        // The desktop owns the keys; nothing to grab. Bindings changed here
        // only become the suggestion for the next time the desktop asks.
        // The watchers are stopped (no chords, no toggle key).
        runtime.replace_bindings(HashMap::new());
        runtime.store_registration_errors(&[]);
        return Registration {
            failures,
            chord_bindings,
            toggle_vk: None,
        };
    }

    for action in actions_of(host) {
        if why_off(runtime, action).is_some() || action.is_unset(hotkeys) {
            continue;
        }
        let shortcut_text = action.shortcut(hotkeys);

        match parse_shortcut(shortcut_text) {
            Ok(ParsedShortcut::Plugin(shortcut)) => match host.register_shortcut(shortcut) {
                Ok(()) => {
                    log::debug!(
                        "Registered {:?} as shortcut id={} key={:?} mods={:?}",
                        action,
                        shortcut.id(),
                        shortcut.key,
                        shortcut.mods
                    );
                    actions_by_id.insert(shortcut.id(), action);
                }
                Err(error) => {
                    log::warn!(
                        "Registering {:?} ({}) failed: {}",
                        action,
                        shortcut_text,
                        error
                    );
                    record_failure(
                        action,
                        shortcut_text,
                        CommandError::hotkey_registration_failed(shortcut_text).message,
                    )
                }
            },
            Ok(ParsedShortcut::ModifierChord(chord)) => {
                if cfg!(windows) {
                    chord_bindings.push((chord, action));
                } else {
                    record_failure(
                        action,
                        shortcut_text,
                        format!(
                            "Could not register {}. {}",
                            shortcut_text,
                            modifier_only_unsupported()
                        ),
                    );
                }
            }
            Err(error) => record_failure(action, shortcut_text, error.message),
        }
    }

    let triggers = HOTKEY_ACTIONS
        .into_iter()
        .filter_map(|action| action.trigger(hotkeys).map(|edge| (action, edge)))
        .collect::<HashMap<_, _>>();

    runtime.replace_bindings(actions_by_id);
    runtime.store_registration_errors(&failures);
    runtime.store_triggers(triggers);

    let toggle_vk = match parse_shortcut(HotkeyAction::ToggleDictation.shortcut(hotkeys)) {
        Ok(ParsedShortcut::Plugin(shortcut)) => toggle_vk_for(shortcut),
        _ => None,
    };

    Registration {
        failures,
        chord_bindings,
        toggle_vk,
    }
}

/// The toggle key and its virtual key, while its watcher acts on it (a key
/// without modifiers, on Windows). `send_voice` takes Shift with it while a
/// recording runs.
pub(crate) fn toggle_key(runtime: &HotkeyRuntime) -> Option<(HotKey, u8)> {
    if !runtime.toggle_watched.load(Ordering::SeqCst) {
        return None;
    }
    let set = lock_or_recover(&runtime.registered_set);
    let shortcut = HotkeyAction::ToggleDictation.shortcut(set.as_ref()?);
    let Ok(ParsedShortcut::Plugin(shortcut)) = parse_shortcut(shortcut) else {
        return None;
    };
    Some((shortcut, u8::try_from(toggle_vk_for(shortcut)?).ok()?))
}

/// `shortcut` with Shift added.
pub(crate) fn with_shift(shortcut: HotKey) -> HotKey {
    HotKey::new(Some(shortcut.mods | Modifiers::SHIFT), shortcut.key)
}

/// Whether Shift is no part of the hold-to-talk shortcut (`hold`) or the
/// toggle one, and so means something when it is held with it.
pub(crate) fn shift_is_free(runtime: &HotkeyRuntime, hold: bool) -> bool {
    let action = if hold {
        HotkeyAction::HoldToTalk
    } else {
        HotkeyAction::ToggleDictation
    };
    let set = lock_or_recover(&runtime.registered_set);
    let Some(shortcut) = set.as_ref().map(|set| action.shortcut(set)) else {
        return true;
    };
    match parse_shortcut(shortcut) {
        Ok(ParsedShortcut::Plugin(shortcut)) => !shortcut.mods.contains(Modifiers::SHIFT),
        Ok(ParsedShortcut::ModifierChord(chord)) => !chord.shift,
        Err(_) => true,
    }
}

/// The chords that also start with Shift held: hold-to-talk, which then sends
/// the voice, unless its Shift version is a shortcut of its own.
#[cfg_attr(not(windows), allow(dead_code))]
fn starts_with_shift_too(
    bindings: &[(ModifierChord, HotkeyAction)],
    (chord, action): (ModifierChord, HotkeyAction),
) -> bool {
    let with_shift = ModifierChord {
        shift: true,
        ..chord
    };
    action == HotkeyAction::HoldToTalk
        && !chord.shift
        && bindings.iter().all(|(other, _)| *other != with_shift)
}

#[cfg(windows)]
fn toggle_vk_for(shortcut: HotKey) -> Option<i32> {
    // Only modifier-less bindings can be polled as a single key.
    if !shortcut.mods.is_empty() {
        return None;
    }
    code_to_vk(shortcut.key)
}

#[cfg(not(windows))]
fn toggle_vk_for(_shortcut: HotKey) -> Option<i32> {
    None
}

/// Stops any running chord watcher thread, stores the new chord bindings (so
/// status() can report them as registered), and starts a fresh watcher thread
/// when there is at least one chord to monitor. Called on initial
/// registration and on every rebind/reset/replace.
fn configure_chord_watcher(core: &Core, bindings: Vec<(ModifierChord, HotkeyAction)>) {
    let runtime = core.hotkey_runtime();

    if let Some(watcher) = runtime.take_watcher() {
        watcher.end();
    }

    runtime.store_chord_bindings(bindings.clone());

    if bindings.is_empty() {
        return;
    }

    #[cfg(windows)]
    {
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        let thread_core = core.clone();
        let spawned = std::thread::Builder::new()
            .name("scribe-chord-watcher".to_string())
            .spawn(move || windows_chord::run_watcher(thread_core, bindings, thread_stop));

        match spawned {
            Ok(thread) => {
                if let Ok(mut guard) = runtime.chord_watcher.lock() {
                    *guard = Some(ChordWatcherHandle { stop, thread });
                }
            }
            Err(error) => {
                log::error!("Failed to start chord watcher thread: {}", error);
                runtime.store_chord_bindings(Vec::new());
            }
        }
    }

    #[cfg(not(windows))]
    {
        // Modifier-only chords are rejected during registration on
        // non-Windows platforms, so this branch never sees a non-empty set.
        runtime.store_chord_bindings(Vec::new());
    }
}

/// Where each hotkey stands, for the Hotkeys page.
pub fn status(core: &Core, hotkeys: &HotkeySettings) -> Result<HotkeyStatus, CommandError> {
    Ok(status_in(
        core.host().as_ref(),
        core.hotkey_runtime(),
        hotkeys,
    ))
}

/// [`status`] of the saved hotkeys: the Hotkeys page's
/// `get_hotkey_status` and the native Home page's hotkeys card.
pub fn saved_status(core: &Core) -> Result<HotkeyStatus, CommandError> {
    let settings = core.backend().db()?.get_settings()?;
    status(core, &settings.hotkeys)
}

/// [`status`] over the parts it reads: the portal's status when the
/// portal owns the hotkeys, else what the host holds.
fn status_in(host: &dyn Host, runtime: &HotkeyRuntime, hotkeys: &HotkeySettings) -> HotkeyStatus {
    let actions = actions_of(host);
    #[cfg(target_os = "linux")]
    if portal_owns_hotkeys(runtime) {
        return wayland::status(runtime, hotkeys, actions);
    }
    native_status(runtime, hotkeys, actions, |shortcut| {
        host.is_shortcut_registered(shortcut)
    })
}

/// The status of hotkeys the app grabs itself (not the portal's), given
/// whether the host holds a shortcut.
fn native_status(
    runtime: &HotkeyRuntime,
    hotkeys: &HotkeySettings,
    actions: impl Iterator<Item = HotkeyAction>,
    is_registered: impl Fn(HotKey) -> bool,
) -> HotkeyStatus {
    let mut bindings = Vec::new();

    for action in actions {
        let shortcut = action.shortcut(hotkeys);
        if let Some(why) = why_off(runtime, action) {
            bindings.push(HotkeyBindingStatus {
                action,
                shortcut: shortcut.to_string(),
                normalized_shortcut: match parse_shortcut(shortcut) {
                    Ok(ParsedShortcut::Plugin(parsed)) => Some(parsed.to_string()),
                    Ok(ParsedShortcut::ModifierChord(chord)) => Some(chord.label()),
                    Err(_) => None,
                },
                trigger: action.trigger(hotkeys),
                registered: false,
                error: None,
                disabled_reason: Some(why.to_string()),
                system_trigger: None,
            });
            continue;
        }
        let registration_error = runtime.registration_error_for(action);
        let (normalized_shortcut, registered, error) = match parse_shortcut(shortcut) {
            _ if action.is_unset(hotkeys) => (None, false, None),
            Ok(ParsedShortcut::Plugin(parsed)) => {
                let registered = is_registered(parsed);
                let error = if registered { None } else { registration_error };

                (Some(parsed.to_string()), registered, error)
            }
            Ok(ParsedShortcut::ModifierChord(chord)) => {
                let registered = runtime.chord_is_registered(chord);
                let error = if registered {
                    None
                } else {
                    registration_error.or_else(|| {
                        (!cfg!(windows)).then(|| modifier_only_unsupported().to_string())
                    })
                };

                (Some(chord.label()), registered, error)
            }
            Err(error) => (None, false, Some(error.message)),
        };

        bindings.push(HotkeyBindingStatus {
            action,
            shortcut: shortcut.to_string(),
            normalized_shortcut,
            trigger: action.trigger(hotkeys),
            registered,
            error,
            disabled_reason: None,
            system_trigger: None,
        });
    }

    HotkeyStatus {
        bindings,
        note_chord_active: note_chord_active(hotkeys),
        note_chord_supported: cfg!(windows),
        hold_release_verification_required: cfg!(windows),
        backend: grab_backend(),
        portal_state: None,
        portal_configurable: false,
        control_command: control_command(),
    }
}

/// "native", or "x11OnWayland" when X11 grabs stand in on a Wayland desktop.
fn grab_backend() -> &'static str {
    #[cfg(target_os = "linux")]
    if crate::platform::session_kind() == crate::platform::SessionKind::Wayland {
        return "x11OnWayland";
    }
    "native"
}

fn control_command() -> Option<String> {
    #[cfg(target_os = "linux")]
    return crate::platform::control_command();
    #[cfg(not(target_os = "linux"))]
    None
}

/// Why a modifier-only chord can't be registered on this system.
fn modifier_only_unsupported() -> &'static str {
    if cfg!(target_os = "macos") {
        "macOS needs a key in the shortcut, such as Ctrl+Alt+Z."
    } else {
        "Linux needs a key in the shortcut, such as Ctrl+Alt+Space."
    }
}

fn portal_owns_hotkeys(runtime: &HotkeyRuntime) -> bool {
    runtime.portal_owns_hotkeys.load(Ordering::SeqCst)
}

/// The hold-toggle-key + tap-Q note chord, and the same with A, work only when
/// the toggle acts on release (so the key can be held) AND its bind is a
/// pollable single key (the watcher that grabs the letters polls a virtual
/// key). Always false off Windows, where `toggle_vk_for` returns None.
fn note_chord_active(hotkeys: &HotkeySettings) -> bool {
    hotkeys.toggle_dictation_trigger == TriggerEdge::Release
        && matches!(
            parse_shortcut(HotkeyAction::ToggleDictation.shortcut(hotkeys)),
            Ok(ParsedShortcut::Plugin(shortcut)) if toggle_vk_for(shortcut).is_some()
        )
}

/// What a hotkey edge acts through: the engine's [`Core`] in the app, and a
/// recorder in the tests (no test can build a `Core` yet).
pub(crate) trait ActionTarget {
    /// Where the events go and the main window is.
    fn host(&self) -> &dyn Host;
    /// The registered hotkeys' live state.
    fn runtime(&self) -> &HotkeyRuntime;
    /// Queues dictation work on the dictation worker and returns. The
    /// use is counted when it does something ([`crate::hotkey_uses`]).
    fn submit(&self, intent: Intent);
    /// Counts a use of a hotkey that is not dictation work.
    fn count(&self, action: HotkeyUse);
    /// Whether the Open Dashboard hotkey hides a dashboard already in front
    /// (the setting; true when it can't be read).
    fn dashboard_hotkey_toggles(&self) -> bool;
    /// Turns all-day listening on or off, and returns at once.
    fn toggle_listening(&self);
}

impl ActionTarget for Core {
    fn host(&self) -> &dyn Host {
        Core::host(self).as_ref()
    }

    fn runtime(&self) -> &HotkeyRuntime {
        self.hotkey_runtime()
    }

    fn submit(&self, intent: Intent) {
        dictation_worker::submit_hotkey(self, intent);
    }

    fn count(&self, action: HotkeyUse) {
        hotkey_uses::count(self, action);
    }

    fn dashboard_hotkey_toggles(&self) -> bool {
        self.backend()
            .db()
            .and_then(|db| db.get_settings())
            .map(|settings| settings.dashboard_hotkey_toggles)
            .unwrap_or(true)
    }

    fn toggle_listening(&self) {
        self.listening().toggle();
    }
}

/// Press edge of a binding. Hold-to-talk always starts here (it is push-to-talk
/// and uses both edges); single-shot actions fire only when their configured
/// trigger is Press. Reached by the plugin shortcut handler (on the main
/// thread) and the modifier-chord watcher, so dictation actions only queue
/// work on the dictation worker and return.
pub(crate) fn handle_press_edge(target: &(impl ActionTarget + ?Sized), action: HotkeyAction) {
    if action == HotkeyAction::HoldToTalk {
        target.host().emit(hotkey_action_event(action.event_name()));
        target.submit(Intent::StartHold);
        return;
    }

    if target.runtime().trigger_for(action) == TriggerEdge::Press {
        run_action(target, action);
    }
}

/// Release edge of a binding. Hold-to-talk always stops here; single-shot
/// actions fire only when their configured trigger is Release.
pub(crate) fn handle_release_edge(target: &(impl ActionTarget + ?Sized), action: HotkeyAction) {
    if action == HotkeyAction::HoldToTalk {
        target.submit(Intent::Stop);
        return;
    }

    if target.runtime().trigger_for(action) == TriggerEdge::Release {
        run_action(target, action);
    }
}

/// Performs a single-shot action (toggle / paste / open dashboard) and emits
/// the frontend hotkey-action event. Called on whichever edge the action's
/// trigger selects. Hold-to-talk is not a single-shot action and is ignored.
pub(crate) fn run_action(target: &(impl ActionTarget + ?Sized), action: HotkeyAction) {
    target.host().emit(hotkey_action_event(action.event_name()));

    let result = match action {
        HotkeyAction::ToggleDictation => {
            // Clear the pressed mark so a toggle bound to a key that delivers
            // no Released event (modifier-less keys, modifier chords) still
            // re-fires on the next press.
            target
                .runtime()
                .mark_released_once(HotkeyAction::ToggleDictation);
            target.submit(Intent::Toggle);
            Ok(())
        }
        HotkeyAction::PasteLastTranscript => {
            target.submit(Intent::PasteLast);
            Ok(())
        }
        HotkeyAction::PasteLastAudio => {
            target.submit(Intent::PasteLastAudio);
            Ok(())
        }
        HotkeyAction::PasteLastNote => {
            target.submit(Intent::PasteLastNote);
            Ok(())
        }
        // Not dictation work: they go past its worker, so they work during a
        // dictation too.
        HotkeyAction::ToggleListening => {
            target.toggle_listening();
            Ok(())
        }
        // It deletes nothing by itself: the window asks first, about the
        // minutes before this moment.
        HotkeyAction::DeleteLastMinutes => target.host().open_dashboard(Some(DELETE_LAST_ROUTE)),
        HotkeyAction::OpenDashboard => {
            target.count(HotkeyUse::OpenDashboard);
            if target.dashboard_hotkey_toggles() {
                target.host().toggle_dashboard()
            } else {
                target.host().open_dashboard(None)
            }
        }
        // Discards the in-progress recording without transcribing. A no-op when
        // nothing is recording, so a stray press is harmless.
        HotkeyAction::DiscardDictation => {
            target.submit(Intent::Cancel);
            Ok(())
        }
        // Voice Transform Selection (tap to start, tap again, or let silence
        // auto-stop end it, to finish). Starting captures the focused app's
        // selection and records a spoken *instruction*; stopping flows through
        // the normal stop and transcribe path, but because the recording is
        // flagged `is_transform` the transcription is routed to the transform
        // engine (rewrite the captured selection in place) instead of being
        // saved or pasted as dictation. The typed-instruction Dashboard panel
        // remains as an alternative.
        HotkeyAction::TransformSelection => {
            target.submit(Intent::ToggleTransform);
            Ok(())
        }
        HotkeyAction::HoldToTalk => return,
    };

    if let Err(error) = result {
        audio::emit_recording_error(target.host(), error);
    }
}

/// A letter was tapped while the toggle key is held: it starts a recording as
/// a note (Q) or as one that goes out as audio (A), or stops the one that runs
/// as that.
fn handle_hold_letter(target: &(impl ActionTarget + ?Sized), letter: Letter) {
    match letter {
        Letter::Note => {
            log::info!("Note chord (Q) pressed during toggle hold");
            target.host().emit(hotkey_action_event("note_dictation"));
            target.submit(Intent::ToggleNote);
        }
        // Announced as the toggle key went down.
        Letter::Voice => {
            log::info!("Voice chord (A) pressed during toggle hold");
            target.submit(Intent::ToggleVoice);
        }
    }
}

/// Captures the focused app's current selection and starts a transform
/// recording for the spoken instruction. Aborts with a friendly notice when
/// Local AI is off or nothing is selected, so the user never records an
/// instruction for an empty selection. Runs on the dictation worker.
pub(crate) fn start_transform(core: &Core) -> Result<(), CommandError> {
    // Second guard behind registration: never copy a selection while Local AI
    // is off.
    let settings = core.backend().db()?.get_settings()?;
    if let Err(error) = crate::selection_transform::ensure_enabled(&settings) {
        crate::selection_transform::announce_failed(core.host().as_ref(), &error.message);
        return Ok(());
    }
    // Nothing is copied for an instruction that could not be transcribed.
    audio::refuse_without_model(core)?;

    let captured = match crate::selection_transform::capture_selection() {
        // A copy that changed nothing comes back as None.
        Ok(captured) => captured.filter(|captured| !captured.selection.trim().is_empty()),
        Err(error) => {
            crate::selection_transform::announce_failed(core.host().as_ref(), &error.message);
            return Ok(());
        }
    };
    let Some(captured) = captured else {
        crate::selection_transform::announce_failed(
            core.host().as_ref(),
            "Highlight some text first, then trigger Transform Selection.",
        );
        return Ok(());
    };

    let request = audio::StartRecordingRequest {
        is_transform: true,
        ..Default::default()
    };
    audio::start_recording(core, Some(request), true)?;
    core.backend().set_pending_transform(captured);
    Ok(())
}

/// Releases every shortcut with a key in `hotkeys` that the host holds. Runs
/// on an engine thread (see [`Host::unregister_shortcut`]).
fn unregister_hotkey_set(host: &dyn Host, hotkeys: &HotkeySettings) {
    let shortcuts = HOTKEY_ACTIONS
        .into_iter()
        .filter_map(|action| match parse_shortcut(action.shortcut(hotkeys)) {
            Ok(ParsedShortcut::Plugin(shortcut)) => Some(shortcut),
            _ => None,
        })
        .collect::<Vec<_>>();

    unregister_shortcuts(host, &shortcuts);
}

/// Asks first: the plugin may refuse to release a shortcut it does not hold.
fn unregister_shortcuts(host: &dyn Host, shortcuts: &[HotKey]) {
    for shortcut in shortcuts {
        if host.is_shortcut_registered(*shortcut) {
            let _ = host.unregister_shortcut(*shortcut);
        }
    }
}

pub fn parse_shortcut(shortcut: &str) -> Result<ParsedShortcut, CommandError> {
    if let Some(chord) = parse_modifier_chord(shortcut) {
        return Ok(ParsedShortcut::ModifierChord(chord));
    }

    let normalized = normalize_shortcut(shortcut);
    HotKey::from_str(&normalized)
        .map(ParsedShortcut::Plugin)
        .map_err(|error| CommandError::invalid_hotkey(shortcut, error))
}

/// Returns Some when every +-separated token is a modifier name
/// (case-insensitive): Ctrl/Control, Shift, Alt/Option,
/// Win/Windows/Super/Meta/Cmd/Command. Anything else (including empty
/// strings or trailing '+') falls through to the plugin parser.
fn parse_modifier_chord(shortcut: &str) -> Option<ModifierChord> {
    if shortcut.trim().is_empty() {
        return None;
    }

    let mut chord = ModifierChord::default();

    for token in shortcut.split('+') {
        match token.trim().to_ascii_lowercase().as_str() {
            "ctrl" | "control" => chord.ctrl = true,
            "shift" => chord.shift = true,
            "alt" | "option" => chord.alt = true,
            "win" | "windows" | "super" | "meta" | "cmd" | "command" => chord.win = true,
            _ => return None,
        }
    }

    if chord.is_empty() {
        None
    } else {
        Some(chord)
    }
}

fn normalize_shortcut(shortcut: &str) -> String {
    shortcut
        .split('+')
        .map(|token| match token.trim().to_ascii_lowercase().as_str() {
            "win" | "windows" | "meta" => "Super".to_string(),
            "control" => "Ctrl".to_string(),
            "~" | "`" | "tilde" | "backquote" => "Backquote".to_string(),
            other => other.to_string(),
        })
        .collect::<Vec<_>>()
        .join("+")
}

#[cfg(windows)]
fn dispatch_chord_pressed(core: &Core, action: HotkeyAction) {
    if !core.hotkey_runtime().mark_pressed_once(action) {
        return;
    }
    handle_press_edge(core, action);
}

#[cfg(windows)]
fn dispatch_chord_released(core: &Core, action: HotkeyAction) {
    if !core.hotkey_runtime().mark_released_once(action) {
        return;
    }
    handle_release_edge(core, action);
}

#[cfg(windows)]
mod windows_chord {
    use std::{
        sync::{atomic::AtomicBool, Arc},
        time::{Duration, Instant},
    };

    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_CONTROL, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU,
        VK_PACKET, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
    };

    use super::{dispatch_chord_pressed, dispatch_chord_released, HotkeyAction, ModifierChord};
    use crate::{core::Core, key_watch, platform};

    const POLL_INTERVAL: Duration = Duration::from_millis(30);
    const ARMING_DELAY: Duration = Duration::from_millis(150);
    /// 0x01..=0x06 are mouse buttons (VK_LBUTTON..VK_XBUTTON2); start above.
    const FIRST_SCANNED_VK: u16 = 0x08;
    const LAST_SCANNED_VK: u16 = 0xFE;

    #[derive(Debug, Clone, Copy)]
    enum ChordState {
        /// Waiting for the chord modifiers to be held down.
        Idle,
        /// Chord is down; firing at the deadline unless another key shows up.
        Arming(Instant),
        /// The press edge has fired; waiting for a modifier release.
        Active,
        /// Aborted or finished; waiting for all chord modifiers to be
        /// released before re-arming.
        Suppressed,
    }

    /// Polls the modifier chords while one is held or keys move, and rests
    /// otherwise (`key_watch`). A lasting thread, so it owns its handle.
    pub(super) fn run_watcher(
        core: Core,
        bindings: Vec<(ModifierChord, HotkeyAction)>,
        stop: Arc<AtomicBool>,
    ) {
        let mut states = vec![ChordState::Idle; bindings.len()];
        let voice = core.host().sends_voice();
        let shift_too: Vec<bool> = bindings
            .iter()
            .map(|binding| voice && super::starts_with_shift_too(&bindings, *binding))
            .collect();

        let look = || {
            let snapshot = ModifierSnapshot::capture();

            for (index, (chord, action)) in bindings.iter().enumerate() {
                // Shift with hold-to-talk sends the voice (`send_voice`).
                let mut snapshot = snapshot;
                snapshot.shift &= !shift_too[index];
                states[index] = step(&core, *chord, *action, states[index], snapshot);
            }

            states
                .iter()
                .any(|state| !matches!(state, ChordState::Idle))
        };
        platform::listen_for_keys();
        key_watch::watch(
            platform::keys(),
            platform::hears_keys,
            POLL_INTERVAL,
            &stop,
            look,
        );
    }

    fn step(
        core: &Core,
        chord: ModifierChord,
        action: HotkeyAction,
        state: ChordState,
        snapshot: ModifierSnapshot,
    ) -> ChordState {
        match state {
            ChordState::Idle => {
                if snapshot.exactly(chord) {
                    ChordState::Arming(Instant::now() + ARMING_DELAY)
                } else {
                    ChordState::Idle
                }
            }
            ChordState::Arming(deadline) => {
                if !snapshot.holds_all(chord) {
                    // Chord released before the arming delay elapsed.
                    ChordState::Idle
                } else if !snapshot.exactly(chord) {
                    // An extra modifier joined; this is some other chord.
                    ChordState::Suppressed
                } else if non_modifier_key_down() {
                    // The user was typing a normal shortcut like Ctrl+Shift+T.
                    ChordState::Suppressed
                } else if Instant::now() >= deadline {
                    dispatch_chord_pressed(core, action);
                    ChordState::Active
                } else {
                    ChordState::Arming(deadline)
                }
            }
            ChordState::Active => {
                if !snapshot.holds_all(chord) {
                    dispatch_chord_released(core, action);
                    ChordState::Suppressed
                } else {
                    ChordState::Active
                }
            }
            ChordState::Suppressed => {
                if snapshot.holds_any(chord) {
                    ChordState::Suppressed
                } else {
                    ChordState::Idle
                }
            }
        }
    }

    #[derive(Debug, Clone, Copy)]
    struct ModifierSnapshot {
        ctrl: bool,
        shift: bool,
        alt: bool,
        win: bool,
    }

    impl ModifierSnapshot {
        fn capture() -> Self {
            Self {
                ctrl: vk_down(VK_CONTROL.0),
                shift: vk_down(VK_SHIFT.0),
                alt: vk_down(VK_MENU.0),
                win: vk_down(VK_LWIN.0) || vk_down(VK_RWIN.0),
            }
        }

        /// Exactly the chord's modifiers are down, no more and no less.
        fn exactly(self, chord: ModifierChord) -> bool {
            self.ctrl == chord.ctrl
                && self.shift == chord.shift
                && self.alt == chord.alt
                && self.win == chord.win
        }

        /// Every modifier in the chord is still down (extras allowed).
        fn holds_all(self, chord: ModifierChord) -> bool {
            (!chord.ctrl || self.ctrl)
                && (!chord.shift || self.shift)
                && (!chord.alt || self.alt)
                && (!chord.win || self.win)
        }

        /// At least one modifier in the chord is still down.
        fn holds_any(self, chord: ModifierChord) -> bool {
            (chord.ctrl && self.ctrl)
                || (chord.shift && self.shift)
                || (chord.alt && self.alt)
                || (chord.win && self.win)
        }
    }

    fn vk_down(vk: u16) -> bool {
        (unsafe { GetAsyncKeyState(vk as i32) } as u16 & 0x8000) != 0
    }

    fn is_modifier_vk(vk: u16) -> bool {
        [
            VK_SHIFT,
            VK_CONTROL,
            VK_MENU,
            VK_LWIN,
            VK_RWIN,
            VK_LSHIFT,
            VK_RSHIFT,
            VK_LCONTROL,
            VK_RCONTROL,
            VK_LMENU,
            VK_RMENU,
        ]
        .iter()
        .any(|modifier| modifier.0 == vk)
    }

    /// Scans the virtual-key range (skipping mouse buttons and modifiers) for
    /// any currently held non-modifier key.
    fn non_modifier_key_down() -> bool {
        for vk in FIRST_SCANNED_VK..=LAST_SCANNED_VK {
            if is_modifier_vk(vk) || vk == VK_PACKET.0 {
                continue;
            }

            if vk_down(vk) {
                return true;
            }
        }

        false
    }
}

/// Hotkeys through the desktop's GlobalShortcuts portal on Wayland.
#[cfg(target_os = "linux")]
mod wayland {
    use std::sync::{atomic::Ordering, Arc};

    use super::{
        actions_of, handle_press_edge, handle_release_edge, run_action, why_off, HotkeyAction,
        HotkeyBindingStatus, HotkeyRuntime, HotkeyStatus, PortalState,
    };
    use crate::{
        core::Core,
        platform::{
            shortcuts::{self, PortalShortcutsState, ShortcutSpec},
            SessionKind,
        },
        settings::HotkeySettings,
    };

    /// What the desktop's dialog lists for each action.
    fn description(action: HotkeyAction) -> &'static str {
        match action {
            HotkeyAction::HoldToTalk => "Hold to talk (Scribe)",
            HotkeyAction::ToggleDictation => "Start or stop dictation (Scribe)",
            HotkeyAction::PasteLastTranscript => "Paste the last dictation (Scribe)",
            HotkeyAction::OpenDashboard => "Show Scribe",
            HotkeyAction::DiscardDictation => "Cancel the recording (Scribe)",
            HotkeyAction::TransformSelection => "Transform the selected text (Scribe)",
            HotkeyAction::PasteLastAudio => "Paste the last audio (Scribe)",
            HotkeyAction::PasteLastNote => "Paste the last note (Scribe)",
            HotkeyAction::ToggleListening => "Turn all-day listening on or off (Scribe)",
            HotkeyAction::DeleteLastMinutes => "Delete the last 10 minutes heard (Scribe)",
        }
    }

    pub(super) fn specs(
        hotkeys: &HotkeySettings,
        actions: impl Iterator<Item = HotkeyAction>,
    ) -> Vec<ShortcutSpec> {
        actions
            .filter(|action| !action.is_unset(hotkeys))
            .map(|action| ShortcutSpec {
                id: action.event_name().to_string(),
                description: description(action).to_string(),
                preferred_trigger: shortcuts::xdg_trigger(action.shortcut(hotkeys)),
            })
            .collect()
    }

    /// On a Wayland session, hands the hotkeys to the GlobalShortcuts portal
    /// when the desktop has one. Without it, the X11 grabs stay (they fire
    /// while an X11 app has focus) and the Hotkeys page explains how to bind
    /// Scribe's command in the desktop's keyboard settings. The portal keeps
    /// its event callback for good, so the callback owns its handle.
    pub(super) fn start_portal(core: &Core, hotkeys: &HotkeySettings) {
        if crate::platform::session_kind() != SessionKind::Wayland {
            return;
        }
        let callback_core = core.clone();
        let owns = shortcuts::start(
            specs(hotkeys, actions_of(core.host().as_ref())),
            Arc::new(move |id: &str, down: bool| on_portal_event(&callback_core, id, down)),
        );
        log::info!(
            "Wayland session: hotkeys through {}",
            if owns {
                "the GlobalShortcuts portal"
            } else {
                "X11 grabs (no GlobalShortcuts portal)"
            }
        );
        core.hotkey_runtime()
            .portal_owns_hotkeys
            .store(owns, Ordering::SeqCst);
    }

    /// A portal shortcut went down or up. Hold to talk uses both edges; the
    /// other actions act on press, since the desktop, not Scribe, decides
    /// the keys there and some desktops don't report releases reliably.
    fn on_portal_event(core: &Core, id: &str, down: bool) {
        let Ok(action) = HotkeyAction::parse(id) else {
            log::debug!("Ignoring unknown portal shortcut {id}");
            return;
        };
        let runtime = core.hotkey_runtime();
        if why_off(runtime, action).is_some() {
            return;
        }
        // A portal that answered after startup gave up on it: the X11 grabs
        // are in charge then, and one key press must not act twice.
        if !runtime.portal_owns_hotkeys.load(Ordering::SeqCst) {
            return;
        }
        if down {
            if !runtime.mark_pressed_once(action) {
                return;
            }
            if action == HotkeyAction::HoldToTalk {
                handle_press_edge(core, action);
            } else {
                run_action(core, action);
            }
        } else if runtime.mark_released_once(action) && action == HotkeyAction::HoldToTalk {
            handle_release_edge(core, action);
        }
    }

    pub(super) fn status(
        runtime: &HotkeyRuntime,
        hotkeys: &HotkeySettings,
        actions: impl Iterator<Item = HotkeyAction>,
    ) -> HotkeyStatus {
        let portal = shortcuts::status().unwrap_or_default();
        let state = match portal.state {
            PortalShortcutsState::Starting => PortalState::Starting,
            PortalShortcutsState::Unavailable => PortalState::Unavailable,
            PortalShortcutsState::Declined => PortalState::Declined,
            PortalShortcutsState::Active => PortalState::Active,
        };
        let bindings = actions
            .map(|action| {
                let trigger = portal
                    .triggers
                    .get(action.event_name())
                    .filter(|trigger| !trigger.trim().is_empty())
                    .cloned();
                let off = why_off(runtime, action);
                let registered = off.is_none() && state == PortalState::Active && trigger.is_some();
                let missing = off.is_none() && !registered && !action.is_unset(hotkeys);
                let error = missing.then(|| {
                    match state {
                        PortalState::Starting => "Waiting for your desktop's shortcut dialog.",
                        PortalState::Declined => {
                            "Not set up: the desktop's shortcut dialog was cancelled."
                        }
                        _ => "No keys assigned in your desktop's shortcut settings.",
                    }
                    .to_string()
                });
                HotkeyBindingStatus {
                    action,
                    shortcut: action.shortcut(hotkeys).to_string(),
                    normalized_shortcut: None,
                    trigger: None,
                    registered,
                    error,
                    disabled_reason: off.map(str::to_string),
                    system_trigger: trigger,
                }
            })
            .collect();
        HotkeyStatus {
            bindings,
            note_chord_active: false,
            note_chord_supported: false,
            hold_release_verification_required: false,
            backend: "portal",
            portal_state: Some(state),
            portal_configurable: portal.configurable,
            control_command: crate::platform::control_command(),
        }
    }
}

/// An [`ActionTarget`] for tests: a `RecordingHost`, a hotkey runtime, and
/// the intents queued, each with how many events the host had been sent
/// when it was queued (so a test can pin an event before its intent).
#[cfg(test)]
pub(crate) mod test_target {
    use std::sync::Mutex;

    use super::{ActionTarget, HotkeyRuntime};
    use crate::{
        dictation_worker::Intent,
        host::{Flavor, Host, RecordingHost},
        hotkey_uses::HotkeyUse,
        paths::Paths,
    };

    pub(crate) struct Recorder {
        pub(crate) host: RecordingHost,
        pub(crate) runtime: HotkeyRuntime,
        pub(crate) dashboard_toggles: bool,
        submitted: Mutex<Vec<(Intent, usize)>>,
        pub(crate) counted: Mutex<Vec<HotkeyUse>>,
        /// How often all-day listening was to be turned on or off.
        pub(crate) listening_toggled: Mutex<usize>,
    }

    impl Recorder {
        pub(crate) fn new() -> Self {
            Self {
                host: RecordingHost::new(
                    Paths::from_parts("/d".into(), "/c".into(), "/l".into(), None, None),
                    Flavor::Stable,
                ),
                runtime: HotkeyRuntime::default(),
                dashboard_toggles: true,
                submitted: Mutex::new(Vec::new()),
                counted: Mutex::default(),
                listening_toggled: Mutex::default(),
            }
        }

        /// The intents queued so far, oldest first, each with the number of
        /// events sent before it.
        pub(crate) fn submitted(&self) -> Vec<(Intent, usize)> {
            self.submitted.lock().unwrap().clone()
        }

        /// The `scribe:hotkey-action` payloads sent so far (and the names
        /// of any other events), oldest first.
        pub(crate) fn event_names(&self) -> Vec<String> {
            self.host
                .events()
                .iter()
                .map(|event| match event.name() {
                    "scribe:hotkey-action" => event.payload().as_str().unwrap().to_string(),
                    other => other.to_string(),
                })
                .collect()
        }
    }

    impl ActionTarget for Recorder {
        fn host(&self) -> &dyn Host {
            &self.host
        }

        fn runtime(&self) -> &HotkeyRuntime {
            &self.runtime
        }

        fn submit(&self, intent: Intent) {
            let sent = self.host.events().len();
            self.submitted.lock().unwrap().push((intent, sent));
        }

        fn count(&self, action: HotkeyUse) {
            self.counted.lock().unwrap().push(action);
        }

        fn dashboard_hotkey_toggles(&self) -> bool {
            self.dashboard_toggles
        }

        fn toggle_listening(&self) {
            *self.listening_toggled.lock().unwrap() += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::{Failing, HostCall, Recorded};
    use crate::settings::AppSettings;
    use test_target::Recorder;

    #[test]
    fn opening_the_dashboard_counts_once() {
        let target = Recorder::new();
        run_action(&target, HotkeyAction::OpenDashboard);
        assert_eq!(*target.counted.lock().unwrap(), [HotkeyUse::OpenDashboard]);
    }

    /// Transform Selection needs Local AI, the two of all-day listening its
    /// setup. Every other action always has its keys.
    #[test]
    fn an_action_without_a_use_is_off() {
        let runtime = HotkeyRuntime::default();
        for (local_ai, listening) in [(false, false), (true, false), (false, true), (true, true)] {
            set_uses(&runtime, local_ai, listening);
            for action in HOTKEY_ACTIONS {
                let on = match action {
                    HotkeyAction::TransformSelection => local_ai,
                    HotkeyAction::ToggleListening | HotkeyAction::DeleteLastMinutes => listening,
                    _ => true,
                };
                let off = why_off(&runtime, action);
                assert_eq!(off.is_none(), on, "{action:?}: {off:?}");
            }
        }
    }

    #[test]
    fn a_change_of_local_ai_or_the_setup_registers_the_keys_anew() {
        let before = AppSettings::default();
        let with = |change: fn(&mut AppSettings)| {
            let mut settings = before.clone();
            change(&mut settings);
            settings
        };
        assert!(!uses_differ(&before, &before));
        assert!(uses_differ(
            &before,
            &with(|s| s.notes_analysis_enabled = !s.notes_analysis_enabled)
        ));
        assert!(uses_differ(&before, &with(|s| s.listening_set_up = true)));
        assert!(!uses_differ(
            &before,
            &with(|s| s.listening_saves_audio = !s.listening_saves_audio)
        ));
    }

    fn recording_host() -> crate::host::RecordingHost {
        crate::host::RecordingHost::new(
            crate::paths::Paths::from_parts("/d".into(), "/c".into(), "/l".into(), None, None),
            crate::host::Flavor::Stable,
        )
    }

    /// The failures go to the host under the event name and with the payload
    /// the web view listens for (`HotkeyRegistrationFailedEvent` in
    /// app/src/backend.ts).
    #[test]
    fn registration_failures_reach_the_host_as_before() {
        let host = recording_host();
        let failures = vec![HotkeyRegistrationFailure {
            action: HotkeyAction::HoldToTalk,
            shortcut: "Ctrl+Alt+Space".into(),
            message: "Taken by another app.".into(),
        }];

        emit_registration_failures(&host, &failures);

        let events = host.events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].name(), "scribe:hotkey-registration-failed");
        assert_eq!(
            events[0].payload(),
            serde_json::json!({
                "failures": [{
                    "action": "holdToTalk",
                    "shortcut": "Ctrl+Alt+Space",
                    "message": "Taken by another app.",
                }]
            })
        );
    }

    #[test]
    fn no_failures_send_no_event() {
        let host = recording_host();
        emit_registration_failures(&host, &[]);
        assert!(host.events().is_empty());
    }

    /// `scribe:hotkey-action` carries the bare action name, as the `&str`
    /// payload did before.
    #[test]
    fn the_hotkey_action_event_carries_the_bare_name() {
        for name in HOTKEY_ACTIONS
            .into_iter()
            .map(HotkeyAction::event_name)
            .chain(["note_dictation"])
        {
            let event = hotkey_action_event(name);
            assert_eq!(event.name(), "scribe:hotkey-action");
            assert_eq!(event.payload(), serde_json::to_value(name).unwrap());
        }
    }

    fn keyed_hotkeys() -> HotkeySettings {
        HotkeySettings {
            hold_to_talk: "Ctrl+Alt+Space".to_string(),
            toggle_dictation: "Ctrl+Alt+T".to_string(),
            paste_last_transcript: "Ctrl+Alt+V".to_string(),
            open_dashboard: "Ctrl+Alt+D".to_string(),
            discard_dictation: "Ctrl+Alt+X".to_string(),
            transform_selection: "Ctrl+Alt+R".to_string(),
            ..Default::default()
        }
    }

    /// The same with the ones that may have none.
    fn all_keyed_hotkeys() -> HotkeySettings {
        HotkeySettings {
            paste_last_audio: Some("Ctrl+Alt+A".to_string()),
            paste_last_note: Some("Ctrl+Alt+Q".to_string()),
            toggle_listening: Some("Ctrl+Alt+L".to_string()),
            delete_last_minutes: Some("Ctrl+Alt+Backspace".to_string()),
            ..keyed_hotkeys()
        }
    }

    /// The native app: it has all-day listening.
    fn listening_host() -> crate::host::RecordingHost {
        let host = recording_host();
        host.listen_all_day();
        host
    }

    const LISTENING: [HotkeyAction; 2] = [
        HotkeyAction::ToggleListening,
        HotkeyAction::DeleteLastMinutes,
    ];

    fn binding(status: &HotkeyStatus, action: HotkeyAction) -> &HotkeyBindingStatus {
        status
            .bindings
            .iter()
            .find(|binding| binding.action == action)
            .unwrap()
    }

    /// The Hotkeys page reads the runtime for the Local AI switch and the
    /// stored errors, and the plugin for what is registered.
    #[test]
    fn native_status_reads_the_runtime_and_the_plugin() {
        let runtime = HotkeyRuntime::default();
        let hotkeys = keyed_hotkeys();

        let status = native_status(&runtime, &hotkeys, actions(true), |_| true);
        assert_eq!(status.bindings.len(), HOTKEY_ACTIONS.len());
        let transform = binding(&status, HotkeyAction::TransformSelection);
        assert!(!transform.registered);
        assert!(transform.disabled_reason.is_some());
        for action in LISTENING {
            let row = binding(&status, action);
            assert!(!row.registered && row.error.is_none());
            assert_eq!(row.disabled_reason.as_deref(), Some(LISTENING_NOT_SET_UP));
        }
        let toggle = binding(&status, HotkeyAction::ToggleDictation);
        assert!(toggle.registered);
        assert_eq!(toggle.error, None);
        assert_eq!(toggle.trigger, Some(hotkeys.toggle_dictation_trigger));
        assert_eq!(binding(&status, HotkeyAction::HoldToTalk).trigger, None);

        set_uses(&runtime, true, false);
        runtime.store_registration_errors(&[HotkeyRegistrationFailure {
            action: HotkeyAction::PasteLastTranscript,
            shortcut: hotkeys.paste_last_transcript.clone(),
            message: "Taken.".into(),
        }]);
        let status = native_status(&runtime, &hotkeys, actions(true), |_| false);
        let transform = binding(&status, HotkeyAction::TransformSelection);
        assert_eq!(transform.disabled_reason, None);
        assert!(!transform.registered);
        let paste = binding(&status, HotkeyAction::PasteLastTranscript);
        assert!(!paste.registered);
        assert_eq!(paste.error.as_deref(), Some("Taken."));
        assert_eq!(binding(&status, HotkeyAction::ToggleDictation).error, None);
    }

    /// Without a shortcut the actions that may do without are neither
    /// registered nor failed, and an empty one is no duplicate of another.
    #[test]
    fn an_action_without_a_shortcut_is_left_out() {
        for none in [None, Some(String::new())] {
            let hotkeys = HotkeySettings {
                paste_last_audio: none.clone(),
                paste_last_note: none.clone(),
                toggle_listening: none.clone(),
                delete_last_minutes: none,
                ..keyed_hotkeys()
            };
            validate_hotkeys(&hotkeys).unwrap();
            let host = listening_host();
            let runtime = HotkeyRuntime::default();
            set_uses(&runtime, false, true);
            let registration = register_bindings(&host, &runtime, &hotkeys);
            assert!(registration.failures.is_empty());
            assert_eq!(host.calls().len(), 5);

            let status = native_status(&runtime, &hotkeys, actions(true), |_| true);
            for action in HOTKEY_ACTIONS.into_iter().filter(|a| a.can_be_unset()) {
                let binding = binding(&status, action);
                assert_eq!(binding.shortcut, "");
                assert_eq!(binding.normalized_shortcut, None);
                assert!(!binding.registered);
                assert_eq!(binding.error, None);
                assert_eq!(binding.disabled_reason, None);
            }
        }
        // Every other action needs one.
        let hotkeys = HotkeySettings {
            open_dashboard: String::new(),
            ..keyed_hotkeys()
        };
        assert_eq!(
            validate_hotkeys(&hotkeys).unwrap_err().code,
            "invalid_hotkey"
        );
    }

    fn new_keys(hotkeys: &HotkeySettings) -> [Option<&str>; 2] {
        [&hotkeys.paste_last_audio, &hotkeys.paste_last_note].map(|key| key.as_deref())
    }

    fn listening_keys(hotkeys: &HotkeySettings) -> [Option<&str>; 2] {
        [&hotkeys.toggle_listening, &hotkeys.delete_last_minutes].map(|key| key.as_deref())
    }

    /// The keys of all-day listening are given in the same way, at the first
    /// start of an app that has it.
    #[test]
    fn the_listening_keys_go_only_where_nothing_uses_them() {
        let nothing = |_, _| false;
        let delete = |key| DELETE_LAST_MINUTES_GETS_A_KEY.then_some(key);
        let (without, with) = (recording_host(), listening_host());
        let mut hotkeys = keyed_hotkeys();
        assert!(give_new_keys_in(&mut hotkeys, &without, false, nothing));
        assert_eq!(listening_keys(&hotkeys), [None, None], "nothing decided");
        // The user has used Scribe since, with keys of their own.
        assert!(give_new_keys_in(&mut hotkeys, &with, false, nothing));
        assert_eq!(
            listening_keys(&hotkeys),
            [Some("Ctrl+Alt+L"), delete("Ctrl+Alt+Backspace")]
        );
        assert!(
            !give_new_keys_in(&mut hotkeys, &with, false, nothing),
            "once"
        );
        validate_hotkeys(&hotkeys).unwrap();

        let mut dev = HotkeySettings::dev_defaults();
        assert!(give_new_keys_in(&mut dev, &with, true, nothing));
        assert_eq!(
            listening_keys(&dev),
            [Some("Ctrl+Alt+Shift+L"), delete("Ctrl+Alt+Shift+Backspace")]
        );
        validate_hotkeys(&dev).unwrap();

        // Polish: AltGr+L types its crossed l. And a key of the user's own.
        let polish = |key, shift: bool| key == b'L' && !shift;
        let mut hotkeys = HotkeySettings {
            discard_dictation: "Ctrl+Alt+Backspace".into(),
            ..keyed_hotkeys()
        };
        assert!(give_new_keys_in(&mut hotkeys, &with, false, polish));
        assert_eq!(listening_keys(&hotkeys), [Some(""), delete("")]);
        assert!(!give_new_keys_in(&mut hotkeys, &with, false, nothing));
        assert_eq!(hotkeys.discard_dictation, "Ctrl+Alt+Backspace");
    }

    /// The old app, which has no all-day listening: whatever the native one
    /// stored, it takes no key for it and lists none.
    #[test]
    fn an_app_without_all_day_listening_has_no_keys_for_it() {
        let host = recording_host();
        let runtime = HotkeyRuntime::default();
        let hotkeys = all_keyed_hotkeys();
        register_bindings(&host, &runtime, &hotkeys);
        for action in LISTENING {
            let key = plugin_shortcut(action.shortcut(&hotkeys));
            assert!(!host.is_shortcut_registered(key));
            assert_eq!(runtime.action_for(&key), None);
        }
        let listed = status_in(&host, &runtime, &hotkeys).bindings;
        assert_eq!(listed.len(), HOTKEY_ACTIONS.len() - LISTENING.len());
        assert!(!listed.iter().any(|row| row.action.is_for_listening()));
    }

    #[test]
    fn the_new_keys_go_only_where_nothing_uses_them() {
        let nothing = |_, _| false;
        let host = recording_host();
        let mut hotkeys = keyed_hotkeys();
        assert!(give_new_keys_in(&mut hotkeys, &host, false, nothing));
        assert_eq!(new_keys(&hotkeys), [Some("Ctrl+Alt+A"), Some("Ctrl+Alt+Q")]);
        assert!(
            !give_new_keys_in(&mut hotkeys, &host, false, nothing),
            "once"
        );

        let mut dev = HotkeySettings::dev_defaults();
        assert!(give_new_keys_in(&mut dev, &host, true, nothing));
        assert_eq!(
            new_keys(&dev),
            [Some("Ctrl+Alt+Shift+A"), Some("Ctrl+Alt+Shift+Q")]
        );
        validate_hotkeys(&dev).unwrap();

        // The user's own shortcut stays theirs, however it is written.
        let mut hotkeys = HotkeySettings {
            open_dashboard: "alt + control + q".into(),
            ..keyed_hotkeys()
        };
        assert!(give_new_keys_in(&mut hotkeys, &host, false, nothing));
        assert_eq!(new_keys(&hotkeys), [Some("Ctrl+Alt+A"), Some("")]);
        assert_eq!(hotkeys.open_dashboard, "alt + control + q");

        // German: AltGr+Q types "@".
        let german = |key, shift: bool| key == b'Q' && !shift;
        let mut hotkeys = keyed_hotkeys();
        assert!(give_new_keys_in(&mut hotkeys, &host, false, german));
        assert_eq!(new_keys(&hotkeys), [Some("Ctrl+Alt+A"), Some("")]);
        assert!(
            !give_new_keys_in(&mut hotkeys, &host, false, nothing),
            "decided"
        );

        // One the user took away, or chose, is left alone.
        let mut hotkeys = HotkeySettings {
            paste_last_audio: Some(String::new()),
            paste_last_note: Some("Ctrl+Alt+N".into()),
            ..keyed_hotkeys()
        };
        assert!(!give_new_keys_in(&mut hotkeys, &host, false, nothing));
        assert_eq!(new_keys(&hotkeys), [Some(""), Some("Ctrl+Alt+N")]);
    }

    /// Another program has the keys Scribe picked by itself: the page tells,
    /// and no notice does. A shortcut of the user's still sends one.
    #[test]
    fn a_taken_new_key_is_told_of_on_the_page_only() {
        let host = listening_host();
        host.fail(Failing::RegisterShortcut);
        let runtime = HotkeyRuntime::default();
        set_uses(&runtime, false, true);
        let hotkeys = all_keyed_hotkeys();
        let failures = register_bindings(&host, &runtime, &hotkeys).failures;
        runtime.store_registration_errors(&failures);
        let ours = |failure: &&HotkeyRegistrationFailure| failure.action.can_be_unset();

        let only: Vec<_> = failures.iter().filter(ours).cloned().collect();
        assert_eq!(only.len(), 4);
        emit_registration_failures(&host, &only);
        assert!(host.events().is_empty());
        let status = native_status(&runtime, &hotkeys, actions(true), |_| false);
        for failure in &only {
            assert!(binding(&status, failure.action).error.is_some());
        }

        emit_registration_failures(&host, &failures);
        let told = host.events();
        let [CoreEvent::HotkeyRegistrationFailed(told)] = &told[..] else {
            panic!("{told:?}");
        };
        assert_eq!(told.failures.len(), failures.len() - only.len());
        assert!(!told.failures.iter().any(|failure| ours(&failure)));
    }

    fn expect_plugin(shortcut: &str) -> HotKey {
        match parse_shortcut(shortcut).unwrap() {
            ParsedShortcut::Plugin(parsed) => parsed,
            other => panic!(
                "expected plugin shortcut for {:?}, got {:?}",
                shortcut, other
            ),
        }
    }

    fn expect_chord(shortcut: &str) -> ModifierChord {
        match parse_shortcut(shortcut).unwrap() {
            ParsedShortcut::ModifierChord(chord) => chord,
            other => panic!(
                "expected modifier chord for {:?}, got {:?}",
                shortcut, other
            ),
        }
    }

    #[test]
    fn normalizes_windows_modifier_for_global_hotkey_parser() {
        let shortcut = expect_plugin("Ctrl+Win+Space");

        assert_eq!(shortcut.to_string(), "control+super+Space");
    }

    #[test]
    fn parses_modifier_only_chords() {
        let chord = expect_chord("Ctrl+Shift");
        assert!(chord.ctrl && chord.shift && !chord.alt && !chord.win);
        assert_eq!(chord.label(), "Ctrl+Shift");

        let chord = expect_chord(" control + ALT ");
        assert!(chord.ctrl && chord.alt && !chord.shift && !chord.win);
        assert_eq!(chord.label(), "Ctrl+Alt");

        let chord = expect_chord("Shift+Meta");
        assert!(chord.shift && chord.win && !chord.ctrl && !chord.alt);
        assert_eq!(chord.label(), "Shift+Win");

        let chord = expect_chord("Win");
        assert!(chord.win && !chord.ctrl && !chord.shift && !chord.alt);
        assert_eq!(chord.label(), "Win");
    }

    #[test]
    fn modifier_chord_parsing_is_case_insensitive_and_order_insensitive() {
        assert_eq!(expect_chord("CTRL+SHIFT"), expect_chord("shift+ctrl"));
        assert_eq!(expect_chord("Super+Ctrl"), expect_chord("ctrl+win"));
    }

    #[test]
    fn rejects_empty_and_garbage_shortcuts() {
        assert!(parse_shortcut("").is_err());
        assert!(parse_shortcut("   ").is_err());
        assert!(parse_shortcut("+").is_err());
        assert!(parse_shortcut("Ctrl+").is_err());
        assert!(parse_shortcut("Ctrl+NotAKey").is_err());
        assert!(parse_shortcut("Bogus").is_err());
    }

    #[test]
    fn shortcuts_with_a_key_are_not_modifier_chords() {
        let shortcut = expect_plugin("Ctrl+Shift+T");

        assert_eq!(shortcut.to_string(), "shift+control+KeyT");
    }

    #[test]
    fn normalizes_tilde_aliases_to_backquote() {
        for alias in ["~", "`", "tilde", "Tilde", "Backquote", "BACKQUOTE"] {
            let shortcut = expect_plugin(alias);
            assert_eq!(shortcut.to_string(), "Backquote", "alias {:?}", alias);
        }

        let shortcut = expect_plugin("Ctrl+~");
        assert_eq!(shortcut.to_string(), "control+Backquote");
    }

    #[test]
    fn detects_duplicate_shortcuts() {
        let hotkeys = HotkeySettings {
            hold_to_talk: "Ctrl+Win+Space".to_string(),
            toggle_dictation: "Ctrl+Win+Space".to_string(),
            paste_last_transcript: "Ctrl+Alt+V".to_string(),
            open_dashboard: "Ctrl+Win+H".to_string(),
            ..Default::default()
        };

        assert!(validate_hotkeys(&hotkeys).is_err());
    }

    #[test]
    fn detects_duplicate_modifier_chords_across_spellings() {
        let hotkeys = HotkeySettings {
            hold_to_talk: "Ctrl+Shift".to_string(),
            toggle_dictation: "shift+control".to_string(),
            paste_last_transcript: "Ctrl+Alt+V".to_string(),
            open_dashboard: "Ctrl+Alt+D".to_string(),
            ..Default::default()
        };

        assert!(validate_hotkeys(&hotkeys).is_err());
    }

    #[test]
    fn modifier_chord_does_not_collide_with_plugin_shortcut() {
        let hotkeys = HotkeySettings {
            hold_to_talk: "Ctrl+Shift".to_string(),
            toggle_dictation: "Ctrl+Shift+T".to_string(),
            paste_last_transcript: "Ctrl+Alt+V".to_string(),
            open_dashboard: "Ctrl+Alt+D".to_string(),
            ..Default::default()
        };

        assert!(validate_hotkeys(&hotkeys).is_ok());
    }

    /// Windows and macOS never report a Wayland hotkey backend or a
    /// desktop-shortcut command, so the Hotkeys page never shows the Wayland
    /// guidance there.
    #[cfg(not(target_os = "linux"))]
    #[test]
    fn only_linux_reports_wayland_hotkeys() {
        assert_eq!(grab_backend(), "native");
        assert_eq!(control_command(), None);
    }

    #[test]
    fn default_hotkeys_validate() {
        let settings = AppSettings::default();

        assert!(validate_hotkeys(&settings.hotkeys).is_ok());
        #[cfg(windows)]
        assert!(matches!(
            parse_shortcut(&settings.hotkeys.hold_to_talk),
            Ok(ParsedShortcut::ModifierChord(_))
        ));
        assert!(matches!(
            parse_shortcut(&settings.hotkeys.toggle_dictation),
            Ok(ParsedShortcut::Plugin(_))
        ));
    }

    /// Linux registers global shortcuts as X11 key grabs and macOS as Carbon
    /// hot keys: a modifier-only chord can't be registered at all, and a key
    /// without modifiers steals that key from every other app. Every default
    /// (and Dev) bind must be a key with at least one modifier.
    #[cfg(not(windows))]
    #[test]
    fn default_hotkeys_register_and_leave_typing_alone() {
        for hotkeys in [HotkeySettings::default(), HotkeySettings::dev_defaults()] {
            assert!(validate_hotkeys(&hotkeys).is_ok());
            for action in HOTKEY_ACTIONS {
                if action.is_unset(&hotkeys) {
                    continue;
                }
                let bind = action.shortcut(&hotkeys);
                match parse_shortcut(bind) {
                    Ok(ParsedShortcut::Plugin(shortcut)) => {
                        assert!(!shortcut.mods.is_empty(), "{bind} has no modifier")
                    }
                    other => panic!("{bind} is not a key chord: {other:?}"),
                }
            }
        }
    }

    /// Ctrl+Win+Shift starts hold-to-talk on Ctrl+Win (and sends the voice),
    /// unless it is a shortcut of its own. No other chord starts with an
    /// extra key.
    #[test]
    fn only_hold_to_talk_starts_with_shift_too() {
        let chord = ModifierChord {
            ctrl: true,
            win: true,
            ..ModifierChord::default()
        };
        let shifted = ModifierChord {
            shift: true,
            ..chord
        };
        let hold = (chord, HotkeyAction::HoldToTalk);
        assert!(starts_with_shift_too(&[hold], hold));

        let other = (shifted, HotkeyAction::OpenDashboard);
        assert!(!starts_with_shift_too(&[hold, other], hold));
        let toggle = (chord, HotkeyAction::ToggleDictation);
        assert!(!starts_with_shift_too(&[toggle], toggle));
        // Shift is part of it already.
        let hold = (shifted, HotkeyAction::HoldToTalk);
        assert!(!starts_with_shift_too(&[hold], hold));
    }

    #[test]
    fn shift_means_voice_only_when_the_shortcut_has_none() {
        let runtime = HotkeyRuntime::default();
        assert!(shift_is_free(&runtime, true), "nothing registered");
        let hotkeys = HotkeySettings {
            hold_to_talk: "Ctrl+Alt+Space".into(),
            toggle_dictation: "Ctrl+Shift+D".into(),
            ..HotkeySettings::default()
        };
        *runtime.registered_set.lock().unwrap() = Some(hotkeys);
        assert!(shift_is_free(&runtime, true));
        assert!(!shift_is_free(&runtime, false));
    }

    #[test]
    fn the_toggle_key_gets_shift_added() {
        let Ok(ParsedShortcut::Plugin(plain)) = parse_shortcut("Backquote") else {
            panic!("a plain key is a shortcut");
        };
        let shifted = with_shift(plain);
        assert_eq!(shifted.key, plain.key);
        assert_eq!(shifted.mods, Modifiers::SHIFT);
        assert_ne!(shifted.id(), plain.id());
    }

    #[test]
    fn the_toggle_key_with_a_modifier_is_not_for_scribe() {
        for bits in 0..16 {
            let held = ModifierChord {
                ctrl: bits & 1 != 0,
                shift: bits & 2 != 0,
                alt: bits & 4 != 0,
                win: bits & 8 != 0,
            };
            let label = held.label();
            let alone = label.is_empty();
            assert_eq!(toggle_press_is_ours(held, false), alone, "{label}");
            // While Shift with it stops a recording as voice.
            let stops = alone || label == "Shift";
            assert_eq!(toggle_press_is_ours(held, true), stops, "{label}");
        }
    }

    /// Typing "~", or Ctrl with the default toggle key, never starts or stops
    /// a dictation, in whatever order the two are let go.
    #[test]
    fn a_press_counts_by_what_is_held_as_the_toggle_key_goes_down() {
        let none = ModifierChord::default();
        let shift = ModifierChord {
            shift: true,
            ..none
        };
        let ctrl = ModifierChord { ctrl: true, ..none };
        // What the watcher acts on, from what it finds at each look: whether
        // the key is down, and the modifiers that are.
        let edges = |shift_stops: bool, looks: &[(bool, ModifierChord)]| {
            let mut key = ToggleKey::default();
            let mut edges = Vec::new();
            for (down, held) in looks {
                edges.extend(key.look(*down, || toggle_press_is_ours(*held, shift_stops)));
                assert!(*down || !key.is_held());
            }
            edges
        };
        let pressed = [TriggerEdge::Press, TriggerEdge::Release];

        for shift_stops in [false, true] {
            let alone = [(true, none), (true, none), (false, none)];
            assert_eq!(edges(shift_stops, &alone), pressed);
            let shift_joins = [(true, none), (true, shift), (false, shift)];
            assert_eq!(edges(shift_stops, &shift_joins), pressed);
            let terminal = [(true, ctrl), (true, none), (false, none)];
            assert_eq!(edges(shift_stops, &terminal), []);
        }
        let tilde = [(false, shift), (true, shift), (true, none), (false, none)];
        assert_eq!(edges(false, &tilde), []);
        assert_eq!(edges(true, &tilde), pressed);
        // The next press is a new one.
        let tilde_then_alone = [&tilde[..], &[(true, none), (false, none)]].concat();
        assert_eq!(edges(false, &tilde_then_alone), pressed);
    }

    #[test]
    fn dev_hotkeys_validate_and_differ_from_production() {
        let dev = HotkeySettings::dev_defaults();
        // Each Dev bind must be individually registerable.
        assert!(validate_hotkeys(&dev).is_ok());
        #[cfg(windows)]
        assert!(matches!(
            parse_shortcut(&dev.hold_to_talk),
            Ok(ParsedShortcut::ModifierChord(_))
        ));
        // ...and differ from production on every action so the two flavors
        // never fight over the same global shortcut when both run.
        let prod = HotkeySettings::default();
        assert_ne!(prod.hold_to_talk, dev.hold_to_talk);
        assert_ne!(prod.toggle_dictation, dev.toggle_dictation);
        assert_ne!(prod.paste_last_transcript, dev.paste_last_transcript);
        assert_ne!(prod.open_dashboard, dev.open_dashboard);
        assert_ne!(prod.discard_dictation, dev.discard_dictation);
        assert_ne!(prod.transform_selection, dev.transform_selection);
    }

    // The hotkey edges, through a recorder standing in for the `Core`.

    /// Hold to talk sends its event before starting, and stops without one.
    #[test]
    fn hold_to_talk_announces_then_starts_and_stops_silently() {
        let target = Recorder::new();

        handle_press_edge(&target, HotkeyAction::HoldToTalk);
        assert_eq!(target.event_names(), ["hold_to_talk"]);
        assert_eq!(target.submitted(), [(Intent::StartHold, 1)]);

        handle_release_edge(&target, HotkeyAction::HoldToTalk);
        assert_eq!(target.event_names(), ["hold_to_talk"]);
        assert_eq!(
            target.submitted(),
            [(Intent::StartHold, 1), (Intent::Stop, 1)]
        );
        assert!(target.host.calls().is_empty());
    }

    /// A single-shot action fires on the edge its trigger selects, once.
    #[test]
    fn single_shot_actions_fire_on_their_trigger_edge_only() {
        let target = Recorder::new();
        target.runtime.store_triggers(HashMap::from([
            (HotkeyAction::PasteLastTranscript, TriggerEdge::Press),
            (HotkeyAction::DiscardDictation, TriggerEdge::Release),
        ]));

        handle_press_edge(&target, HotkeyAction::PasteLastTranscript);
        handle_release_edge(&target, HotkeyAction::PasteLastTranscript);
        assert_eq!(target.event_names(), ["paste_last_transcript"]);
        assert_eq!(target.submitted(), [(Intent::PasteLast, 1)]);

        handle_press_edge(&target, HotkeyAction::DiscardDictation);
        assert_eq!(target.event_names(), ["paste_last_transcript"]);
        handle_release_edge(&target, HotkeyAction::DiscardDictation);
        assert_eq!(
            target.event_names(),
            ["paste_last_transcript", "discard_dictation"]
        );
        assert_eq!(
            target.submitted(),
            [(Intent::PasteLast, 1), (Intent::Cancel, 2)]
        );
    }

    /// Each dictation action sends its `scribe:hotkey-action` event, then
    /// queues its intent. Hold to talk is not a single-shot action: as
    /// before, it still sends its event but queues nothing.
    #[test]
    fn each_action_sends_its_event_then_queues_its_intent() {
        let target = Recorder::new();
        let actions = [
            (HotkeyAction::ToggleDictation, Intent::Toggle),
            (HotkeyAction::PasteLastTranscript, Intent::PasteLast),
            (HotkeyAction::PasteLastAudio, Intent::PasteLastAudio),
            (HotkeyAction::PasteLastNote, Intent::PasteLastNote),
            (HotkeyAction::DiscardDictation, Intent::Cancel),
            (HotkeyAction::TransformSelection, Intent::ToggleTransform),
        ];
        for (action, _) in actions {
            run_action(&target, action);
        }

        let events = target.host.events();
        assert_eq!(events.len(), actions.len(), "one event per action");
        assert!(events
            .iter()
            .all(|event| event.name() == "scribe:hotkey-action"));
        for (index, (action, intent)) in actions.into_iter().enumerate() {
            assert_eq!(target.event_names()[index], action.event_name());
            assert_eq!(target.submitted()[index], (intent, index + 1));
        }
        assert_eq!(target.submitted().len(), actions.len());

        run_action(&target, HotkeyAction::HoldToTalk);
        assert_eq!(target.event_names().len(), actions.len() + 1);
        assert_eq!(target.event_names().last().unwrap(), "hold_to_talk");
        assert_eq!(target.submitted().len(), actions.len());
        assert!(target.host.calls().is_empty());
    }

    /// The two of all-day listening go past the dictation worker, so they work
    /// during a dictation, and past the counts on Stats. The one that deletes
    /// only opens the window's question.
    #[test]
    fn the_listening_keys_are_no_dictation_work() {
        let target = Recorder::new();
        run_action(&target, HotkeyAction::ToggleListening);
        assert!(target.host.calls().is_empty());
        run_action(&target, HotkeyAction::DeleteLastMinutes);
        let asks = HostCall::OpenDashboard(Some("timeline/delete-last-minutes".into()));
        assert_eq!(target.host.calls(), [asks]);
        assert_eq!(*target.listening_toggled.lock().unwrap(), 1);
        assert_eq!(
            target.event_names(),
            [
                "toggle_listening",
                "delete_last_minutes",
                // This host has no window.
                "audio://recording-error"
            ]
        );
        assert!(target.submitted().is_empty());
        assert!(target.counted.lock().unwrap().is_empty());
    }

    /// The toggle clears its pressed mark, so a key that sends no release
    /// still toggles on its next press.
    #[test]
    fn the_toggle_action_clears_its_pressed_mark() {
        let target = Recorder::new();
        assert!(target
            .runtime
            .mark_pressed_once(HotkeyAction::ToggleDictation));
        run_action(&target, HotkeyAction::ToggleDictation);
        assert!(target
            .runtime
            .mark_pressed_once(HotkeyAction::ToggleDictation));
    }

    /// Open Dashboard queues no dictation work; a dashboard the host can't
    /// show comes back as one `audio://recording-error`, after the action's
    /// event, whether the hotkey toggles or only opens.
    #[test]
    fn open_dashboard_reports_a_missing_window_as_a_recording_error() {
        for toggles in [true, false] {
            let mut target = Recorder::new();
            target.dashboard_toggles = toggles;

            run_action(&target, HotkeyAction::OpenDashboard);

            let events = target.host.events();
            assert_eq!(events.len(), 2);
            assert_eq!(events[0].name(), "scribe:hotkey-action");
            assert_eq!(events[0].payload(), serde_json::json!("open_dashboard"));
            assert_eq!(events[1].name(), "audio://recording-error");
            let missing = crate::host::no_main_window();
            assert_eq!(
                events[1].payload(),
                serde_json::to_value(crate::audio::RecordingErrorEvent {
                    code: missing.code,
                    message: missing.message,
                })
                .unwrap()
            );
            assert!(target.submitted().is_empty());
            // The setting picks the window call, made exactly once.
            let expected = if toggles {
                crate::host::HostCall::ToggleDashboard
            } else {
                crate::host::HostCall::OpenDashboard(None)
            };
            assert_eq!(target.host.calls(), std::slice::from_ref(&expected));
            // The window call comes between the action's event and the error.
            assert_eq!(
                target.host.sequence(),
                [
                    Recorded::Event("scribe:hotkey-action", events[0].payload()),
                    Recorded::Call(expected),
                    Recorded::Event("audio://recording-error", events[1].payload()),
                ]
            );
        }
    }

    /// Press-mode toggle key: its event, then the toggle.
    #[test]
    fn the_toggle_key_in_press_mode_announces_then_toggles() {
        let target = Recorder::new();
        on_toggle_key_press(&target);
        assert_eq!(target.event_names(), ["toggle_dictation"]);
        assert_eq!(target.submitted(), [(Intent::Toggle, 1)]);
    }

    /// Short taps of the toggle key while Windows tells of no key event at
    /// all: the key's registered hotkey wakes the resting watcher, which sees
    /// each tap once. The hotkey's own events toggle nothing.
    #[test]
    fn the_registered_toggle_key_wakes_the_resting_watcher_and_counts_as_no_press() {
        use crate::key_watch::{watch, KEYS, KEYS_IN_A_TEST};
        use std::{sync::atomic::AtomicUsize, thread, time::Duration};

        let _alone = lock_or_recover(&KEYS_IN_A_TEST);
        let test = crate::core::test_core::TestCore::new();
        // The default toggle key: its id is 0.
        let key = HotKey::new(None, Code::Backquote);
        assert_eq!(key.id(), 0);
        let runtime = test.core.hotkey_runtime();
        runtime.replace_bindings(HashMap::from([(key.id(), HotkeyAction::ToggleDictation)]));
        runtime.toggle_watched.store(true, Ordering::SeqCst);
        let event = |key: HotKey, state| {
            let id = key.id();
            handle_shortcut(&test.core, &key, GlobalHotKeyEvent { id, state });
        };

        let (stop, down) = (AtomicBool::new(false), AtomicBool::new(false));
        let presses = AtomicUsize::new(0);
        let mut seen = Vec::new();
        thread::scope(|scope| {
            scope.spawn(|| {
                let mut was_down = false;
                watch(
                    &KEYS,
                    || true,
                    Duration::from_millis(10),
                    &stop,
                    || {
                        let is_down = down.load(Ordering::SeqCst);
                        if is_down && !was_down {
                            presses.fetch_add(1, Ordering::SeqCst);
                        }
                        was_down = is_down;
                        is_down
                    },
                );
            });
            // With Shift it has no binding: `send_voice` registers that one.
            for tapped in [key, key, with_shift(key), with_shift(key)] {
                // Past the time the last tap kept it awake.
                thread::sleep(Duration::from_millis(730));
                down.store(true, Ordering::SeqCst);
                event(tapped, HotKeyState::Pressed);
                thread::sleep(Duration::from_millis(100));
                down.store(false, Ordering::SeqCst);
                event(tapped, HotKeyState::Released);
                seen.push(presses.load(Ordering::SeqCst));
            }
            stop.store(true, Ordering::SeqCst);
            KEYS.note();
        });

        assert_eq!(seen, [1, 2, 3, 4], "presses seen after each tap");
        assert!(test.ran.lock().unwrap().is_empty(), "nothing was toggled");
        let announced = test.host.events();
        assert!(
            !announced
                .iter()
                .any(|event| event.name() == "scribe:hotkey-action"),
            "{announced:?}"
        );
    }

    #[test]
    fn q_with_the_toggle_key_announces_then_toggles_a_note() {
        let target = Recorder::new();
        handle_hold_letter(&target, Letter::Note);
        assert_eq!(target.event_names(), ["note_dictation"]);
        assert_eq!(target.submitted(), [(Intent::ToggleNote, 1)]);
        assert!(target.host.calls().is_empty());
    }

    /// A was announced as the toggle key went down.
    #[test]
    fn a_with_the_toggle_key_toggles_a_dictation_that_goes_out_as_audio() {
        let target = Recorder::new();
        handle_hold_letter(&target, Letter::Voice);
        assert!(target.event_names().is_empty());
        assert_eq!(target.submitted(), [(Intent::ToggleVoice, 0)]);
        assert!(target.host.calls().is_empty());
    }

    // Registering through the host.

    fn plugin_shortcut(text: &str) -> HotKey {
        expect_plugin(text)
    }

    /// Every enabled binding with a key is registered with the host, in
    /// action order, and found again by its shortcut id; nothing is sent.
    #[test]
    fn bindings_are_registered_through_the_host_in_action_order() {
        let host = listening_host();
        let runtime = HotkeyRuntime::default();
        set_uses(&runtime, false, true);
        let hotkeys = all_keyed_hotkeys();

        let registration = register_bindings(&host, &runtime, &hotkeys);

        assert!(registration.failures.is_empty());
        assert!(registration.chord_bindings.is_empty());
        assert_eq!(registration.toggle_vk, None, "Ctrl+Alt+T has modifiers");
        let enabled = HOTKEY_ACTIONS
            .into_iter()
            .filter(|action| *action != HotkeyAction::TransformSelection)
            .collect::<Vec<_>>();
        assert_eq!(
            host.calls(),
            enabled
                .iter()
                .map(|action| HostCall::RegisterShortcut(plugin_shortcut(
                    action.shortcut(&hotkeys)
                )))
                .collect::<Vec<_>>()
        );
        for action in enabled {
            let shortcut = plugin_shortcut(action.shortcut(&hotkeys));
            assert_eq!(runtime.action_for(&shortcut), Some(action));
        }
        assert_eq!(
            runtime.trigger_for(HotkeyAction::ToggleDictation),
            hotkeys.toggle_dictation_trigger
        );
        assert!(host.events().is_empty());

        // With Local AI on, Transform Selection is registered last.
        set_uses(&runtime, true, true);
        let host = recording_host();
        register_bindings(&host, &runtime, &hotkeys);
        assert_eq!(
            host.calls().last(),
            Some(&HostCall::RegisterShortcut(plugin_shortcut(
                &hotkeys.transform_selection
            )))
        );
    }

    /// A host that refuses every shortcut: each binding fails with today's
    /// message (not the host's error text), the failures are kept for the
    /// Hotkeys page, and announcing them sends one event.
    #[test]
    fn a_refused_registration_fails_with_todays_message() {
        let host = recording_host();
        host.fail(Failing::RegisterShortcut);
        let runtime = HotkeyRuntime::default();
        let hotkeys = keyed_hotkeys();

        let registration = register_bindings(&host, &runtime, &hotkeys);

        let failed = registration
            .failures
            .iter()
            .map(|failure| failure.action)
            .collect::<Vec<_>>();
        assert_eq!(
            failed,
            [
                HotkeyAction::HoldToTalk,
                HotkeyAction::ToggleDictation,
                HotkeyAction::PasteLastTranscript,
                HotkeyAction::OpenDashboard,
                HotkeyAction::DiscardDictation,
            ]
        );
        for failure in &registration.failures {
            assert_eq!(failure.shortcut, failure.action.shortcut(&hotkeys));
            assert_eq!(
                failure.message,
                CommandError::hotkey_registration_failed(&failure.shortcut).message
            );
            let shortcut = plugin_shortcut(&failure.shortcut);
            assert_eq!(runtime.action_for(&shortcut), None);
        }
        assert!(host.events().is_empty(), "registering sends nothing");

        let status = status_in(&host, &runtime, &hotkeys);
        let toggle = binding(&status, HotkeyAction::ToggleDictation);
        assert!(!toggle.registered);
        assert_eq!(
            toggle.error,
            Some(CommandError::hotkey_registration_failed(&hotkeys.toggle_dictation).message)
        );

        emit_registration_failures(&host, &registration.failures);
        let events = host.events();
        assert_eq!(events.len(), 1);
        let sent = |action: &str, shortcut: &str| {
            serde_json::json!({
                "action": action,
                "shortcut": shortcut,
                "message": CommandError::hotkey_registration_failed(shortcut).message,
            })
        };
        assert_eq!(
            events[0].payload(),
            serde_json::json!({
                "failures": [
                    sent("holdToTalk", &hotkeys.hold_to_talk),
                    sent("toggleDictation", &hotkeys.toggle_dictation),
                    sent("pasteLastTranscript", &hotkeys.paste_last_transcript),
                    sent("openDashboard", &hotkeys.open_dashboard),
                    sent("discardDictation", &hotkeys.discard_dictation),
                ]
            })
        );
    }

    /// A shortcut another registration already holds fails alone; the other
    /// bindings stay registered.
    #[test]
    fn a_taken_shortcut_fails_alone() {
        let host = recording_host();
        let runtime = HotkeyRuntime::default();
        let hotkeys = keyed_hotkeys();
        let taken = plugin_shortcut(&hotkeys.paste_last_transcript);
        host.register_shortcut(taken).unwrap();

        let registration = register_bindings(&host, &runtime, &hotkeys);

        assert_eq!(registration.failures.len(), 1);
        assert_eq!(
            registration.failures[0].action,
            HotkeyAction::PasteLastTranscript
        );
        let status = status_in(&host, &runtime, &hotkeys);
        assert!(binding(&status, HotkeyAction::ToggleDictation).registered);
        assert!(binding(&status, HotkeyAction::HoldToTalk).registered);
    }

    /// A modifier-only chord never reaches the host: the Windows chord
    /// watcher takes it, and elsewhere it fails with the platform's reason.
    #[test]
    fn modifier_only_chords_never_reach_the_host() {
        let host = recording_host();
        let runtime = HotkeyRuntime::default();
        let hotkeys = HotkeySettings {
            hold_to_talk: "Ctrl+Shift".to_string(),
            ..keyed_hotkeys()
        };

        let registration = register_bindings(&host, &runtime, &hotkeys);

        let keyed = [
            HotkeyAction::ToggleDictation,
            HotkeyAction::PasteLastTranscript,
            HotkeyAction::OpenDashboard,
            HotkeyAction::DiscardDictation,
        ];
        assert_eq!(
            host.calls(),
            keyed
                .iter()
                .map(|action| HostCall::RegisterShortcut(plugin_shortcut(
                    action.shortcut(&hotkeys)
                )))
                .collect::<Vec<_>>()
        );
        if cfg!(windows) {
            assert!(registration.failures.is_empty());
            assert_eq!(
                registration.chord_bindings,
                [(expect_chord("Ctrl+Shift"), HotkeyAction::HoldToTalk)]
            );
        } else {
            assert!(registration.chord_bindings.is_empty());
            assert_eq!(registration.failures.len(), 1);
            assert_eq!(
                registration.failures[0].message,
                format!(
                    "Could not register Ctrl+Shift. {}",
                    modifier_only_unsupported()
                )
            );
        }
    }

    /// While the desktop's portal owns the hotkeys nothing is grabbed, the
    /// bindings are cleared, and the watchers get nothing to poll.
    #[test]
    fn a_portal_owned_set_grabs_nothing() {
        let host = recording_host();
        let runtime = HotkeyRuntime::default();
        let hotkeys = keyed_hotkeys();
        register_bindings(&host, &runtime, &hotkeys);
        runtime.portal_owns_hotkeys.store(true, Ordering::SeqCst);
        let host = recording_host();

        let registration = register_bindings(&host, &runtime, &hotkeys);

        assert!(host.calls().is_empty());
        assert!(registration.failures.is_empty());
        assert!(registration.chord_bindings.is_empty());
        assert_eq!(registration.toggle_vk, None);
        let toggle = plugin_shortcut(&hotkeys.toggle_dictation);
        assert_eq!(runtime.action_for(&toggle), None);
    }

    /// Replacing a set releases only what the host holds (it asks first,
    /// since the plugin may refuse an unheld shortcut), then registers the
    /// next set.
    #[test]
    fn replacing_releases_only_held_shortcuts_then_registers_the_next_set() {
        let host = recording_host();
        let runtime = HotkeyRuntime::default();
        let previous = keyed_hotkeys();
        let taken = plugin_shortcut(&previous.open_dashboard);
        host.register_shortcut(taken).unwrap();
        register_bindings(&host, &runtime, &previous);
        // Something else let go of Open Dashboard's keys meanwhile.
        host.unregister_shortcut(taken).unwrap();
        let next = HotkeySettings {
            toggle_dictation: "Ctrl+Alt+Y".to_string(),
            ..previous.clone()
        };
        let before = host.calls().len();

        unregister_hotkey_set(&host, &previous);
        let registration = register_bindings(&host, &runtime, &next);

        let calls = host.calls()[before..].to_vec();
        let released = [
            HotkeyAction::HoldToTalk,
            HotkeyAction::ToggleDictation,
            HotkeyAction::PasteLastTranscript,
            HotkeyAction::DiscardDictation,
        ];
        let registered = [
            HotkeyAction::HoldToTalk,
            HotkeyAction::ToggleDictation,
            HotkeyAction::PasteLastTranscript,
            HotkeyAction::OpenDashboard,
            HotkeyAction::DiscardDictation,
        ];
        let expected = released
            .iter()
            .map(|action| HostCall::UnregisterShortcut(plugin_shortcut(action.shortcut(&previous))))
            .chain(
                registered.iter().map(|action| {
                    HostCall::RegisterShortcut(plugin_shortcut(action.shortcut(&next)))
                }),
            )
            .collect::<Vec<_>>();
        assert_eq!(calls, expected);
        assert!(registration.failures.is_empty());
        assert_eq!(
            runtime.action_for(&plugin_shortcut("Ctrl+Alt+Y")),
            Some(HotkeyAction::ToggleDictation)
        );
        assert!(host.events().is_empty());
    }

    /// What a test's [`FakeWatchers`] was asked to configure, with how many
    /// host calls had been made by then.
    #[derive(Debug, PartialEq, Eq)]
    enum Configured {
        Chords(Vec<(ModifierChord, HotkeyAction)>, usize),
        Toggle(Option<i32>, TriggerEdge, usize),
    }

    /// Records what the watchers would watch, without starting a thread.
    struct FakeWatchers<'a> {
        host: &'a crate::host::RecordingHost,
        log: Mutex<Vec<Configured>>,
    }

    impl Watchers for FakeWatchers<'_> {
        fn configure_chords(&self, bindings: Vec<(ModifierChord, HotkeyAction)>) {
            let calls = self.host.calls().len();
            self.log
                .lock()
                .unwrap()
                .push(Configured::Chords(bindings, calls));
        }

        fn configure_toggle(&self, vk: Option<i32>, trigger: TriggerEdge) {
            let calls = self.host.calls().len();
            self.log
                .lock()
                .unwrap()
                .push(Configured::Toggle(vk, trigger, calls));
        }
    }

    /// A capture releases every key and stops both watchers, so a pressed
    /// hotkey reaches the page; resuming registers the same set again, once,
    /// from memory.
    /// Hold to talk held as a capture starts (or ends): the release would
    /// never arrive, so its recording is stopped then, once; a capture with
    /// nothing held stops nothing.
    #[test]
    fn a_capture_stops_a_held_hold_to_talk() {
        let target = Recorder::new();
        let watchers = FakeWatchers {
            host: &target.host,
            log: Mutex::new(Vec::new()),
        };
        register_hotkey_set_in(&target.host, &target.runtime, &watchers, &keyed_hotkeys());

        // Nothing held: no intent.
        capture_suspend_for(&target, &watchers);
        assert!(capture_resume_for(&target, &watchers).is_empty());
        assert!(target.submitted().is_empty());

        // Held as the capture starts.
        assert!(target.runtime.mark_pressed_once(HotkeyAction::HoldToTalk));
        handle_press_edge(&target, HotkeyAction::HoldToTalk);
        capture_suspend_for(&target, &watchers);
        assert_eq!(
            target
                .submitted()
                .into_iter()
                .map(|(intent, _)| intent)
                .collect::<Vec<_>>(),
            [Intent::StartHold, Intent::Stop]
        );
        // Its key let go later reaches nothing: no second stop.
        assert!(!target.runtime.mark_released_once(HotkeyAction::HoldToTalk));
        assert!(capture_resume_for(&target, &watchers).is_empty());
        assert_eq!(target.submitted().len(), 2);

        // Held as the capture ends (a press the page could not stop).
        capture_suspend_for(&target, &watchers);
        assert!(target.runtime.mark_pressed_once(HotkeyAction::HoldToTalk));
        capture_resume_for(&target, &watchers);
        assert_eq!(
            target.submitted().pop().map(|(intent, _)| intent),
            Some(Intent::Stop)
        );
        assert_eq!(target.submitted().len(), 3);
    }

    #[test]
    fn a_capture_releases_every_hotkey_and_resuming_registers_them_again() {
        let host = listening_host();
        let runtime = HotkeyRuntime::default();
        let watchers = FakeWatchers {
            host: &host,
            log: Mutex::new(Vec::new()),
        };
        let hotkeys = HotkeySettings {
            toggle_dictation: "Backquote".to_string(),
            toggle_dictation_trigger: TriggerEdge::Release,
            ..all_keyed_hotkeys()
        };
        register_hotkey_set_in(&host, &runtime, &watchers, &hotkeys);
        let keyed: Vec<HotKey> = HOTKEY_ACTIONS
            .into_iter()
            .filter(|action| why_off(&runtime, *action).is_none())
            .map(|action| plugin_shortcut(action.shortcut(&hotkeys)))
            .collect();
        assert!(keyed.iter().all(|key| host.is_shortcut_registered(*key)));
        assert!(!capture_suspended(&runtime));
        watchers.log.lock().unwrap().clear();

        suspend_in(&host, &runtime, &watchers);
        assert!(capture_suspended(&runtime));
        assert!(keyed.iter().all(|key| !host.is_shortcut_registered(*key)));
        assert_eq!(runtime.action_for(&plugin_shortcut("Backquote")), None);
        let calls = host.calls().len();
        assert_eq!(
            watchers.log.lock().unwrap().drain(..).collect::<Vec<_>>(),
            [
                Configured::Chords(Vec::new(), calls),
                Configured::Toggle(None, TriggerEdge::Release, calls),
            ]
        );
        // A second suspend changes nothing.
        suspend_in(&host, &runtime, &watchers);
        assert_eq!(host.calls().len(), calls);
        assert!(watchers.log.lock().unwrap().is_empty());

        let failures = resume_in(&host, &runtime, &watchers);
        assert!(failures.is_empty());
        assert!(!capture_suspended(&runtime));
        assert!(keyed.iter().all(|key| host.is_shortcut_registered(*key)));
        assert_eq!(
            runtime.action_for(&plugin_shortcut("Backquote")),
            Some(HotkeyAction::ToggleDictation)
        );
        // Resuming again does nothing: nothing is registered twice.
        let calls = host.calls().len();
        assert!(resume_in(&host, &runtime, &watchers).is_empty());
        assert_eq!(host.calls().len(), calls);
    }

    /// A registration of any set while the keys are released (a rebind
    /// during a capture) ends the capture's release.
    #[test]
    fn registering_a_set_ends_a_capture() {
        let host = recording_host();
        let runtime = HotkeyRuntime::default();
        let watchers = FakeWatchers {
            host: &host,
            log: Mutex::new(Vec::new()),
        };
        let hotkeys = keyed_hotkeys();
        register_hotkey_set_in(&host, &runtime, &watchers, &hotkeys);
        suspend_in(&host, &runtime, &watchers);
        let next = HotkeySettings {
            paste_last_transcript: "Ctrl+Alt+B".to_string(),
            ..hotkeys.clone()
        };
        register_hotkey_set_in(&host, &runtime, &watchers, &next);
        assert!(!capture_suspended(&runtime));
        assert!(host.is_shortcut_registered(plugin_shortcut("Ctrl+Alt+B")));
        let calls = host.calls().len();
        assert!(resume_in(&host, &runtime, &watchers).is_empty());
        assert_eq!(host.calls().len(), calls);
    }

    /// A test engine whose stored and registered hotkeys are
    /// [`keyed_hotkeys`]: every binding has a key and modifiers, so no key
    /// watcher starts on any system.
    fn keyed_engine() -> crate::core::test_core::TestCore {
        let test = crate::core::test_core::TestCore::new();
        {
            let db = test.core.backend().db().unwrap();
            let mut settings = db.get_settings().unwrap();
            settings.hotkeys = keyed_hotkeys();
            db.save_settings(&settings).unwrap();
        }
        register_hotkey_set(&test.core, &keyed_hotkeys());
        test
    }

    fn stored_hotkeys(test: &crate::core::test_core::TestCore) -> HotkeySettings {
        test.core
            .backend()
            .db()
            .unwrap()
            .get_settings()
            .unwrap()
            .hotkeys
    }

    /// A rebind on the real engine registers the new shortcut in place of
    /// the old one, saves it and says the settings changed.
    #[test]
    fn a_rebind_registers_saves_and_announces_the_new_shortcut() {
        let test = keyed_engine();
        let status = rebind(
            &test.core,
            HotkeyAction::PasteLastTranscript,
            "Ctrl+Alt+B".to_string(),
        )
        .unwrap();
        assert_eq!(stored_hotkeys(&test).paste_last_transcript, "Ctrl+Alt+B");
        assert!(test
            .host
            .is_shortcut_registered(plugin_shortcut("Ctrl+Alt+B")));
        assert!(!test
            .host
            .is_shortcut_registered(plugin_shortcut("Ctrl+Alt+V")));
        assert!(binding(&status, HotkeyAction::PasteLastTranscript).registered);
        assert!(test.host.events().iter().any(|event| matches!(
            event,
            CoreEvent::SettingsChanged(sent) if sent.hotkeys.paste_last_transcript == "Ctrl+Alt+B"
        )));
        // A duplicate is refused before anything is registered.
        let error = rebind(
            &test.core,
            HotkeyAction::OpenDashboard,
            "Ctrl+Alt+B".to_string(),
        )
        .unwrap_err();
        assert!(error.message.contains("is already assigned to"));
        assert_eq!(stored_hotkeys(&test).open_dashboard, "Ctrl+Alt+D");
        test.core.shutdown();
    }

    /// An empty shortcut takes the key away from the actions that may do
    /// without, for good; the others keep theirs.
    #[test]
    fn a_shortcut_can_be_taken_away_and_stays_away() {
        let test = keyed_engine();
        let key = plugin_shortcut("Ctrl+Alt+Q");
        rebind(&test.core, HotkeyAction::PasteLastNote, "Ctrl+Alt+Q".into()).unwrap();
        assert!(test.host.is_shortcut_registered(key));
        let status = rebind(&test.core, HotkeyAction::PasteLastNote, String::new()).unwrap();
        assert_eq!(binding(&status, HotkeyAction::PasteLastNote).error, None);
        assert!(!test.host.is_shortcut_registered(key));
        let mut stored = stored_hotkeys(&test);
        assert_eq!(stored.paste_last_note.as_deref(), Some(""));
        give_new_keys_in(&mut stored, &recording_host(), false, |_, _| false);
        assert_eq!(new_keys(&stored), [Some("Ctrl+Alt+A"), Some("")]);

        let error = rebind(&test.core, HotkeyAction::OpenDashboard, String::new()).unwrap_err();
        assert_eq!(error.code, "invalid_hotkey");
        assert_eq!(stored_hotkeys(&test).open_dashboard, "Ctrl+Alt+D");
        // The freed keys can go to another action, and back.
        let taken = "Ctrl+Alt+Q".to_string();
        rebind(&test.core, HotkeyAction::OpenDashboard, taken.clone()).unwrap();
        let error = rebind(&test.core, HotkeyAction::PasteLastNote, taken).unwrap_err();
        assert!(error.message.contains("is already assigned to"));
        test.core.shutdown();
    }

    /// A test engine with all-day listening, not set up, and its two keys.
    fn engine_with_listening() -> crate::core::test_core::TestCore {
        let test = crate::core::test_core::TestCore::new();
        test.host.listen_all_day();
        {
            let db = test.core.backend().db().unwrap();
            let mut settings = db.get_settings().unwrap();
            settings.hotkeys = all_keyed_hotkeys();
            db.save_settings(&settings).unwrap();
        }
        setup(&test.core, &all_keyed_hotkeys(), false).unwrap();
        test
    }

    fn set_listening_up(test: &crate::core::test_core::TestCore, is: bool) {
        let patch = serde_json::json!({ "listeningSetUp": is });
        settings_store::patch_settings_now(&test.core, patch.as_object().unwrap()).unwrap();
    }

    fn listening_rows(test: &crate::core::test_core::TestCore) -> [HotkeyBindingStatus; 2] {
        let status = saved_status(&test.core).unwrap();
        LISTENING.map(|action| binding(&status, action).clone())
    }

    /// Other apps have Ctrl+Alt+L and Ctrl+Alt+Backspace until all-day
    /// listening is set up. The moment it is Scribe has them, without a start
    /// of its own, and gives them back when it is no longer set up.
    #[test]
    fn the_listening_keys_are_taken_with_the_setup_and_given_back_after_it() {
        let test = engine_with_listening();
        let keys = ["Ctrl+Alt+L", "Ctrl+Alt+Backspace"].map(plugin_shortcut);
        let held = || keys.map(|key| test.host.is_shortcut_registered(key));
        let asked =
            |call: &HostCall| matches!(call, HostCall::RegisterShortcut(key) if keys.contains(key));
        assert_eq!(held(), [false, false]);
        assert!(!test.host.calls().iter().any(asked), "never even tried");
        for row in listening_rows(&test) {
            assert!(!row.registered && row.error.is_none(), "{row:?}");
            assert_eq!(row.disabled_reason.as_deref(), Some(LISTENING_NOT_SET_UP));
        }
        // A recording of another combination brings back only what was there.
        suspend_for_capture(&test.core);
        assert!(resume_after_capture(&test.core).is_empty());
        assert_eq!(held(), [false, false]);

        set_listening_up(&test, true);
        assert_eq!(held(), [true, true]);
        let runtime = test.core.hotkey_runtime();
        assert_eq!(
            keys.map(|key| runtime.action_for(&key)),
            LISTENING.map(Some)
        );
        for row in listening_rows(&test) {
            assert!(row.registered && row.disabled_reason.is_none(), "{row:?}");
        }

        set_listening_up(&test, false);
        assert_eq!(held(), [false, false]);
        assert_eq!(keys.map(|key| runtime.action_for(&key)), [None, None]);
        assert!(test
            .host
            .is_shortcut_registered(plugin_shortcut("Ctrl+Alt+D")));
        test.core.shutdown();

        // Set up already, the next start has them from the start.
        let test = engine_with_listening();
        set_listening_up(&test, true);
        setup(&test.core, &all_keyed_hotkeys(), false).unwrap();
        assert!(listening_rows(&test).iter().all(|row| row.registered));
        test.core.shutdown();
    }

    /// Before the setup a listening key can be changed and cleared as any
    /// other, even to keys another app has: nothing is registered yet that
    /// could be refused. As the setup ends, that shows on Hotkeys, without a
    /// notice, and the other keys work on.
    #[test]
    fn another_app_with_a_listening_key_shows_once_listening_is_set_up() {
        let test = engine_with_listening();
        test.host.take_shortcut(plugin_shortcut("Ctrl+Alt+K"));
        let chosen = "Ctrl+Alt+K".to_string();
        let status = rebind(&test.core, HotkeyAction::ToggleListening, chosen).unwrap();
        let row = binding(&status, HotkeyAction::ToggleListening);
        assert_eq!(row.shortcut, "Ctrl+Alt+K");
        assert_eq!(row.disabled_reason.as_deref(), Some(LISTENING_NOT_SET_UP));
        rebind(&test.core, HotkeyAction::DeleteLastMinutes, String::new()).unwrap();
        // Keys another action has are no choice before the setup either.
        let taken = "Ctrl+Alt+D".to_string();
        rebind(&test.core, HotkeyAction::DeleteLastMinutes, taken).unwrap_err();

        set_listening_up(&test, true);
        let [toggle, delete] = listening_rows(&test);
        let refused = CommandError::hotkey_registration_failed("Ctrl+Alt+K").message;
        assert!(!toggle.registered && toggle.disabled_reason.is_none());
        assert_eq!(toggle.error, Some(refused));
        assert!(
            !delete.registered && delete.error.is_none(),
            "it was cleared"
        );
        let told = |event: &CoreEvent| matches!(event, CoreEvent::HotkeyRegistrationFailed(_));
        assert!(!test.host.events().iter().any(told), "only Hotkeys says so");
        assert!(test
            .host
            .is_shortcut_registered(plugin_shortcut("Ctrl+Alt+D")));
        test.core.shutdown();
    }

    /// A setup that could not be saved has taken no key.
    #[test]
    fn a_setup_that_is_not_saved_gives_the_keys_back() {
        let test = engine_with_listening();
        test.core.backend().db().unwrap().fail_settings_saves();
        let patch = serde_json::json!({ "listeningSetUp": true });
        settings_store::patch_settings_now(&test.core, patch.as_object().unwrap()).unwrap_err();
        for key in ["Ctrl+Alt+L", "Ctrl+Alt+Backspace"] {
            assert!(
                !test.host.is_shortcut_registered(plugin_shortcut(key)),
                "{key}"
            );
        }
        assert!(test
            .host
            .is_shortcut_registered(plugin_shortcut("Ctrl+Alt+D")));
        test.core.shutdown();
    }

    /// A shortcut the system refuses (another app holds it): the working
    /// set is registered again, nothing is saved, and the refusal is the
    /// error.
    #[test]
    fn a_refused_rebind_keeps_the_working_set() {
        let test = keyed_engine();
        // Another app's shortcut.
        test.host
            .register_shortcut(plugin_shortcut("Ctrl+Alt+J"))
            .unwrap();
        let error = rebind(
            &test.core,
            HotkeyAction::OpenDashboard,
            "Ctrl+Alt+J".to_string(),
        )
        .unwrap_err();
        assert_eq!(error.code, "hotkey_registration_failed");
        assert_eq!(stored_hotkeys(&test).open_dashboard, "Ctrl+Alt+D");
        assert!(test
            .host
            .is_shortcut_registered(plugin_shortcut("Ctrl+Alt+D")));
        assert_eq!(
            test.core
                .hotkey_runtime()
                .action_for(&plugin_shortcut("Ctrl+Alt+D")),
            Some(HotkeyAction::OpenDashboard)
        );
        test.core.shutdown();
    }

    /// A trigger change is saved; Hold to talk has none.
    #[test]
    fn a_trigger_change_is_saved_and_hold_to_talk_has_none() {
        let test = keyed_engine();
        set_trigger(
            &test.core,
            HotkeyAction::PasteLastTranscript,
            TriggerEdge::Release,
        )
        .unwrap();
        assert_eq!(
            stored_hotkeys(&test).paste_last_transcript_trigger,
            TriggerEdge::Release
        );
        assert_eq!(
            test.core
                .hotkey_runtime()
                .trigger_for(HotkeyAction::PasteLastTranscript),
            TriggerEdge::Release
        );
        let error =
            set_trigger(&test.core, HotkeyAction::HoldToTalk, TriggerEdge::Release).unwrap_err();
        assert_eq!(error.code, "invalid_hotkey_trigger");
        test.core.shutdown();
    }

    /// Reset registers the flavor's defaults in place of the working set,
    /// stores them, marks the Dev seeding done and says the settings
    /// changed. A save that fails registers the working set again, stores
    /// nothing and announces nothing.
    #[test]
    fn a_reset_registers_and_stores_the_defaults_or_rolls_back() {
        // On Windows a reset gives the newer actions their keys too.
        let mut defaults = AppSettings::default().hotkeys;
        give_new_keys(&mut defaults, &listening_host(), false);

        // A refused save first: the working set comes back.
        let test = keyed_engine();
        test.host.listen_all_day();
        test.core.backend().db().unwrap().fail_settings_saves();
        let events = test.host.events().len();
        reset_to_defaults(&test.core).unwrap_err();
        for shortcut in ["Ctrl+Alt+T", "Ctrl+Alt+V", "Ctrl+Alt+D", "Ctrl+Alt+X"] {
            assert!(
                test.host.is_shortcut_registered(plugin_shortcut(shortcut)),
                "{shortcut} is registered again"
            );
        }
        assert!(!test
            .host
            .is_shortcut_registered(plugin_shortcut(&defaults.open_dashboard)));
        assert_eq!(
            test.core
                .hotkey_runtime()
                .action_for(&plugin_shortcut("Ctrl+Alt+D")),
            Some(HotkeyAction::OpenDashboard)
        );
        assert_eq!(stored_hotkeys(&test), keyed_hotkeys());
        assert!(!test.host.events()[events..]
            .iter()
            .any(|event| matches!(event, CoreEvent::SettingsChanged(_))));
        test.core.shutdown();

        // Then a reset that saves.
        let test = keyed_engine();
        test.host.listen_all_day();
        let status = reset_to_defaults(&test.core).unwrap();
        let stored = test.core.backend().db().unwrap().get_settings().unwrap();
        assert_eq!(stored.hotkeys, defaults);
        assert!(stored.dev_hotkeys_seeded);
        assert!(test.host.events().iter().any(|event| matches!(
            event,
            CoreEvent::SettingsChanged(sent) if sent.hotkeys == defaults
        )));
        // Every default with a key is registered, the working set's gone.
        for binding in &status.bindings {
            if binding.disabled_reason.is_some() {
                continue;
            }
            if let Ok(ParsedShortcut::Plugin(shortcut)) = parse_shortcut(&binding.shortcut) {
                assert!(binding.registered, "{:?}", binding.action);
                assert!(test.host.is_shortcut_registered(shortcut));
                assert_eq!(
                    test.core.hotkey_runtime().action_for(&shortcut),
                    Some(binding.action)
                );
            }
        }
        assert!(!test
            .host
            .is_shortcut_registered(plugin_shortcut("Ctrl+Alt+D")));
        // Stop the watchers the defaults' bare key and chord started (on
        // Windows) before the engine goes.
        register_hotkey_set(&test.core, &keyed_hotkeys());
        test.core.shutdown();
    }

    /// A refused rebind leaves the working set remembered: a capture then
    /// releases and brings back the working shortcut, not the refused one.
    #[test]
    fn a_refused_rebind_leaves_the_working_set_for_a_capture() {
        let test = keyed_engine();
        test.host
            .register_shortcut(plugin_shortcut("Ctrl+Alt+J"))
            .unwrap();
        suspend_for_capture(&test.core);
        rebind(
            &test.core,
            HotkeyAction::OpenDashboard,
            "Ctrl+Alt+J".to_string(),
        )
        .unwrap_err();
        // The rollback registered the working set, which ended the capture.
        assert!(!capture_suspended(test.core.hotkey_runtime()));
        suspend_for_capture(&test.core);
        assert!(!test
            .host
            .is_shortcut_registered(plugin_shortcut("Ctrl+Alt+D")));
        assert!(resume_after_capture(&test.core).is_empty());
        assert!(test
            .host
            .is_shortcut_registered(plugin_shortcut("Ctrl+Alt+D")));
        assert_eq!(
            test.core
                .hotkey_runtime()
                .action_for(&plugin_shortcut("Ctrl+Alt+D")),
            Some(HotkeyAction::OpenDashboard)
        );
        assert_eq!(
            test.core
                .hotkey_runtime()
                .action_for(&plugin_shortcut("Ctrl+Alt+J")),
            None
        );
        test.core.shutdown();
    }

    /// A trigger change whose save fails puts the registered edge back and
    /// stores nothing.
    #[test]
    fn a_trigger_change_that_cannot_be_saved_is_rolled_back() {
        let test = keyed_engine();
        test.core.backend().db().unwrap().fail_settings_saves();
        set_trigger(
            &test.core,
            HotkeyAction::PasteLastTranscript,
            TriggerEdge::Release,
        )
        .unwrap_err();
        assert_eq!(
            test.core
                .hotkey_runtime()
                .trigger_for(HotkeyAction::PasteLastTranscript),
            TriggerEdge::Press
        );
        assert_eq!(
            stored_hotkeys(&test).paste_last_transcript_trigger,
            TriggerEdge::Press
        );
        assert!(test
            .host
            .is_shortcut_registered(plugin_shortcut("Ctrl+Alt+V")));
        test.core.shutdown();
    }

    /// On the real engine: a capture releases the registered set, resuming
    /// registers it again without reading the database (here it was changed
    /// underneath), and a rebind during a capture ends it.
    #[test]
    fn a_capture_on_the_engine_resumes_from_memory() {
        let test = keyed_engine();
        let keyed: Vec<HotKey> = ["Ctrl+Alt+T", "Ctrl+Alt+V", "Ctrl+Alt+D"]
            .into_iter()
            .map(plugin_shortcut)
            .collect();
        suspend_for_capture(&test.core);
        assert!(capture_suspended(test.core.hotkey_runtime()));
        assert!(keyed
            .iter()
            .all(|key| !test.host.is_shortcut_registered(*key)));
        {
            let db = test.core.backend().db().unwrap();
            let mut settings = db.get_settings().unwrap();
            settings.hotkeys.open_dashboard = "Ctrl+Alt+Q".to_string();
            db.save_settings(&settings).unwrap();
        }
        assert!(resume_after_capture(&test.core).is_empty());
        assert!(!capture_suspended(test.core.hotkey_runtime()));
        assert!(keyed
            .iter()
            .all(|key| test.host.is_shortcut_registered(*key)));
        assert!(!test
            .host
            .is_shortcut_registered(plugin_shortcut("Ctrl+Alt+Q")));

        // A resume that cannot register a key says so.
        suspend_for_capture(&test.core);
        test.host
            .register_shortcut(plugin_shortcut("Ctrl+Alt+V"))
            .unwrap();
        let failures = resume_after_capture(&test.core);
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].action, HotkeyAction::PasteLastTranscript);
        assert!(test
            .host
            .events()
            .iter()
            .any(|event| event.name() == "scribe:hotkey-registration-failed"));
        test.core.shutdown();
    }

    /// A copy without global hotkeys (the native shell without
    /// `--hotkeys`): registering a set, as a settings save, a rebind or a
    /// reset does, configures no watcher (both are stopped) and reports no
    /// failure; a capture then has nothing to release.
    #[test]
    fn without_hotkeys_a_set_starts_no_watcher() {
        let host = recording_host();
        host.turn_hotkeys_off();
        let runtime = HotkeyRuntime::default();
        let watchers = FakeWatchers {
            host: &host,
            log: Mutex::new(Vec::new()),
        };
        let hotkeys = HotkeySettings {
            hold_to_talk: "Ctrl+Win".to_string(),
            toggle_dictation: "Backquote".to_string(),
            toggle_dictation_trigger: TriggerEdge::Release,
            ..keyed_hotkeys()
        };
        let failures = register_hotkey_set_in(&host, &runtime, &watchers, &hotkeys);
        assert!(failures.is_empty());
        assert!(host.calls().is_empty(), "no shortcut is even asked for");
        assert_eq!(
            watchers.log.lock().unwrap().drain(..).collect::<Vec<_>>(),
            [
                Configured::Chords(Vec::new(), 0),
                Configured::Toggle(None, TriggerEdge::Release, 0),
            ]
        );
        assert!(host.events().is_empty());
        suspend_in(&host, &runtime, &watchers);
        assert!(!capture_suspended(&runtime), "nothing to release");
        assert!(watchers.log.lock().unwrap().is_empty());
    }

    /// Registering a set registers every binding with a key first, then
    /// configures the chord watcher, then the toggle watcher, each once and
    /// with what the registration found (on Windows a modifier-only chord
    /// and a pollable toggle key; elsewhere neither can be watched).
    #[test]
    fn a_set_registers_its_bindings_then_the_chord_then_the_toggle_watcher() {
        let host = recording_host();
        let runtime = HotkeyRuntime::default();
        let watchers = FakeWatchers {
            host: &host,
            log: Mutex::new(Vec::new()),
        };
        let hotkeys = HotkeySettings {
            hold_to_talk: "Ctrl+Shift".to_string(),
            toggle_dictation: "F9".to_string(),
            toggle_dictation_trigger: TriggerEdge::Release,
            ..keyed_hotkeys()
        };

        let failures = register_hotkey_set_in(&host, &runtime, &watchers, &hotkeys);

        let keyed = [
            HotkeyAction::ToggleDictation,
            HotkeyAction::PasteLastTranscript,
            HotkeyAction::OpenDashboard,
            HotkeyAction::DiscardDictation,
        ];
        assert_eq!(
            host.calls(),
            keyed
                .iter()
                .map(|action| HostCall::RegisterShortcut(plugin_shortcut(
                    action.shortcut(&hotkeys)
                )))
                .collect::<Vec<_>>()
        );
        let registered = keyed.len();
        let (chords, toggle_vk, failed) = if cfg!(windows) {
            (
                vec![(expect_chord("Ctrl+Shift"), HotkeyAction::HoldToTalk)],
                Some(0x78),
                0,
            )
        } else {
            (Vec::new(), None, 1)
        };
        assert_eq!(failures.len(), failed);
        assert_eq!(
            watchers.log.into_inner().unwrap(),
            [
                Configured::Chords(chords, registered),
                Configured::Toggle(toggle_vk, TriggerEdge::Release, registered),
            ]
        );
        assert!(host.events().is_empty());
    }

    /// A release the host refuses is skipped; the others still happen.
    #[test]
    fn a_refused_release_does_not_stop_the_others() {
        let host = recording_host();
        let runtime = HotkeyRuntime::default();
        let hotkeys = keyed_hotkeys();
        register_bindings(&host, &runtime, &hotkeys);
        host.fail(Failing::UnregisterShortcut);
        let before = host.calls().len();

        unregister_hotkey_set(&host, &hotkeys);

        let released = host.calls()[before..]
            .iter()
            .filter(|call| matches!(call, HostCall::UnregisterShortcut(_)))
            .count();
        assert_eq!(released, 5, "every held shortcut was asked for");
    }

    // Q and A with the toggle key held. The rest is in `letter_keys`.

    fn letter_key(letter: Letter) -> HotKey {
        letter.key(Modifiers::empty())
    }

    /// The native app: Q and A choose, and it sends voice.
    fn native_engine() -> crate::core::test_core::TestCore {
        let test = crate::core::test_core::TestCore::new();
        test.host.turn_voice(true);
        test.host.turn_letters_on();
        test
    }

    /// Which of the two letters the app holds.
    fn grabbed(test: &crate::core::test_core::TestCore) -> [bool; 2] {
        Letter::ALL.map(|letter| test.host.is_shortcut_registered(letter_key(letter)))
    }

    fn wait_for(what: &str, right: impl Fn() -> bool) {
        let started = std::time::Instant::now();
        while !right() {
            let waited = started.elapsed();
            assert!(waited < std::time::Duration::from_secs(10), "{what}");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    /// The letter's key goes down, as the system tells of it.
    fn tap(core: &Core, letter: Letter) {
        let shortcut = letter_key(letter);
        for state in [HotKeyState::Pressed, HotKeyState::Released] {
            let id = shortcut.id();
            handle_shortcut(core, &shortcut, GlobalHotKeyEvent { id, state });
        }
    }

    /// Whole holds of the toggle key: whichever letter comes first counts,
    /// once, and the key's release then does nothing.
    #[test]
    fn the_first_letter_of_a_hold_counts() {
        use Letter::{Note, Voice};
        let toggled = "Start { request: None, allow_auto_stop: true }";
        for (taps, ran) in [
            (&[Note, Voice, Note] as &[Letter], "StartNote"),
            (&[Voice, Note, Voice], toggled),
            (&[], toggled),
        ] {
            let test = native_engine();
            let core = &test.core;
            on_toggle_key_down(core);
            wait_for("the letters", || grabbed(&test) == [true, true]);
            for letter in taps {
                tap(core, *letter);
            }
            on_toggle_key_up(core);
            wait_for("a start", || !test.ran.lock().unwrap().is_empty());
            wait_for("the letters let go", || grabbed(&test) == [false, false]);
            wait_for("the worker", || !core.dictation_worker().has_work());
            assert_eq!(*test.ran.lock().unwrap(), [ran], "{taps:?}");
            test.core.shutdown();
        }
    }

    /// The Tauri app, whose pill shows neither: while something records Q and
    /// A type, and Q with the toggle key held stops it as what it is.
    #[test]
    fn an_app_where_the_letters_dont_choose_has_only_the_toggle_keys_q() {
        for is_note in [false, true] {
            let test = crate::core::test_core::TestCore::new();
            let core = &test.core;
            *core.backend().send_voice().test_keys.lock().unwrap() = Some(Default::default());
            core.backend()
                .transition_app_state(crate::app_state::AppEvent::StartRecording)
                .unwrap();
            crate::send_voice::began(core, "one", is_note);
            crate::send_voice::watch(core, "one");
            assert!(test.host.calls().is_empty(), "nothing is taken");
            tap(core, Letter::Note);

            on_toggle_key_down(core);
            wait_for("Q", || grabbed(&test) == [true, false]);
            tap(core, Letter::Voice);
            tap(core, Letter::Note);
            on_toggle_key_up(core);
            wait_for("the stop", || *test.ran.lock().unwrap() == ["Stop"]);
            wait_for("Q let go", || grabbed(&test) == [false, false]);
            let a = letter_key(Letter::Voice);
            assert!(!test.host.calls().contains(&HostCall::RegisterShortcut(a)));
            assert_eq!(core.backend().send_voice().is_note("one"), None);
            assert!(!crate::send_voice::take(core, "one"));
            let events = test.host.events();
            let said: Vec<_> = events.iter().map(|event| event.payload()).collect();
            assert_eq!(said, ["toggle_dictation", "note_dictation"]);
            test.core.shutdown();
        }
    }

    /// Q and A come with exactly the modifiers Hold to talk keeps down.
    #[test]
    fn the_modifiers_of_hold_to_talk_are_those_of_its_shortcut() {
        let runtime = HotkeyRuntime::default();
        assert_eq!(runtime.hold_to_talk_modifiers(), Modifiers::empty());
        for (hold_to_talk, modifiers) in [
            ("Ctrl+Win", Modifiers::CONTROL | Modifiers::SUPER),
            ("Alt+Shift", Modifiers::ALT | Modifiers::SHIFT),
            ("Ctrl+Alt+Space", Modifiers::CONTROL | Modifiers::ALT),
            ("F8", Modifiers::empty()),
        ] {
            *runtime.registered_set.lock().unwrap() = Some(HotkeySettings {
                hold_to_talk: hold_to_talk.into(),
                ..Default::default()
            });
            assert_eq!(
                runtime.hold_to_talk_modifiers(),
                modifiers,
                "{hold_to_talk}"
            );
        }
    }
}
