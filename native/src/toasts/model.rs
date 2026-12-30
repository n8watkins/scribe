//! Today's in-app notices (`app/src/App.tsx`), with no toolkit in it: which
//! engine event shows which notice and in what words, which of them the
//! "Notifications" setting turns off, the quiet spell after a lost
//! microphone, and the stack of at most two (`stackToasts` in
//! `app/src/lib/nothingHeard.ts`). Every notice's text is written here and
//! nowhere else in the shell.

use std::time::Duration;

use scribe_core::{
    audio::RecordingResultStatus, error::CommandError, events::CoreEvent, mic_check::MicOff,
    models::ModelStatus, output::OutputStatus,
};

/// At most this many notices show at once (`MAX_TOASTS`), so a later one
/// never pushes out an earlier one before it could be read.
pub const MAX_TOASTS: usize = 2;
/// How long an information or success notice stays (`TOAST_DURATION_MS`).
pub const DURATION: Duration = Duration::from_millis(5000);
/// How long an error stays (`TOAST_ERROR_DURATION_MS`).
pub const ERROR_DURATION: Duration = Duration::from_millis(9000);
/// How long "Undo" is offered: as long as the engine can still undo
/// (`UNDO` in `crates/scribe-ambient/src/core.rs`).
pub const UNDO_DURATION: Duration = Duration::from_millis(10_000);
/// After a lost microphone, how long the routine notices of the salvaged
/// dictation stay quiet (`DISCONNECT_NOTICE_SUPPRESS_MS`).
pub const QUIET_SPELL: Duration = Duration::from_millis(8000);

/// A notice's look (`ToastNotice["tone"]`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Info,
    Success,
    Error,
}

/// The one button a notice can carry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// "Nothing heard" kept the recording: transcribe it anyway.
    TranscribeAnyway,
    /// A page deleted something and can still take it back
    /// (`Toasts::offer_undo`).
    Undo,
}

impl Action {
    /// The button's words, which are also its accessible name.
    pub fn label(self) -> &'static str {
        match self {
            Action::TranscribeAnyway => "Transcribe anyway",
            Action::Undo => "Undo",
        }
    }
}

/// What a notice says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub message: String,
    pub tone: Tone,
    pub action: Option<Action>,
}

impl Notice {
    pub fn new(tone: Tone, message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            tone,
            action: None,
        }
    }

    /// How long it stays on its own; `None` for a kept recording's button,
    /// which stays until it is used or dismissed (five seconds is too short
    /// to reach it, by mouse or by keyboard). "Undo" goes when it can no
    /// longer be done.
    pub fn lifetime(&self) -> Option<Duration> {
        match (self.action, self.tone) {
            (Some(Action::TranscribeAnyway), _) => None,
            (Some(Action::Undo), _) => Some(UNDO_DURATION),
            (None, Tone::Error) => Some(ERROR_DURATION),
            (None, _) => Some(DURATION),
        }
    }
}

/// A notice on screen, known by its number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Toast {
    pub id: u64,
    pub notice: Notice,
}

/// The notices on screen, oldest first.
#[derive(Clone, Debug, Default)]
pub struct Stack {
    toasts: Vec<Toast>,
    last_id: u64,
}

impl Stack {
    pub fn toasts(&self) -> &[Toast] {
        &self.toasts
    }

    /// Adds `notice` on top and returns its number. A newer "Transcribe
    /// anyway" replaces the older one (it works on the latest recording, so
    /// two would do the same); two "Undo" stand for two deletes, so both
    /// stay. Past [`MAX_TOASTS`] the oldest plain notice goes first, so a
    /// notice with a button is never pushed out by plain ones.
    pub fn push(&mut self, notice: Notice) -> u64 {
        self.last_id += 1;
        let id = self.last_id;
        if notice.action == Some(Action::TranscribeAnyway) {
            self.toasts
                .retain(|existing| existing.notice.action != Some(Action::TranscribeAnyway));
        }
        self.toasts.push(Toast { id, notice });
        while self.toasts.len() > MAX_TOASTS {
            let plain = self
                .toasts
                .iter()
                .position(|existing| existing.notice.action.is_none())
                .unwrap_or(0);
            self.toasts.remove(plain);
        }
        id
    }

    /// Takes notice `id` away; false when it was already gone.
    pub fn dismiss(&mut self, id: u64) -> bool {
        let before = self.toasts.len();
        self.toasts.retain(|existing| existing.id != id);
        self.toasts.len() != before
    }

