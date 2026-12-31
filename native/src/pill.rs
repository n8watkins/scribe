//! What the floating pill shows, decided from the engine's events and the
//! stored settings exactly as `app/src/PillApp.tsx` decides it: plain data
//! with no toolkit and no window in it, so every rule is tested headless.
//! `pill_window` draws it and moves the window.
//!
//! The React component's state maps to [`PillModel`]'s fields one to one
//! (`appState`, `settings`, `partial`, `confirmation`, `copied`,
//! `noteSession`), and its render and show-hide effect to [`PillModel::view`].
#![forbid(unsafe_code)]

use std::time::Duration;

use scribe_core::{
    app_state::{AppStateSnapshot, AppStatus},
    events::CoreEvent,
    letter_keys::Works,
    output::{OutputAction, OutputStatus},
    send_voice::VoiceSendEvent,
    settings::{AppSettings, PillDisplayMode},
};

/// `READY_HIDE_DELAY_MS`: "Done" hides itself after this long.
pub const READY_HIDE_DELAY: Duration = Duration::from_millis(2000);
/// The same for why text was pasted in place of the last audio: a sentence to
/// read, with nothing to press.
pub const TYPED_HIDE_DELAY: Duration = Duration::from_millis(4000);
/// `CONFIRM_HIDE_DELAY_MS`: the "Transcribed" confirmation lingers this long.
pub const CONFIRM_HIDE_DELAY: Duration = Duration::from_millis(8000);
/// "Sent your audio" is short news: the file is there to see in the app.
pub const SENT_HIDE_DELAY: Duration = Duration::from_millis(2000);
/// `COPIED_RESET_MS`: "Copied" turns back into "Copy" after this long.
pub const COPIED_RESET: Duration = Duration::from_millis(1500);
/// `MOVE_PERSIST_DEBOUNCE_MS`: a dragged position is saved after this long.
pub const MOVE_PERSIST_DEBOUNCE: Duration = Duration::from_millis(600);
/// `DRAG_THRESHOLD_PX`, in logical pixels: a press that moves less is a click.
pub const DRAG_THRESHOLD_PX: f32 = 4.0;
/// `TEXT_MAX_HEIGHT`: the text layout grows with the transcript up to this.
pub const TEXT_MAX_HEIGHT: f32 = 150.0;
/// `.pill-text`'s line height (12 px times 1.45), which `ui/pill.slint`
/// gives every line of the live text and the transcript in any font.
pub const TEXT_LINE_HEIGHT: f32 = 12.0 * 1.45;

/// The height the browser measures for the pill's text (`offsetHeight`),
/// from the height Slint gives it: Slint rounds `n` lines of
/// [`TEXT_LINE_HEIGHT`] up to a whole pixel, the browser to the nearest one.
/// One line is then 17 px, as in the Tauri pill, not 18.
pub fn browser_text_height(slint_height: f32) -> f32 {
    let lines = (slint_height / TEXT_LINE_HEIGHT).round();
    (lines * TEXT_LINE_HEIGHT).round()
}

/// The pill's three window layouts (`PillLayout`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    Dot,
    Bar,
    /// The bar with room for what became of a voice.
    Wide,
    Text,
}

impl Layout {
    /// `LAYOUT_SIZES`, in logical pixels.
    pub fn size(self) -> (f32, f32) {
        match self {
            Layout::Dot => (58.0, 56.0),
            Layout::Bar => (158.0, 56.0),
            Layout::Wide => (320.0, 56.0),
            Layout::Text => (320.0, 80.0),
        }
    }
}

/// `pillTone()`: the status class on `.pill-shell`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Idle,
    Recording,
    Pending,
    Ready,
    Error,
}

/// The settings the pill reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PillSettings {
    pub show: bool,
    pub mode: PillDisplayMode,
    pub color_normal: String,
    pub color_note: String,
    pub color_background: String,
    /// The saved position, in physical pixels.
    pub saved: Option<(i32, i32)>,
}

impl From<&AppSettings> for PillSettings {
    fn from(settings: &AppSettings) -> Self {
        Self {
            show: settings.show_floating_pill,
            mode: settings.pill_display_mode.clone(),
            color_normal: settings.pill_color_normal.clone(),
            color_note: settings.pill_color_note.clone(),
            color_background: settings.pill_color_background.clone(),
            saved: settings.pill_x.zip(settings.pill_y),
        }
    }
}

/// The transcript the confirmation shows, and the id Copy copies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Confirmation {
    pub id: String,
    pub text: String,
}

/// What a change asks of the window's timers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Follow {
    /// A new confirmation arrived: (re)start its 8 s timer.
    pub confirm_timer: bool,
    /// The visualizer was just mounted afresh: start the bars from silence.
    pub reset_bars: bool,
}

/// What the pill shows right now.
#[derive(Clone, Debug, PartialEq)]
pub struct PillView {
    /// Whether the window is on screen.
    pub visible: bool,
    pub layout: Layout,
    pub tone: Tone,
    pub confirming: bool,
    pub copied: bool,
    pub recording: bool,
    pub dot_mode: bool,
    pub with_text: bool,
    /// It is saved as a note: the note color, with "Note".
    pub note_tone: bool,
    /// The dictation goes out as audio: green, with "Audio" or a wave.
    pub voice_tone: bool,
    /// The status line ("Transcribing...", "Done", an error's message).
    pub label: String,
    /// The live text, or "Listening..." before the first words ("Speak
    /// now..." while all-day listening is set up). While the recording itself
    /// will be pasted, how to get its text instead.
    pub live_text: String,
    pub confirm_text: String,
    /// What the confirmation says: "Transcribed", what became of a voice, or
    /// why the text is not where the user expects it.
    pub confirm_label: String,
    /// The text did not reach the app: a warning takes the check's place.
    pub undelivered: bool,
    /// Whether the waveform is mounted (recording with bars).
    pub bars: bool,
    /// Whether "Done" should hide itself after [`READY_HIDE_DELAY`].
    pub ready_timer: bool,
    /// The settings colors, as stored (`#rrggbb`).
    pub color_normal: String,
    pub color_note: String,
    pub color_background: String,
    /// What the React pill says on hover (its `title`).
    pub hint: String,
}

