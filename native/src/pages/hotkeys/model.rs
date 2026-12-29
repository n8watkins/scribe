//! What the Hotkeys page shows, decided as today's `HotkeysView`
//! (`app/src/views/Hotkeys.tsx`) decides it, with no toolkit in it: one row
//! per action with its name, a line under it (the hint, why it is off, or
//! why it failed), its Press and Release choice and its shortcut, which is
//! the button that records a new one; how a combination is recorded from
//! the keys pressed; and how each change is saved.
//!
//! Two rows more than today's, whose keys can't be changed: "Paste your
//! voice", which is always Shift ([`voice_line`]), and "Take a note"
//! ([`HotkeysModel::note_row`]). They are not among [`HotkeysModel::rows`],
//! whose places the page's callbacks name.

use std::collections::HashMap;

use scribe_core::{
    error::CommandError,
    hotkeys::{HotkeyAction, HotkeyBindingStatus, HotkeyStatus, NOTE_KEY},
    settings::{AppSettings, HotkeySettings, OutputMode, TriggerEdge},
};

/// The actions in today's order (`HOTKEY_LABELS`).
pub const ACTIONS: [HotkeyAction; 6] = [
    HotkeyAction::HoldToTalk,
    HotkeyAction::ToggleDictation,
    HotkeyAction::PasteLastTranscript,
    HotkeyAction::OpenDashboard,
    HotkeyAction::DiscardDictation,
    HotkeyAction::TransformSelection,
];

/// Each row's name (`HOTKEY_LABELS`, `app/src/lib/format.ts`).
pub fn label(action: HotkeyAction) -> &'static str {
    match action {
        HotkeyAction::HoldToTalk => "Hold to talk",
        HotkeyAction::ToggleDictation => "Toggle dictation",
        HotkeyAction::PasteLastTranscript => "Paste last transcript",
        HotkeyAction::OpenDashboard => "Open Scribe",
        HotkeyAction::DiscardDictation => "Discard recording",
        HotkeyAction::TransformSelection => "Transform selection",
        HotkeyAction::NoteDictation => "Take a note",
    }
}

/// The line under a row's name (`hotkeyActionHints`).
pub fn hint(action: HotkeyAction) -> &'static str {
    match action {
        HotkeyAction::HoldToTalk => "Hold to record, release to transcribe",
        HotkeyAction::ToggleDictation => "Toggle dictation on and off",
        HotkeyAction::PasteLastTranscript => "Paste your last dictation again",
        HotkeyAction::OpenDashboard => "Show this window",
        HotkeyAction::DiscardDictation => "Cancel the current recording without transcribing",
        HotkeyAction::TransformSelection => {
            "Tap, say how to rewrite the selected text, then tap again. Or type the instruction on the Local AI page."
        }
        HotkeyAction::NoteDictation => {
            "Starts a note, and saves it when pressed again. Or tap Alt while you dictate to save that as a note; tap again to undo."
        }
    }
}

/// Toggle's line explains the note chord where its edge is chosen
/// (`toggleHint`).
pub fn toggle_hint(trigger: Option<TriggerEdge>, active: bool, supported: bool) -> &'static str {
    if !supported {
        return if trigger == Some(TriggerEdge::Press) {
            "Acts on press"
        } else {
            "Acts on release"
        };
    }
    if trigger == Some(TriggerEdge::Press) {
        return "Acts on press. The hold-and-tap-Q note chord is off in this mode";
    }
    if active {
        "Acts on release. Hold it and tap Q to dictate a note"
    } else {
        "Acts on release"
    }
}

/// The row for Shift during a dictation (`scribe_core::send_voice`), which
/// Home's list has too.
pub const VOICE_LABEL: &str = "Paste your voice";
/// Its key. No setting changes it.
pub const VOICE_KEY: &str = "Shift";
/// The words under a key that no setting changes, while its row is hovered.
pub const VOICE_HINT: &str = "can't be changed";
/// What a screen reader says for the key.
pub const VOICE_KEY_NAME: &str = "Paste your voice: Shift. This key can't be changed.";

/// Whether a dictation is pasted at all (`send_voice::began`): with the text
/// only copied or saved, Shift chooses nothing.
fn pastes(settings: &AppSettings) -> bool {
    matches!(
        settings.output_mode,
        OutputMode::AutoPaste | OutputMode::CopyAndPaste
    )
}

/// Whether Shift during a dictation pastes the recording with `settings`: a
/// dictation is pasted, and its recording is kept (`NoVoice::NotKept`).
pub fn voice_pastes(settings: &AppSettings) -> bool {
    pastes(settings) && settings.save_audio_clips
}