    pub fn get(&self, id: u64) -> Option<&Toast> {
        self.toasts.iter().find(|toast| toast.id == id)
    }
}

/// An engine event that may show a notice, taken out of the event on the
/// engine's thread so the interface thread gets only what it needs (the
/// microphone level, 25 times a second, never crosses).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Heard {
    /// `audio://recording-started`.
    RecordingStarted { microphone: String, fallback: bool },
    /// `audio://recording-stopped` with status `too_short`.
    TooShort { reason: Option<String> },
    /// `audio://recording-error`.
    RecordingError { code: String, message: String },
    /// `scribe:dictation-transcribed`.
    Transcribed,
    /// `model://download-progress` with status `downloaded` or `selected`.
    ModelDownloaded,
    /// `scribe:output-completed`.
    Output { skipped: bool, message: String },
    /// `scribe:dictation-save-failed`.
    SaveFailed { message: String },
    /// `scribe:dictation-empty`.
    NothingHeard { message: String, recoverable: bool },
    /// `scribe:microphone-off`; `quiets` for a microphone lost or silent,
    /// which ended the recording: a salvaged dictation may follow. Not for
    /// one that went silent in a recording that goes on.
    MicrophoneOff { message: String, quiets: bool },
    /// `scribe:output-failed`.
    OutputFailed { message: String },
    /// `scribe:selection-transformed`.
    SelectionTransformed,
    /// `scribe:selection-transform-failed`.
    SelectionTransformFailed { message: String },
    /// `scribe:hotkey-registration-failed`: each shortcut and why.
    HotkeysFailed { failures: Vec<(String, String)> },
    /// `scribe:settings-changed`: the two settings the notices read.
    Settings { notifications: bool, history: bool },
    /// `scribe:update-state` naming a version the engine announced.
    UpdateAnnounced { version: String, in_app: bool },
}

impl Heard {
    /// What `event` means to the notices, if anything.
    pub fn of(event: &CoreEvent) -> Option<Heard> {
        Some(match event {
            CoreEvent::RecordingStarted(info) => Heard::RecordingStarted {
                microphone: info.microphone_name.clone(),
                fallback: info.microphone_fallback,
            },
            CoreEvent::RecordingStopped(result)
                if result.status == RecordingResultStatus::TooShort =>
            {
                Heard::TooShort {
                    reason: result.reason.clone(),
                }
            }
            CoreEvent::RecordingError(error) => Heard::RecordingError {
                code: error.code.clone(),
                message: error.message.clone(),
            },
            CoreEvent::DictationTranscribed(_) => Heard::Transcribed,
            CoreEvent::ModelDownloadProgress(progress)
                if matches!(
                    progress.status,
                    ModelStatus::Downloaded | ModelStatus::Selected
                ) =>
            {
                Heard::ModelDownloaded
            }
            CoreEvent::OutputCompleted(result) => Heard::Output {
                skipped: result.status == OutputStatus::PasteSkipped,
                message: result.message.clone(),
            },
            CoreEvent::DictationSaveFailed(payload) => Heard::SaveFailed {
                message: payload.message.clone(),
            },
            CoreEvent::DictationEmpty(payload) => Heard::NothingHeard {
                message: payload.message.clone(),
                recoverable: payload.recoverable,
            },
            CoreEvent::MicrophoneOff(payload) => Heard::MicrophoneOff {
                message: payload.message.clone(),
                quiets: matches!(payload.reason, MicOff::Lost | MicOff::Silent),
            },
            CoreEvent::OutputFailed(payload) => Heard::OutputFailed {
                message: payload.message.clone(),
            },
            CoreEvent::SelectionTransformed(_) => Heard::SelectionTransformed,
            CoreEvent::SelectionTransformFailed(message) => Heard::SelectionTransformFailed {
                message: message.clone(),
            },
            CoreEvent::HotkeyRegistrationFailed(payload) => Heard::HotkeysFailed {
                failures: payload
                    .failures
                    .iter()
                    .map(|failure| (failure.shortcut.clone(), failure.message.clone()))
                    .collect(),
            },
            CoreEvent::SettingsChanged(settings) => Heard::Settings {
                notifications: settings.notifications_enabled,
                history: settings.history_enabled,
            },
            CoreEvent::UpdateState(snapshot) => {
                let available = snapshot.available.as_ref()?;
                if !available.announced {
                    return None;
                }
                Heard::UpdateAnnounced {
                    version: available.version.clone(),
                    in_app: snapshot.install_in_app,
                }
            }
            _ => return None,
        })
    }
}