/// The values the show-hide effect of `PillApp` depends on: when one of
/// them changes, the window is shown again and "Done"'s hide timer starts
/// over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EffectKey {
    status: Option<AppStatus>,
    show: bool,
    saved: Option<(i32, i32)>,
    updated_at: String,
    confirming: bool,
    layout: Layout,
}

/// What became of a dictation meant as voice.
#[derive(Clone, Debug, PartialEq, Eq)]
struct VoiceResult {
    transcript_id: String,
    sent: bool,
    label: String,
    /// It was shown for its time: the next paste says nothing of it.
    told: bool,
}

impl VoiceResult {
    fn of(event: &VoiceSendEvent) -> Option<Self> {
        match event {
            VoiceSendEvent::Recording { .. } => None,
            VoiceSendEvent::Sent {
                transcript_id,
                duration_ms,
                bytes,
            } => {
                let seconds = (duration_ms + 500) / 1000;
                let megabytes = (*bytes as f64 / 1_000_000.0).max(0.1);
                Some(Self {
                    transcript_id: transcript_id.clone(),
                    sent: true,
                    label: format!(
                        "Sent your audio \u{b7} {}:{:02} \u{b7} {megabytes:.1} MB",
                        seconds / 60,
                        seconds % 60
                    ),
                    told: false,
                })
            }
            VoiceSendEvent::TextInstead { transcript_id, why } => Some(Self {
                transcript_id: transcript_id.clone(),
                sent: false,
                label: why.label().to_string(),
                told: false,
            }),
        }
    }

    /// The label without its details, for the narrow bar.
    fn short(&self) -> &str {
        self.label.split(" \u{b7} ").next().unwrap_or(&self.label)
    }
}

/// The pill's state, as `PillApp`'s.
#[derive(Debug, Default)]
pub struct PillModel {
    settings: Option<PillSettings>,
    app_state: Option<AppStateSnapshot>,
    partial: String,
    confirmation: Option<Confirmation>,
    copied: bool,
    note_session: bool,
    /// The output that is running, or ran last, was a copy (not a paste).
    copying: bool,
    /// The last output did not deliver its text: which transcript's, and "Not
    /// pasted" or "Not copied". Today's pill has no such state and says
    /// "Done", then "Transcribed" (docs/PARITY.md, floating pill).
    undelivered: Option<(String, &'static str)>,
    /// The same for the dictation the confirmation shows, whatever its Copy
    /// button does later.
    confirm_undelivered: Option<&'static str>,
    /// The dictation that records, or is being finished, goes out as voice.
    voice: bool,
    /// Which of Q and A switch what records.
    letters: Works,
    /// What became of the last voice, until its confirmation is over.
    voice_result: Option<VoiceResult>,
    /// "Done" hid itself; any change of the effect's values shows it again.
    ready_hidden: bool,
    /// All-day listening is set up. "Listening" is its word then, and the
    /// pill, which is only about this dictation, says "Speak now...".
    all_day: bool,
}

/// `VISIBLE_STATUSES`.
fn shows(status: &AppStatus) -> bool {
    matches!(
        status,
        AppStatus::Recording
            | AppStatus::Stopping
            | AppStatus::Transcribing
            | AppStatus::Pasting
            | AppStatus::Ready
            | AppStatus::Error
    )
}

fn pending(status: Option<&AppStatus>) -> bool {
    matches!(
        status,
        Some(AppStatus::Stopping | AppStatus::Transcribing | AppStatus::Pasting)
    )
}

/// `pillLayout()`.
pub fn layout_for(mode: &PillDisplayMode, status: Option<&AppStatus>, confirming: bool) -> Layout {
    let recording = status == Some(&AppStatus::Recording);
    if *mode == PillDisplayMode::VisualizerWithText && (recording || confirming || pending(status))
    {
        return Layout::Text;
    }
    if *mode == PillDisplayMode::Dot && !confirming {
        return Layout::Dot;
    }
    Layout::Bar
}

/// `pillTone()`.
pub fn tone_for(status: &AppStatus) -> Tone {
    match status {
        AppStatus::Recording => Tone::Recording,
        AppStatus::Stopping | AppStatus::Transcribing | AppStatus::Pasting => Tone::Pending,
        AppStatus::Ready => Tone::Ready,
        AppStatus::Error => Tone::Error,
        AppStatus::Idle | AppStatus::Paused => Tone::Idle,
    }
}

/// `pillLabel()`.
pub fn label_for(snapshot: &AppStateSnapshot) -> String {
    match snapshot.status {
        AppStatus::Stopping => "Saving...".into(),
        AppStatus::Transcribing => "Transcribing...".into(),
        AppStatus::Pasting => "Inserting...".into(),
        AppStatus::Ready => "Done".into(),
        AppStatus::Error => snapshot
            .error
            .as_ref()
            .map(|error| error.message.clone())
            .unwrap_or_else(|| "Check Scribe".into()),
        _ => String::new(),
    }
}

/// The defaults `PillApp` uses until the settings have loaded.
fn default_settings() -> PillSettings {
    PillSettings {
        show: false,
        mode: PillDisplayMode::VisualizerWithText,
        color_normal: "#fbbf24".into(),
        color_note: "#38bdf8".into(),
        color_background: "#0f1e38".into(),
        saved: None,
    }
}

impl PillModel {
    pub fn new() -> Self {
        Self::default()
    }

    /// The settings the pill was started with (read from the database).
    pub fn set_settings(&mut self, settings: PillSettings) {
        self.settings = Some(settings);
    }

    pub fn settings(&self) -> Option<&PillSettings> {
        self.settings.as_ref()
    }