/// The line under "Paste your voice": what Shift does, or what to turn on
/// first, named as its page names it.
pub fn voice_line(settings: &AppSettings) -> &'static str {
    if !pastes(settings) {
        "Off unless After dictation is Insert at cursor. Choose that in Dictation to paste your voice as a .wav file."
    } else if !settings.save_audio_clips {
        "Off while Save audio clips is off. Turn it on in Your data to paste your voice as a .wav file."
    } else if !settings.show_floating_pill {
        "Tap it while you talk and your recording is pasted as a .wav file, for AI chats that can listen. Tap again for text. Terminals always get text."
    } else {
        "Tap it while you talk. The pill turns green and your recording is pasted as a .wav file, for AI chats that can listen. Tap again for text. Terminals always get text."
    }
}

/// The row of the note key (`hotkeys::NOTE_KEY`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteRow {
    pub line: String,
    pub line_is_error: bool,
    /// Another program has the key.
    pub failed: bool,
    pub bind_text: String,
    /// What a screen reader says for the key.
    pub bind_name: String,
}

/// A binding that the status says is not registered, with no reason of its
/// own.
pub const NOT_REGISTERED: &str = "Not registered. Another app may already use this shortcut.";
/// The line a copy started without `--hotkeys` shows (the Developer page's
/// words).
pub const HOTKEYS_OFF: &str = "Started without --hotkeys: this copy takes no hotkeys.";
/// The note under the rows on Windows.
pub const HOLD_NOTE: &str = "Hold-to-talk release is tracked by a native key watcher, so modifier-only chords like Ctrl+Shift work for holding.";
/// What the button shows while it waits for the first key.
pub const PRESS_KEYS: &str = "Press keys...";

/// Today's `commandErrorMessage` for these commands: the friendly words for
/// a code it knows (only `hotkey_registration_failed` here), else the
/// message, else the code.
pub fn error_text(error: &CommandError) -> String {
    if error.code == "hotkey_registration_failed" {
        return "Could not register the hotkey. Another app may be using it; choose a different shortcut."
            .to_string();
    }
    if error.message.is_empty() {
        error.code.clone()
    } else {
        error.message.clone()
    }
}

/// A shortcut as the page shows it (`formatHotkey`): the parts spaced
/// around "+", the backquote named.
pub fn format_hotkey(value: &str) -> String {
    value
        .split('+')
        .map(|part| {
            if part == "Backquote" {
                "~ (tilde)"
            } else {
                part
            }
        })
        .collect::<Vec<_>>()
        .join(" + ")
}

/// A modifier key, in the order a shortcut names them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Modifier {
    Ctrl,
    Shift,
    Alt,
    Super,
}

impl Modifier {
    const ORDER: [Modifier; 4] = [
        Modifier::Ctrl,
        Modifier::Shift,
        Modifier::Alt,
        Modifier::Super,
    ];

    fn name(self) -> &'static str {
        match self {
            Modifier::Ctrl => "Ctrl",
            Modifier::Shift => "Shift",
            Modifier::Alt => "Alt",
            Modifier::Super => "Super",
        }
    }
}

/// A key as the window reports it, named the way the engine reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyName {
    Modifier(Modifier),
    Escape,
    /// A key with a name the engine knows (W3C code names: `A`, `1`,
    /// `F9`, `Space`, `Backquote`, `Enter`, `Tab`, `ArrowUp`, ...).
    Key(String),
    /// A key the page cannot name (a letter of another alphabet): ignored.
    Unknown,
}

/// The name of a key by its place, a W3C code name (`KeyA`, `Digit1`,
/// `Numpad1`, `Backquote`), as today's page names it (`captureKeyName`):
/// `KeyA` is `A`, `Digit1` is `1`, any other code is its own name. The
/// modifier keys and Escape by their place too. None for an empty code.
pub fn name_of_code(code: &str) -> Option<KeyName> {
    if code.is_empty() {
        return None;
    }
    let modifier = match code {
        "ControlLeft" | "ControlRight" => Some(Modifier::Ctrl),
        "ShiftLeft" | "ShiftRight" => Some(Modifier::Shift),
        "AltLeft" | "AltRight" => Some(Modifier::Alt),
        "SuperLeft" | "SuperRight" | "MetaLeft" | "MetaRight" | "Meta" | "Super" => {
            Some(Modifier::Super)
        }
        _ => None,
    };
    if let Some(m) = modifier {
        return Some(KeyName::Modifier(m));
    }
    if code == "Escape" {
        return Some(KeyName::Escape);
    }
    let name = match (code.strip_prefix("Key"), code.strip_prefix("Digit")) {
        (Some(letter), _)
            if letter.len() == 1 && letter.chars().all(|c| c.is_ascii_uppercase()) =>
        {
            letter.to_string()
        }
        (_, Some(digit)) if digit.len() == 1 && digit.chars().all(|c| c.is_ascii_digit()) => {
            digit.to_string()
        }
        _ => code.to_string(),
    };
    Some(KeyName::Key(name))
}