/// What the notices remember between events: the two settings, the quiet
/// spell, the microphone fallback already told, and the update version
/// already told.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Gates {
    /// "Notifications" (`notificationsEnabled`): off until the settings are
    /// read, as today's window starts.
    pub notifications: bool,
    /// History is on (`historyEnabled`), for where "Transcribe anyway" says
    /// the text went; on until the settings are read, as today.
    pub history: bool,
    /// The quiet spell after a lost microphone is running.
    pub quiet: bool,
    /// "Your chosen microphone isn't connected" was told for this
    /// unplugging.
    pub fallback_told: bool,
    /// The version the "is available" notice was shown for.
    pub update_told: Option<String>,
}

/// What an event does to the notices.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub notice: Option<Notice>,
    /// The quiet spell starts (again) now.
    pub quiet: bool,
}

impl Gates {
    pub fn new() -> Self {
        Self {
            history: true,
            ..Self::default()
        }
    }

    /// Takes in the stored settings.
    pub fn set_settings(&mut self, notifications: bool, history: bool) {
        self.notifications = notifications;
        self.history = history;
    }

    /// `showNotice`: only with "Notifications" on.
    fn optional(&self, tone: Tone, message: impl Into<String>) -> Option<Notice> {
        self.notifications.then(|| Notice::new(tone, message))
    }

    /// The same, and not during the quiet spell (the routine notices of a
    /// salvaged dictation).
    fn routine(&self, tone: Tone, message: impl Into<String>) -> Option<Notice> {
        if self.quiet {
            None
        } else {
            self.optional(tone, message)
        }
    }

    /// What `heard` shows, as today's listeners decide (App.tsx).
    pub fn take(&mut self, heard: Heard) -> Outcome {
        let mut quiet = false;
        let notice = match heard {
            Heard::RecordingStarted {
                microphone,
                fallback,
            } => {
                // A fresh recording ends any earlier disconnect's spell.
                self.quiet = false;
                if fallback {
                    if self.fallback_told {
                        None
                    } else {
                        self.fallback_told = true;
                        Some(Notice::new(
                            Tone::Info,
                            format!(
                                "Your chosen microphone isn't connected, so Scribe is using {microphone}."
                            ),
                        ))
                    }
                } else {
                    self.fallback_told = false;
                    self.optional(Tone::Info, format!("Recording with {microphone}."))
                }
            }
            Heard::TooShort { reason } => self.optional(
                Tone::Error,
                reason.unwrap_or_else(|| {
                    "Recording was too short. Hold the hotkey longer and try again.".into()
                }),
            ),
            Heard::RecordingError { code, message } => {
                quiet = code == "microphone_unavailable";
                // A dictation refused for want of its speech model is always
                // told, as one refused for its microphone: nothing was
                // recorded.
                let refused = matches!(
                    code.as_str(),
                    "speech_model_needed" | "speech_model_downloading" | "whisper_model_missing"
                );
                if refused {
                    Some(Notice::new(Tone::Error, message))
                } else {
                    self.optional(Tone::Error, message)
                }
            }
            Heard::Transcribed => self.routine(Tone::Success, "Transcript ready."),
            Heard::ModelDownloaded => self.optional(Tone::Success, "Model downloaded."),
            // A paste that did not happen is always told: the text did not
            // land where the user expected.
            Heard::Output {
                skipped: true,
                message,
            } => Some(Notice::new(Tone::Info, message)),
            Heard::Output {
                skipped: false,
                message,
            } => self.routine(Tone::Success, message),
            Heard::SaveFailed { message } => Some(Notice::new(Tone::Error, message)),
            // The kept recording is always offered, past the setting and the
            // quiet spell: the button is the only way (besides History) to
            // get those words back.
            Heard::NothingHeard {
                message,
                recoverable: true,
            } => Some(Notice {
                message,
                tone: Tone::Info,
                action: Some(Action::TranscribeAnyway),
            }),
            Heard::NothingHeard {
                message,
                recoverable: false,
            } => self.routine(Tone::Info, message),
            Heard::MicrophoneOff { message, quiets } => {
                quiet = quiets;
                Some(Notice::new(Tone::Error, message))
            }
            Heard::OutputFailed { message } => self.optional(Tone::Error, message),
            // Asked for by hotkey: always told.
            Heard::SelectionTransformed => {
                Some(Notice::new(Tone::Success, "Selection transformed."))
            }
            Heard::SelectionTransformFailed { message } => Some(Notice::new(
                Tone::Error,
                if message.is_empty() {
                    "Couldn't transform the selection.".to_string()
                } else {
                    message
                },
            )),
            Heard::HotkeysFailed { failures } => {
                Some(Notice::new(Tone::Error, hotkeys_failed_message(&failures)))
            }
            Heard::Settings {
                notifications,
                history,
            } => {
                self.set_settings(notifications, history);
                None
            }
            // Once per version, whatever the setting.
            Heard::UpdateAnnounced { version, in_app } => {
                if self.update_told.as_deref() == Some(version.as_str()) {
                    None
                } else {
                    let message = update_message(&version, in_app);
                    self.update_told = Some(version);
                    Some(Notice::new(Tone::Info, message))
                }
            }
        };
        if quiet {
            self.quiet = true;
        }
        Outcome { notice, quiet }
    }
}