    /// The dictation state the pill was started with.
    pub fn set_app_state(&mut self, snapshot: AppStateSnapshot) {
        self.app_state = Some(snapshot);
    }

    /// The confirmation's transcript, for Copy.
    pub fn confirmation(&self) -> Option<&Confirmation> {
        self.confirmation.as_ref()
    }

    /// Takes in an engine event. Events the pill does not follow change
    /// nothing; the microphone level goes to the waveform, not here.
    pub fn event(&mut self, event: &CoreEvent) -> Follow {
        match event {
            CoreEvent::AppState(snapshot) => {
                if snapshot.status != AppStatus::Ready {
                    self.voice_result = self.voice_result.take().filter(|voice| !voice.told);
                }
                self.app_state = Some(snapshot.clone());
            }
            CoreEvent::SettingsChanged(settings) => self.settings = Some(settings.into()),
            CoreEvent::PartialTranscript(partial) => self.partial = partial.text.clone(),
            CoreEvent::OutputStarted(started) => {
                self.copying = matches!(
                    started.action,
                    OutputAction::CopyClipboard | OutputAction::CopyAudio
                );
                self.undelivered = None;
                // Only the text in place of a voice follows its result; the
                // confirmation's Copy changes nothing it says.
                if self.confirmation.is_none() {
                    self.voice_result = self.voice_result.take().filter(|voice| {
                        !voice.sent && voice.transcript_id == started.transcript_id
                    });
                }
            }
            CoreEvent::OutputCompleted(result) => {
                self.undelivered = (result.status == OutputStatus::PasteSkipped)
                    .then(|| (result.transcript_id.clone(), "Not pasted"));
            }
            CoreEvent::OutputFailed(failed) => {
                let problem = if self.copying {
                    "Not copied"
                } else {
                    "Not pasted"
                };
                self.undelivered = Some((failed.transcript_id.clone(), problem));
            }
            CoreEvent::VoiceSend(VoiceSendEvent::Recording { voice }) => self.voice = *voice,
            CoreEvent::VoiceSend(event) => {
                self.voice_result = VoiceResult::of(event);
            }
            CoreEvent::RecordingNote(payload) => self.note_session = payload.note,
            CoreEvent::LetterKeys(works) => self.letters = *works,
            CoreEvent::Listening(shown) => self.all_day = shown.is_some(),
            // Comes after its output, if it had one.
            CoreEvent::DictationTranscribed(result) => {
                self.voice_result = self
                    .voice_result
                    .take()
                    .filter(|voice| voice.transcript_id == result.transcript.id);
                self.confirm_undelivered = self
                    .undelivered
                    .take()
                    .filter(|(id, _)| *id == result.transcript.id)
                    .map(|(_, problem)| problem);
                self.confirmation = Some(Confirmation {
                    id: result.transcript.id.clone(),
                    text: result.transcript.text.clone(),
                });
                self.copied = false;
                return Follow {
                    confirm_timer: true,
                    reset_bars: false,
                };
            }
            CoreEvent::RecordingStarted(info) => {
                self.partial.clear();
                self.confirmation = None;
                self.copied = false;
                self.undelivered = None;
                self.voice = false;
                self.letters = Works::default();
                self.voice_result = None;
                self.note_session = info.is_note;
                return Follow {
                    confirm_timer: false,
                    reset_bars: true,
                };
            }
            _ => {}
        }
        Follow::default()
    }

    /// The confirmation's time is up: the pill follows the dictation state
    /// again (usually Idle by then, which hides it).
    pub fn confirmation_expired(&mut self) {
        self.confirmation = None;
        self.voice_result = None;
        self.copied = false;
    }

    /// How long the confirmation stays.
    pub fn confirm_delay(&self) -> Duration {
        match &self.voice_result {
            Some(voice) if voice.sent => SENT_HIDE_DELAY,
            _ => CONFIRM_HIDE_DELAY,
        }
    }

    /// Why the text is there and not the audio, once it is pasted. For the
    /// last audio pasted again this is all the pill says; after a dictation
    /// the confirmation follows with the same.
    fn typed_instead(&self) -> Option<&str> {
        let ready = self
            .app_state
            .as_ref()
            .is_some_and(|state| state.status == AppStatus::Ready);
        self.voice_result
            .as_ref()
            .filter(|voice| {
                !voice.sent && ready && self.confirmation.is_none() && self.undelivered.is_none()
            })
            .map(|voice| voice.label.as_str())
    }

    /// How long "Done", or what stands in its place, stays.
    pub fn ready_delay(&self) -> Duration {
        if self.typed_instead().is_some() {
            TYPED_HIDE_DELAY
        } else {
            READY_HIDE_DELAY
        }
    }

    /// `pillLayout()`, with room for what became of a voice.
    fn layout(&self, mode: &PillDisplayMode, status: Option<&AppStatus>) -> Layout {
        let confirming = self.confirmation.is_some();
        match layout_for(mode, status, confirming) {
            Layout::Bar if confirming && self.voice_result.is_some() => Layout::Wide,
            Layout::Bar | Layout::Dot if self.typed_instead().is_some() => Layout::Wide,
            layout => layout,
        }
    }

    /// Copy put the transcript on the clipboard.
    pub fn copied(&mut self) {
        self.copied = true;
    }

    /// "Copied" turns back into "Copy".
    pub fn copied_expired(&mut self) {
        self.copied = false;
    }

    /// "Done" hid itself.
    pub fn ready_expired(&mut self) {
        self.ready_hidden = true;
        self.partial.clear();
        if let Some(voice) = &mut self.voice_result {
            voice.told = true;
        }
    }

    /// The values the show-hide effect follows.
    pub fn effect_key(&self) -> EffectKey {
        let settings = self.settings.clone().unwrap_or_else(default_settings);
        let status = self.app_state.as_ref().map(|state| state.status.clone());
        let confirming = self.confirmation.is_some();
        EffectKey {
            layout: self.layout(&settings.mode, status.as_ref()),
            status,
            show: settings.show,
            saved: settings.saved,
            updated_at: self
                .app_state
                .as_ref()
                .map(|state| state.updated_at.to_string())
                .unwrap_or_default(),
            confirming,
        }
    }