/// The name of a key the window reports as typed text, when the window
/// gave no place for it (a test's events): the US position of a letter,
/// digit or punctuation key, shifted or not. Named keys (F1, arrows) are
/// mapped by the caller, which knows the toolkit's codes.
pub fn name_of_text(text: &str) -> KeyName {
    let mut chars = text.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return KeyName::Unknown;
    };
    let name = match c {
        'a'..='z' | 'A'..='Z' => c.to_ascii_uppercase().to_string(),
        '0'..='9' => c.to_string(),
        ')' => "0".into(),
        '!' => "1".into(),
        '@' => "2".into(),
        '#' => "3".into(),
        '$' => "4".into(),
        '%' => "5".into(),
        '^' => "6".into(),
        '&' => "7".into(),
        '*' => "8".into(),
        '(' => "9".into(),
        ' ' => "Space".into(),
        '`' | '~' => "Backquote".into(),
        '-' | '_' => "Minus".into(),
        '=' | '+' => "Equal".into(),
        '[' | '{' => "BracketLeft".into(),
        ']' | '}' => "BracketRight".into(),
        '\\' | '|' => "Backslash".into(),
        ';' | ':' => "Semicolon".into(),
        '\'' | '"' => "Quote".into(),
        ',' | '<' => "Comma".into(),
        '.' | '>' => "Period".into(),
        '/' | '?' => "Slash".into(),
        _ => return KeyName::Unknown,
    };
    KeyName::Key(name)
}

/// One key event while a combination is recorded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Keystroke {
    pub key: KeyName,
    pub pressed: bool,
    pub repeat: bool,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub meta: bool,
}

/// What a keystroke did to the recording.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Recorded {
    /// Nothing changed.
    Nothing,
    /// The held modifiers changed (the button shows them).
    Held,
    /// Escape: the recording ends, nothing saved.
    Cancelled,
    /// A combination: the recording ends and `shortcut` is saved for
    /// `action`.
    Done(HotkeyAction, String),
}

/// A recording in progress (`captureAction`, `heldModifiersRef`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Capture {
    pub action: Option<HotkeyAction>,
    held: Vec<Modifier>,
}

impl Capture {
    fn held_text(&self) -> String {
        Modifier::ORDER
            .iter()
            .filter(|m| self.held.contains(m))
            .map(|m| m.name())
            .collect::<Vec<_>>()
            .join("+")
    }
}

/// One row as it is drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowView {
    pub action: HotkeyAction,
    pub label: &'static str,
    /// The line under the name.
    pub line: String,
    /// The line says why it failed (red, with the warning icon).
    pub line_is_error: bool,
    /// Not registered: the row and its button are tinted red.
    pub failed: bool,
    /// Press or Release, when the action has the choice.
    pub trigger: Option<TriggerEdge>,
    pub triggers_enabled: bool,
    /// What the button shows.
    pub bind_text: String,
    /// What a screen reader says for the button.
    pub bind_name: String,
    pub bind_enabled: bool,
    pub capturing: bool,
    /// The words under the button, shown while the row is hovered.
    pub bind_hint: &'static str,
}

#[derive(Clone, Debug, Default)]
pub struct HotkeysModel {
    /// The engine's last status (`status`).
    pub status: Option<HotkeyStatus>,
    /// The stored hotkeys, for rows before (or without) a status.
    pub stored: Option<HotkeySettings>,
    /// The line of "Paste your voice" ([`voice_line`]); no row until the
    /// settings are read.
    pub voice_line: Option<&'static str>,
    /// The status is being read (`statusLoading`); true until the first
    /// read ends.
    pub loading: bool,
    /// Why the status could not be read or the reset failed
    /// (`statusError`), with Refresh.
    pub status_error: Option<String>,
    /// A refused change, by row (`rowErrors`).
    pub row_errors: HashMap<HotkeyAction, String>,
    /// A change is being saved (`hotkeyBusy`).
    pub busy: bool,
    pub capture: Capture,
    /// This copy was started without `--hotkeys`: it registers none, so a
    /// row not registered is no failure.
    pub hotkeys_off: bool,
}

impl HotkeysModel {
    pub fn new() -> Self {
        Self {
            loading: true,
            ..Self::default()
        }
    }