/// "Scribe X is available. Open General to install it." (or download it,
/// where this copy cannot install itself).
pub fn update_message(version: &str, in_app: bool) -> String {
    let verb = if in_app { "install" } else { "download" };
    format!("Scribe {version} is available. Open General to {verb} it.")
}

/// A shortcut as Settings shows it (`formatHotkey` in
/// `app/src/lib/format.ts`): `Ctrl+Backquote` is "Ctrl + ~ (tilde)".
pub fn format_hotkey(shortcut: &str) -> String {
    shortcut
        .split('+')
        .map(|part| match part {
            "Backquote" => "~ (tilde)",
            other => other,
        })
        .collect::<Vec<_>>()
        .join(" + ")
}

fn hotkeys_failed_message(failures: &[(String, String)]) -> String {
    let details = failures
        .iter()
        .map(|(shortcut, message)| format!("{}: {message}", format_hotkey(shortcut)))
        .collect::<Vec<_>>()
        .join("; ");
    format!("Hotkey(s) failed to register: {details}")
}

/// What "Transcribe anyway" found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Transcribed {
    /// The words, and whether they were a note.
    Text { text: String, note: bool },
    /// Still nothing heard.
    Nothing,
}

/// The notice after "Transcribe anyway" (`transcribedAnywayMessage`): where
/// the text went, said the way a dictation's text is kept.
pub fn transcribed_notice(result: Result<Transcribed, CommandError>, history: bool) -> Notice {
    match result {
        Ok(Transcribed::Text { text, note: true }) => Notice::new(
            Tone::Success,
            format!("Saved to Notes: \u{201c}{text}\u{201d}"),
        ),
        Ok(Transcribed::Text { text, .. }) if history => Notice::new(
            Tone::Success,
            format!("Saved to History: \u{201c}{text}\u{201d}"),
        ),
        Ok(Transcribed::Text { text, .. }) => Notice::new(
            Tone::Success,
            format!(
                "History is off, so it is not saved there. Paste last has it: \u{201c}{text}\u{201d}"
            ),
        ),
        Ok(Transcribed::Nothing) => {
            Notice::new(Tone::Info, "Still nothing heard in that recording.")
        }
        Err(error) => Notice::new(Tone::Error, error_text(&error)),
    }
}

/// Today's `commandErrorMessage` for what "Transcribe anyway" can refuse
/// with: the friendly words for a dictation's codes (`backend.ts`, the
/// Windows wording), else the engine's message, else its code.
pub fn error_text(error: &CommandError) -> String {
    let friendly = match error.code.as_str() {
        "recording_failed" => {
            Some("Recording failed. Check the selected microphone, then try again.")
        }
        "recording_not_transcribable" => Some(
            "This recording cannot be transcribed. Record again and let the capture finish normally.",
        ),
        "audio_too_short" => {
            Some("The recording was too short. Hold the hotkey a little longer and try again.")
        }
        "whisper_model_missing" => Some(
            "The speech model you chose is missing. Download it again, or choose another model, on the Models & language page.",
        ),
        "missing_whisper_executable" => Some(
            "The bundled whisper.cpp executable is missing. Install a build that includes resources/bin/windows/whisper-cli.exe.",
        ),
        "whisper_transcription_failed" => {
            Some("Whisper transcription failed. Try again or choose another model.")
        }
        "empty_transcript" => Some(
            "Whisper returned an empty transcript. The previous Last Transcript Buffer was preserved.",
        ),
        _ => None,
    };
    match friendly {
        Some(text) => text.to_string(),
        None if !error.message.is_empty() => error.message.clone(),
        None => error.code.clone(),
    }
}