    /// The effect ran again because one of its values changed: "Done" may
    /// show again.
    pub fn effect_changed(&mut self) {
        self.ready_hidden = false;
    }

    /// What the pill shows now. Hidden, it forgets the live text, as
    /// `PillApp` does.
    pub fn view(&mut self) -> PillView {
        let settings = self.settings.clone().unwrap_or_else(default_settings);
        let status = self.app_state.as_ref().map(|state| state.status.clone());
        let confirming = self.confirmation.is_some();
        let recording = status == Some(AppStatus::Recording);
        let layout = self.layout(&settings.mode, status.as_ref());
        let visible = self.app_state.is_some()
            && settings.show
            && (confirming || status.as_ref().is_some_and(shows))
            && !self.ready_hidden;
        if !visible {
            self.partial.clear();
        }
        // "Done" is not true of a text that went nowhere.
        let undelivered = if confirming {
            self.confirm_undelivered
        } else {
            self.undelivered
                .as_ref()
                .filter(|_| status == Some(AppStatus::Ready))
                .map(|(_, problem)| *problem)
        };
        let label = match undelivered {
            Some(problem) if !confirming => problem.to_string(),
            _ => match (&self.voice_result, status.as_ref()) {
                (Some(voice), Some(AppStatus::Ready)) => self
                    .typed_instead()
                    .unwrap_or_else(|| voice.short())
                    .to_string(),
                (None, Some(AppStatus::Pasting)) if self.voice && !self.note_session => {
                    "Sending...".to_string()
                }
                _ => self.app_state.as_ref().map(label_for).unwrap_or_default(),
            },
        };
        let running = !confirming && (recording || pending(status.as_ref()));
        let note_tone = self.note_session && running;
        // A note is saved, never sent.
        let voice_tone = self.voice && running && !note_tone;
        let live = self.partial.trim();
        let hint = if recording && voice_tone {
            "Click to stop and paste the audio - drag to move".to_string()
        } else if recording && note_tone {
            "Click to stop and save the note - drag to move".to_string()
        } else if recording {
            "Click to stop - drag to move".to_string()
        } else if layout == Layout::Dot && !label.is_empty() {
            label.clone()
        } else {
            String::new()
        };
        PillView {
            visible,
            layout,
            tone: status.as_ref().map(tone_for).unwrap_or(Tone::Idle),
            confirming,
            copied: self.copied,
            recording,
            dot_mode: settings.mode == PillDisplayMode::Dot,
            with_text: settings.mode == PillDisplayMode::VisualizerWithText,
            note_tone,
            voice_tone,
            label,
            // Named only when A does it: Windows may have kept it from us.
            live_text: if voice_tone && self.letters.voice {
                "Press A for text instead".into()
            } else if live.is_empty() && self.all_day {
                "Speak now...".into()
            } else if live.is_empty() {
                "Listening...".into()
            } else {
                live.into()
            },
            confirm_text: self
                .confirmation
                .as_ref()
                .map(|confirmation| confirmation.text.clone())
                .unwrap_or_default(),
            confirm_label: match (undelivered, &self.voice_result) {
                (Some(problem), _) => problem.to_string(),
                (None, Some(voice)) => voice.label.clone(),
                (None, None) => "Transcribed".to_string(),
            },
            undelivered: undelivered.is_some(),
            bars: visible && recording && !confirming && settings.mode != PillDisplayMode::Dot,
            ready_timer: visible && status == Some(AppStatus::Ready) && !confirming,
            color_normal: settings.color_normal,
            color_note: settings.color_note,
            color_background: settings.color_background,
            hint,
        }
    }
}

/// A `#rrggbb` color as its three channels, or `None` when it is not one
/// (`hexWithAlpha` then leaves it alone; the pill falls back to its default).
pub fn hex_rgb(hex: &str) -> Option<(u8, u8, u8)> {
    let digits = hex.trim().strip_prefix('#').unwrap_or(hex.trim());
    if digits.len() != 6 || !digits.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(digits, 16).ok()?;
    Some(((value >> 16) as u8, (value >> 8) as u8, value as u8))
}

#[cfg(test)]
mod tests {
    use scribe_core::app_state::{AppErrorCode, AppErrorInfo};

    use super::*;

    fn snapshot(status: AppStatus) -> AppStateSnapshot {
        AppStateSnapshot {
            status,
            error: None,
            updated_at: Default::default(),
        }
    }

    fn shown(mode: PillDisplayMode) -> PillModel {
        let mut model = PillModel::new();
        model.set_settings(PillSettings {
            mode,
            show: true,
            ..default_settings()
        });
        model
    }

    fn state(model: &mut PillModel, status: AppStatus) {
        model.event(&CoreEvent::AppState(snapshot(status)));
    }

    #[test]
    fn text_heights_are_the_browsers_whole_lines() {
        // Slint's rounded-up heights for 1 to 5 lines of 17.4 px, and what
        // the browser's offsetHeight says for the same lines.
        for (slint, browser) in [
            (18.0, 17.0),
            (35.0, 35.0),
            (53.0, 52.0),
            (70.0, 70.0),
            (87.0, 87.0),
        ] {
            assert_eq!(browser_text_height(slint), browser, "{slint}");
        }
        assert_eq!(browser_text_height(0.0), 0.0);
    }