    /// The line saying this copy takes no hotkeys (empty: none).
    pub fn off_note(&self) -> &'static str {
        if self.hotkeys_off { HOTKEYS_OFF } else { "" }
    }

    pub fn capturing(&self) -> Option<HotkeyAction> {
        self.capture.action
    }

    /// Shows "Loading hotkey registration status..." instead of the rows.
    pub fn pending(&self) -> bool {
        self.loading && self.status.is_none()
    }

    pub fn reset_enabled(&self) -> bool {
        !self.busy && self.capture.action.is_none()
    }

    pub fn refresh_enabled(&self) -> bool {
        !self.loading
    }

    /// Shows the hold-to-talk note under the rows.
    pub fn hold_note(&self) -> bool {
        self.status
            .as_ref()
            .is_some_and(|s| s.hold_release_verification_required)
    }

    /// The settings as they are stored now (the page opened, a change).
    pub fn set_settings(&mut self, settings: &AppSettings) {
        self.stored = Some(settings.hotkeys.clone());
        self.voice_line = Some(voice_line(settings));
    }

    /// A status read starts (the page opened, Refresh).
    pub fn begin_load(&mut self) {
        self.loading = true;
        self.status_error = None;
    }

    pub fn loaded(&mut self, answer: Result<HotkeyStatus, CommandError>) {
        self.loading = false;
        match answer {
            Ok(status) => self.status = Some(status),
            Err(error) => self.status_error = Some(error_text(&error)),
        }
    }

    /// The bindings shown: the status's, or the stored hotkeys before one.
    fn bindings(&self) -> Vec<HotkeyBindingStatus> {
        if let Some(status) = &self.status {
            return status.bindings.clone();
        }
        let Some(stored) = &self.stored else {
            return Vec::new();
        };
        ACTIONS
            .iter()
            .map(|action| HotkeyBindingStatus {
                action: *action,
                shortcut: action.shortcut(stored).to_string(),
                normalized_shortcut: None,
                trigger: action.trigger(stored),
                registered: false,
                error: None,
                disabled_reason: None,
                system_trigger: None,
            })
            .collect()
    }

    /// "Take a note": no row before the status is read, nor in an app without
    /// the key.
    pub fn note_row(&self) -> Option<NoteRow> {
        let key = self.status.as_ref()?.note_key.as_ref()?;
        let failed = !self.hotkeys_off && !key.registered && key.used_by.is_none();
        let shown = format_hotkey(NOTE_KEY);
        let name = label(HotkeyAction::NoteDictation);
        let line = match key.used_by {
            _ if failed => key.error.clone().unwrap_or_else(|| NOT_REGISTERED.into()),
            Some(action) => format!(
                "{shown} is your hotkey for {}. Tap Alt while you dictate to save that as a note; tap again to undo.",
                label(action)
            ),
            None => hint(HotkeyAction::NoteDictation).into(),
        };
        Some(NoteRow {
            line,
            line_is_error: failed,
            failed,
            bind_name: format!("{name}: {shown}. This key can't be changed."),
            bind_text: shown,
        })
    }

    pub fn rows(&self) -> Vec<RowView> {
        let note_active = self.status.as_ref().is_some_and(|s| s.note_chord_active);
        // Assume support until the status loads, so Windows never flickers.
        let note_supported = self.status.as_ref().is_none_or(|s| s.note_chord_supported);
        let capturing = self.capture.action;
        self.bindings()
            .into_iter()
            .map(|binding| {
                let action = binding.action;
                let label = label(action);
                let is_capturing = capturing == Some(action);
                let row_error = self
                    .row_errors
                    .get(&action)
                    .cloned()
                    .or(binding.error.clone());
                let failed = self.status.is_some()
                    && !self.hotkeys_off
                    && !binding.registered
                    && binding.disabled_reason.is_none();
                let (line, line_is_error) = if let Some(error) = row_error {
                    (error, true)
                } else if failed {
                    (NOT_REGISTERED.to_string(), true)
                } else if let Some(reason) = &binding.disabled_reason {
                    (reason.clone(), false)
                } else if action == HotkeyAction::ToggleDictation {
                    (
                        toggle_hint(binding.trigger, note_active, note_supported).to_string(),
                        false,
                    )
                } else {
                    (hint(action).to_string(), false)
                };
                let shown = format_hotkey(&binding.shortcut);
                let bind_text = if is_capturing {
                    let held = self.capture.held_text();
                    if held.is_empty() {
                        PRESS_KEYS.to_string()
                    } else {
                        format!("{} ...", format_hotkey(&held))
                    }
                } else {
                    shown.clone()
                };
                let bind_name = if is_capturing {
                    format!("Capturing new keys for {label}. Press Escape to cancel")
                } else {
                    format!("{label}: {shown}. Click to change.")
                };
                RowView {
                    action,
                    label,
                    line,
                    line_is_error,
                    failed,
                    trigger: binding.trigger,
                    triggers_enabled: !self.busy && capturing.is_none(),
                    bind_text,
                    bind_name,
                    bind_enabled: !(self.busy || (capturing.is_some() && !is_capturing)),
                    capturing: is_capturing,
                    bind_hint: if is_capturing {
                        "Esc to cancel"
                    } else {
                        "click to change"
                    },
                }
            })
            .collect()
    }

    /// The row's button was pressed: recording starts, unless a change is
    /// being saved or another row records (its button is disabled then).
    pub fn start_capture(&mut self, action: HotkeyAction) -> bool {
        if self.busy || self.capture.action.is_some() {
            return false;
        }
        self.row_errors.remove(&action);
        self.capture = Capture {
            action: Some(action),
            held: Vec::new(),
        };
        true
    }

    /// The recording ends without a change (the button again, Escape, the
    /// focus leaving it, the page or window closing). True if one was
    /// running.
    pub fn cancel_capture(&mut self) -> bool {
        let was = self.capture.action.is_some();
        self.capture = Capture::default();
        was
    }

    /// A key while recording (today's `onKeyDown` and `onKeyUp`).
    pub fn key(&mut self, stroke: &Keystroke) -> Recorded {
        let Some(action) = self.capture.action else {
            return Recorded::Nothing;
        };
        if stroke.pressed {
            match &stroke.key {
                KeyName::Escape => {
                    self.capture = Capture::default();
                    Recorded::Cancelled
                }
                KeyName::Modifier(m) => {
                    if !self.capture.held.contains(m) {
                        self.capture.held.push(*m);
                    }
                    Recorded::Held
                }
                // A held key repeats: only its first press counts, so the
                // Enter that started a recording cannot end it.
                KeyName::Key(_) if stroke.repeat => Recorded::Nothing,
                KeyName::Key(name) => {
                    let mut parts: Vec<&str> = Vec::new();
                    for (on, m) in [
                        (stroke.ctrl, Modifier::Ctrl),
                        (stroke.shift, Modifier::Shift),
                        (stroke.alt, Modifier::Alt),
                        (stroke.meta, Modifier::Super),
                    ] {
                        if on {
                            parts.push(m.name());
                        }
                    }
                    parts.push(name);
                    let shortcut = parts.join("+");
                    self.capture = Capture::default();
                    Recorded::Done(action, shortcut)
                }
                KeyName::Unknown => Recorded::Nothing,
            }
        } else if matches!(stroke.key, KeyName::Modifier(_)) && !self.capture.held.is_empty() {
            // Modifiers only: released without a key.
            let shortcut = self.capture.held_text();
            self.capture = Capture::default();
            Recorded::Done(action, shortcut)
        } else {
            Recorded::Nothing
        }
    }

    /// A change starts saving: every control waits, the row's old error
    /// goes.
    pub fn saving(&mut self, action: Option<HotkeyAction>) {
        self.busy = true;
        match action {
            Some(action) => {
                self.row_errors.remove(&action);
            }
            None => {
                // Reset clears every row's error and the status error.
                self.row_errors.clear();
                self.status_error = None;
            }
        }
    }

    /// A row's change was answered (`applyRebind`, `applyTrigger`): the new
    /// status, or the refusal on the row. A refusal is followed by a fresh
    /// status ([`Self::refreshed`]).
    pub fn saved(&mut self, action: HotkeyAction, answer: Result<HotkeyStatus, CommandError>) {
        match answer {
            Ok(status) => {
                self.status = Some(status);
                self.busy = false;
            }
            Err(error) => {
                self.row_errors.insert(action, error_text(&error));
            }
        }
    }

    /// The status read after a refusal; a failed read keeps the last one.
    pub fn refreshed(&mut self, status: Option<HotkeyStatus>) {
        if let Some(status) = status {
            self.status = Some(status);
        }
        self.busy = false;
    }

    /// An engine call broke off (a panic on the page's thread): nothing
    /// waits any more and no row records; the status is read again.
    pub fn job_failed(&mut self) {
        self.busy = false;
        self.capture = Capture::default();
    }

    /// Reset to defaults was answered.
    pub fn reset_done(&mut self, answer: Result<HotkeyStatus, CommandError>) {
        self.busy = false;
        match answer {
            Ok(status) => self.status = Some(status),
            Err(error) => self.status_error = Some(error_text(&error)),
        }
    }
}