    #[test]
    fn layouts_follow_pill_layout() {
        use AppStatus::*;
        use PillDisplayMode::*;
        assert_eq!(layout_for(&Dot, Some(&Recording), false), Layout::Dot);
        assert_eq!(layout_for(&Dot, Some(&Ready), true), Layout::Bar);
        assert_eq!(
            layout_for(&Visualizer, Some(&Recording), false),
            Layout::Bar
        );
        assert_eq!(
            layout_for(&VisualizerWithText, Some(&Recording), false),
            Layout::Text
        );
        assert_eq!(
            layout_for(&VisualizerWithText, Some(&Transcribing), false),
            Layout::Text
        );
        assert_eq!(
            layout_for(&VisualizerWithText, Some(&Ready), false),
            Layout::Bar
        );
        assert_eq!(
            layout_for(&VisualizerWithText, Some(&Ready), true),
            Layout::Text
        );
        assert_eq!(
            layout_for(&VisualizerWithText, Some(&Error), false),
            Layout::Bar
        );
        assert_eq!(Layout::Dot.size(), (58.0, 56.0));
        assert_eq!(Layout::Bar.size(), (158.0, 56.0));
        assert_eq!(Layout::Text.size(), (320.0, 80.0));
    }

    #[test]
    fn it_shows_only_for_the_visible_statuses_and_only_when_switched_on() {
        let mut model = shown(PillDisplayMode::Visualizer);
        // Nothing known yet: hidden, as React renders nothing.
        assert!(!model.view().visible);
        for (status, visible) in [
            (AppStatus::Idle, false),
            (AppStatus::Paused, false),
            (AppStatus::Recording, true),
            (AppStatus::Stopping, true),
            (AppStatus::Transcribing, true),
            (AppStatus::Pasting, true),
            (AppStatus::Ready, true),
            (AppStatus::Error, true),
        ] {
            state(&mut model, status.clone());
            assert_eq!(model.view().visible, visible, "{status:?}");
        }
        let mut off = PillModel::new();
        off.set_settings(default_settings());
        state(&mut off, AppStatus::Recording);
        assert!(!off.view().visible, "Show floating pill is off");
    }

    #[test]
    fn labels_and_tones_are_the_react_ones() {
        let mut model = shown(PillDisplayMode::Visualizer);
        for (status, label, tone) in [
            (AppStatus::Recording, "", Tone::Recording),
            (AppStatus::Stopping, "Saving...", Tone::Pending),
            (AppStatus::Transcribing, "Transcribing...", Tone::Pending),
            (AppStatus::Pasting, "Inserting...", Tone::Pending),
            (AppStatus::Ready, "Done", Tone::Ready),
            (AppStatus::Error, "Check Scribe", Tone::Error),
        ] {
            state(&mut model, status);
            let view = model.view();
            assert_eq!((view.label.as_str(), view.tone), (label, tone));
        }
        model.event(&CoreEvent::AppState(AppStateSnapshot {
            status: AppStatus::Error,
            error: Some(AppErrorInfo {
                code: AppErrorCode::RecordingFailed,
                message: "The selected microphone is unavailable.".into(),
            }),
            updated_at: Default::default(),
        }));
        assert_eq!(
            model.view().label,
            "The selected microphone is unavailable."
        );
    }

    #[test]
    fn a_dictation_runs_from_listening_to_the_confirmation_and_back() {
        let mut model = shown(PillDisplayMode::VisualizerWithText);
        let started = model.event(&CoreEvent::RecordingStarted(recording_info(false)));
        assert!(started.reset_bars);
        state(&mut model, AppStatus::Recording);
        let view = model.view();
        assert_eq!(
            (view.layout, view.live_text.as_str(), view.bars),
            (Layout::Text, "Listening...", true)
        );
        assert_eq!(view.hint, "Click to stop - drag to move");
        model.event(&partial("And so my fellow Americans "));
        assert_eq!(model.view().live_text, "And so my fellow Americans");

        state(&mut model, AppStatus::Transcribing);
        let view = model.view();
        assert_eq!((view.layout, view.bars), (Layout::Text, false));

        let follow = model.event(&transcribed("t1", "Ask not."));
        assert!(follow.confirm_timer);
        state(&mut model, AppStatus::Ready);
        let view = model.view();
        assert!(view.confirming && view.visible && !view.ready_timer);
        assert_eq!(
            (view.confirm_text.as_str(), view.layout),
            ("Ask not.", Layout::Text)
        );
        assert_eq!(model.confirmation().unwrap().id, "t1");

        model.copied();
        assert!(model.view().copied);
        model.copied_expired();
        assert!(!model.view().copied);

        state(&mut model, AppStatus::Idle);
        assert!(model.view().visible, "the confirmation outlasts Idle");
        model.confirmation_expired();
        assert!(!model.view().visible);
    }

    /// A dictation whose text did not reach the app is not "Transcribed" or
    /// "Done": the pill says so, with the text and its Copy still there.
    #[test]
    fn a_text_that_was_not_delivered_is_not_confirmed_as_done() {
        let started = |action| {
            CoreEvent::OutputStarted(scribe_core::output::OutputStartedPayload {
                transcript_id: "t1".into(),
                action,
                output_mode: scribe_core::settings::OutputMode::AutoPaste,
                paste_method: None,
            })
        };
        let failed = || {
            CoreEvent::OutputFailed(scribe_core::output::OutputFailedPayload {
                transcript_id: "t1".into(),
                code: "paste_failed".into(),
                message: "No.".into(),
            })
        };
        for (action, outcome, says) in [
            (
                OutputAction::Paste,
                output(OutputStatus::PasteSkipped),
                "Not pasted",
            ),
            (OutputAction::Paste, failed(), "Not pasted"),
            (OutputAction::CopyClipboard, failed(), "Not copied"),
            (OutputAction::CopyAudio, failed(), "Not copied"),
        ] {
            let mut model = shown(PillDisplayMode::Visualizer);
            model.event(&started(action.clone()));
            state(&mut model, AppStatus::Ready);
            model.event(&outcome);
            let view = model.view();
            assert_eq!((view.label.as_str(), view.undelivered), (says, true));

            model.event(&transcribed("t1", "Ask not."));
            let view = model.view();
            assert_eq!(
                (view.confirm_label.as_str(), view.undelivered),
                (says, true)
            );
            assert_eq!(view.confirm_text, "Ask not.");

            // Its Copy button changes nothing about the paste.
            model.event(&started(OutputAction::CopyClipboard));
            model.event(&output(OutputStatus::Completed));
            assert_eq!(model.view().confirm_label, says);

            // Nor does a Paste last that failed touch another dictation.
            model.event(&failed());
            model.event(&transcribed("other", "Ask."));
            assert_eq!(model.view().confirm_label, "Transcribed");

            // The next dictation starts clean.
            model.event(&CoreEvent::RecordingStarted(recording_info(false)));
            model.event(&started(OutputAction::Paste));
            model.event(&output(OutputStatus::Completed));
            model.event(&transcribed("t2", "Ask."));
            let view = model.view();
            assert_eq!(
                (view.confirm_label.as_str(), view.undelivered),
                ("Transcribed", false)
            );
        }
    }

    fn voice(voice: bool) -> CoreEvent {
        CoreEvent::VoiceSend(VoiceSendEvent::Recording { voice })
    }

    fn sent(id: &str) -> CoreEvent {
        CoreEvent::VoiceSend(VoiceSendEvent::Sent {
            transcript_id: id.into(),
            duration_ms: 72_400,
            bytes: 2_316_844,
        })
    }

    fn typed(id: &str) -> CoreEvent {
        CoreEvent::VoiceSend(VoiceSendEvent::TextInstead {
            transcript_id: id.into(),
            why: scribe_core::send_voice::NoVoice::NotTaken,
        })
    }

    /// Q turns the pill the note color at once, and back. A note is saved
    /// whatever Shift chose, so its color wins over the voice's.
    #[test]
    fn a_dictation_made_a_note_is_shown_as_one() {
        let note =
            |note| CoreEvent::RecordingNote(scribe_core::events::RecordingNotePayload { note });
        let mut model = shown(PillDisplayMode::Visualizer);
        model.event(&CoreEvent::RecordingStarted(recording_info(false)));
        state(&mut model, AppStatus::Recording);
        let tones = |model: &mut PillModel| {
            let view = model.view();
            (view.note_tone, view.voice_tone)
        };
        assert_eq!(tones(&mut model), (false, false));
        model.event(&note(true));
        assert_eq!(tones(&mut model), (true, false));
        model.event(&note(false));
        assert_eq!(tones(&mut model), (false, false));

        model.event(&voice(true));
        assert_eq!(tones(&mut model), (false, true));
        model.event(&note(true));
        assert_eq!(tones(&mut model), (true, false));
        assert_eq!(
            model.view().hint,
            "Click to stop and save the note - drag to move"
        );
        // While it is transcribed too.
        state(&mut model, AppStatus::Transcribing);
        assert_eq!(tones(&mut model), (true, false));
        state(&mut model, AppStatus::Recording);
        model.event(&note(false));
        assert_eq!(tones(&mut model), (false, true));

        // The next one starts as a dictation.
        model.event(&note(true));
        model.event(&CoreEvent::RecordingStarted(recording_info(false)));
        assert_eq!(tones(&mut model), (false, false));
    }

    /// The words make way for how to get them, and come back with the text.
    /// A key that does nothing here is never named.
    #[test]
    fn the_live_words_make_way_for_the_key_that_brings_them_back() {
        let letters = |voice| CoreEvent::LetterKeys(Works { note: true, voice });
        let live = |model: &mut PillModel| model.view().live_text;
        let mut model = shown(PillDisplayMode::VisualizerWithText);
        model.event(&CoreEvent::RecordingStarted(recording_info(false)));
        state(&mut model, AppStatus::Recording);
        model.event(&letters(true));
        assert_eq!(live(&mut model), "Listening...");
        model.event(&voice(true));
        assert_eq!(live(&mut model), "Press A for text instead");
        model.event(&partial("Ask not."));
        assert_eq!(live(&mut model), "Press A for text instead");
        model.event(&voice(false));
        assert_eq!(live(&mut model), "Ask not.");

        // A note keeps its words.
        model.event(&CoreEvent::RecordingNote(
            scribe_core::events::RecordingNotePayload { note: true },
        ));
        assert_eq!(live(&mut model), "Ask not.");

        // The next recording could not take A.
        model.event(&CoreEvent::RecordingStarted(recording_info(false)));
        model.event(&voice(true));
        assert_eq!(live(&mut model), "Listening...", "not told yet");
        model.event(&letters(false));
        assert_eq!(live(&mut model), "Listening...");
        model.event(&letters(true));
        assert_eq!(live(&mut model), "Press A for text instead");
    }

    #[test]
    fn listening_is_the_word_of_all_day_listening_once_it_is_set_up() {
        let mut model = shown(PillDisplayMode::VisualizerWithText);
        model.event(&CoreEvent::RecordingStarted(recording_info(false)));
        state(&mut model, AppStatus::Recording);
        model.event(&CoreEvent::Listening(Some(Default::default())));
        assert_eq!(model.view().live_text, "Speak now...");
        model.event(&partial("Ask not."));
        assert_eq!(model.view().live_text, "Ask not.");
        model.event(&partial(""));
        model.event(&CoreEvent::Listening(None));
        assert_eq!(model.view().live_text, "Listening...");
    }

    /// A or Shift turns the pill green at once, and back; the choice stays on
    /// show until the voice is sent, which is short news.
    #[test]
    fn a_voice_is_shown_from_shift_to_sent() {
        let mut model = shown(PillDisplayMode::Visualizer);
        model.event(&CoreEvent::RecordingStarted(recording_info(false)));
        state(&mut model, AppStatus::Recording);
        assert!(!model.view().voice_tone);
        model.event(&voice(true));
        let view = model.view();
        assert!(view.voice_tone);
        assert_eq!(
            view.hint,
            "Click to stop and paste the audio - drag to move"
        );
        model.event(&voice(false));
        assert!(!model.view().voice_tone);
        model.event(&voice(true));

        state(&mut model, AppStatus::Transcribing);
        assert!(model.view().voice_tone);
        state(&mut model, AppStatus::Pasting);
        assert_eq!(model.view().label, "Sending...");
        model.event(&sent("t1"));
        model.event(&output(OutputStatus::Completed));
        state(&mut model, AppStatus::Ready);
        let view = model.view();
        assert_eq!(
            (view.label.as_str(), view.layout),
            ("Sent your audio", Layout::Bar)
        );

        assert!(model.event(&transcribed("t1", "Ask not.")).confirm_timer);
        let view = model.view();
        assert_eq!(
            view.confirm_label,
            "Sent your audio \u{b7} 1:12 \u{b7} 2.3 MB"
        );
        assert_eq!(view.layout, Layout::Wide);
        assert!(!view.voice_tone && !view.undelivered);
        assert_eq!(model.confirm_delay(), SENT_HIDE_DELAY);
        model.confirmation_expired();

        // The next dictation is text again.
        model.event(&CoreEvent::RecordingStarted(recording_info(false)));
        state(&mut model, AppStatus::Recording);
        assert!(!model.view().voice_tone);
        model.event(&transcribed("t2", "Ask."));
        assert_eq!(model.view().confirm_label, "Transcribed");
        assert_eq!(model.confirm_delay(), CONFIRM_HIDE_DELAY);
    }

    #[test]
    fn text_in_place_of_a_voice_says_so_as_long_as_any_text() {
        for (mode, layout) in [
            (PillDisplayMode::Visualizer, Layout::Wide),
            (PillDisplayMode::Dot, Layout::Wide),
            (PillDisplayMode::VisualizerWithText, Layout::Text),
        ] {
            let mut model = shown(mode);
            model.event(&typed("t1"));
            model.event(&output(OutputStatus::Completed));
            model.event(&transcribed("t1", "Ask not."));
            let view = model.view();
            assert_eq!(
                view.confirm_label,
                "Typed instead \u{b7} this app takes text"
            );
            assert_eq!(view.layout, layout);
            assert_eq!(model.confirm_delay(), CONFIRM_HIDE_DELAY);
        }

        // The text did not arrive either: that is what matters.
        let mut model = shown(PillDisplayMode::Visualizer);
        model.event(&typed("t1"));
        model.event(&output(OutputStatus::PasteSkipped));
        model.event(&transcribed("t1", "Ask not."));
        let view = model.view();
        assert_eq!(view.confirm_label, "Not pasted");
        assert!(view.undelivered);

        // Another dictation's outcome says nothing about this one.
        let mut model = shown(PillDisplayMode::Visualizer);
        model.event(&sent("t1"));
        model.event(&transcribed("t2", "Ask."));
        assert_eq!(model.view().confirm_label, "Transcribed");
    }

    /// Paste last audio has no confirmation, so the bar itself says why the
    /// text went out, and the paste after it says nothing of that.
    #[test]
    fn the_last_audio_pasted_as_text_says_why_in_full() {
        let started = |id: &str| {
            CoreEvent::OutputStarted(scribe_core::output::OutputStartedPayload {
                transcript_id: id.into(),
                action: OutputAction::Paste,
                output_mode: scribe_core::settings::OutputMode::AutoPaste,
                paste_method: None,
            })
        };
        let paste = |model: &mut PillModel, id: &str| {
            state(model, AppStatus::Pasting);
            model.event(&started(id));
            model.event(&output(OutputStatus::Completed));
            state(model, AppStatus::Ready);
        };
        let done = |model: &mut PillModel| {
            let view = model.view();
            assert_eq!((view.label.as_str(), view.layout), ("Done", Layout::Bar));
            assert_eq!(model.ready_delay(), READY_HIDE_DELAY);
        };
        for mode in [
            PillDisplayMode::Visualizer,
            PillDisplayMode::Dot,
            PillDisplayMode::VisualizerWithText,
        ] {
            let mut model = shown(mode);
            state(&mut model, AppStatus::Ready);
            model.ready_expired();
            model.event(&typed("t1"));
            paste(&mut model, "t1");
            model.effect_changed();
            let view = model.view();
            assert_eq!(view.label, "Typed instead \u{b7} this app takes text");
            assert_eq!(view.layout, Layout::Wide);
            assert!(view.visible && view.ready_timer);
            assert_eq!(model.ready_delay(), TYPED_HIDE_DELAY);

            // Hiding is no change that would show it again.
            let key = model.effect_key();
            model.ready_expired();
            assert_eq!(model.effect_key(), key);
            assert!(!model.view().visible);
        }

        // The same text pasted later, on purpose.
        let mut model = shown(PillDisplayMode::Visualizer);
        model.event(&typed("t1"));
        paste(&mut model, "t1");
        model.ready_expired();
        paste(&mut model, "t1");
        done(&mut model);

        // Another one while the reason still shows.
        model.event(&typed("t1"));
        paste(&mut model, "t1");
        paste(&mut model, "n1");
        done(&mut model);

        // The last text, right after its audio was sent.
        model.event(&sent("t1"));
        state(&mut model, AppStatus::Ready);
        assert_eq!(model.view().label, "Sent your audio");
        paste(&mut model, "t1");
        done(&mut model);

        // The text did not arrive either.
        model.event(&typed("t1"));
        state(&mut model, AppStatus::Pasting);
        model.event(&started("t1"));
        model.event(&output(OutputStatus::PasteSkipped));
        state(&mut model, AppStatus::Ready);
        let view = model.view();
        assert_eq!(
            (view.label.as_str(), view.layout),
            ("Not pasted", Layout::Bar)
        );
    }

    #[test]
    fn done_hides_itself_until_the_effect_runs_again() {
        let mut model = shown(PillDisplayMode::Visualizer);
        state(&mut model, AppStatus::Ready);
        let view = model.view();
        assert!(view.visible && view.ready_timer);
        let key = model.effect_key();
        model.ready_expired();
        assert!(!model.view().visible);
        // A level or a word changes nothing the effect follows.
        model.event(&partial("x"));
        assert_eq!(model.effect_key(), key);
        // A new state does: the window is shown again.
        model.event(&CoreEvent::AppState(AppStateSnapshot {
            status: AppStatus::Ready,
            error: None,
            updated_at: chrono_later(),
        }));
        assert_ne!(model.effect_key(), key);
        model.effect_changed();
        assert!(model.view().visible);
    }

    #[test]
    fn a_note_dictation_is_drawn_in_the_note_color_until_it_is_confirmed() {
        let mut model = shown(PillDisplayMode::Visualizer);
        model.event(&CoreEvent::RecordingStarted(recording_info(true)));
        state(&mut model, AppStatus::Recording);
        assert!(model.view().note_tone);
        state(&mut model, AppStatus::Transcribing);
        assert!(model.view().note_tone);
        model.event(&transcribed("n1", "A note."));
        assert!(!model.view().note_tone);
        // The next ordinary dictation is not a note.
        model.event(&CoreEvent::RecordingStarted(recording_info(false)));
        state(&mut model, AppStatus::Recording);
        let view = model.view();
        assert!(!view.note_tone && !view.confirming);
    }

    #[test]
    fn dot_mode_is_a_dot_until_the_confirmation_needs_the_bar() {
        let mut model = shown(PillDisplayMode::Dot);
        state(&mut model, AppStatus::Recording);
        let view = model.view();
        assert_eq!(
            (view.layout, view.dot_mode, view.bars),
            (Layout::Dot, true, false)
        );
        state(&mut model, AppStatus::Error);
        assert_eq!(model.view().hint, "Check Scribe");
        model.event(&transcribed("t", "Hello."));
        assert_eq!(model.view().layout, Layout::Bar);
    }

    #[test]
    fn hidden_it_forgets_the_live_text() {
        let mut model = shown(PillDisplayMode::VisualizerWithText);
        state(&mut model, AppStatus::Recording);
        model.event(&partial("words"));
        state(&mut model, AppStatus::Idle);
        assert!(!model.view().visible);
        state(&mut model, AppStatus::Recording);
        assert_eq!(model.view().live_text, "Listening...");
    }

    #[test]
    fn settings_come_from_the_stored_ones() {
        let settings = AppSettings {
            show_floating_pill: true,
            pill_display_mode: PillDisplayMode::Dot,
            pill_x: Some(-1040),
            pill_y: Some(537),
            pill_color_background: "#112233".into(),
            ..AppSettings::default()
        };
        let pill = PillSettings::from(&settings);
        assert_eq!(pill.saved, Some((-1040, 537)));
        assert_eq!(pill.mode, PillDisplayMode::Dot);
        let mut model = PillModel::new();
        model.event(&CoreEvent::SettingsChanged(settings));
        assert_eq!(model.settings(), Some(&pill));
        // Half a position is no position.
        let half = AppSettings {
            pill_x: Some(5),
            pill_y: None,
            ..AppSettings::default()
        };
        assert_eq!(PillSettings::from(&half).saved, None);
    }

    #[test]
    fn colors_are_read_as_react_reads_them() {
        assert_eq!(hex_rgb("#0f1e38"), Some((0x0f, 0x1e, 0x38)));
        assert_eq!(hex_rgb("FBBF24"), Some((0xfb, 0xbf, 0x24)));
        assert_eq!(hex_rgb(" #38bdf8 "), Some((0x38, 0xbd, 0xf8)));
        assert_eq!(hex_rgb("#fff"), None);
        assert_eq!(hex_rgb("red"), None);
    }

    fn recording_info(is_note: bool) -> scribe_core::audio::RecordingSessionInfo {
        scribe_core::audio::RecordingSessionInfo {
            session_id: "s".into(),
            microphone_id: "m".into(),
            microphone_name: "Mic".into(),
            sample_rate: 16_000,
            channels: 1,
            started_at: Default::default(),
            max_duration_ms: 60_000,
            is_test_clip: false,
            is_note,
            is_transform: false,
            microphone_fallback: false,
        }
    }

    fn partial(text: &str) -> CoreEvent {
        CoreEvent::PartialTranscript(scribe_core::incremental::PartialTranscriptEvent {
            session_id: "s".into(),
            text: text.into(),
            segments: 1,
            finalized: false,
        })
    }

    fn transcribed(id: &str, text: &str) -> CoreEvent {
        let transcript: scribe_core::transcript::Transcript =
            serde_json::from_value(serde_json::json!({
                "id": id,
                "text": text,
                "createdAt": "2026-12-08T10:00:00Z",
                "durationMs": null,
                "wordCount": 2,
                "characterCount": text.len(),
                "modelId": null,
                "language": null,
                "outputMode": null,
                "pasteMethod": null,
                "transcriptionLatencyMs": null,
            }))
            .expect("a transcript");
        CoreEvent::DictationTranscribed(scribe_core::dictation::DictationResult {
            session_id: "s".into(),
            status: scribe_core::dictation::DictationStatus::Saved,
            transcript,
            model_id: "small.en-q5_1".into(),
            duration_ms: 1_000,
            transcription_latency_ms: 100,
        })
    }

    fn output(status: OutputStatus) -> CoreEvent {
        let result = serde_json::from_value(serde_json::json!({
            "transcriptId": "t1",
            "action": "paste",
            "status": status,
            "outputMode": "auto_paste",
            "pasteMethod": "clipboard_paste",
            "copied": false,
            "pasted": false,
            "clipboardRestored": null,
            "clipboardPreservation": "untouched",
            "clipboardRestoreError": null,
            "message": "",
        }));
        CoreEvent::OutputCompleted(result.expect("an output result"))
    }

    fn chrono_later() -> chrono::DateTime<chrono::Utc> {
        chrono::DateTime::<chrono::Utc>::default() + chrono::TimeDelta::seconds(5)
    }
}
