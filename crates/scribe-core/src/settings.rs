use serde::{Deserialize, Serialize};

/// Bumped whenever a shipped default changes in a way that should be applied
/// once to existing installs (see `migrate_defaults`). Stored settings with a
/// lower `defaults_version` get the new defaults applied exactly once.
pub const CURRENT_DEFAULTS_VERSION: u32 = 6;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
// Container-level `default` (risk R3): any field missing from the stored JSON
// falls back to that field's value in the `Default` impl below, instead of
// failing the whole deserialize. This keeps a future field add/rename — or any
// of the older fields that predate per-field `#[serde(default)]` — from tripping
// the blunt corrupt-settings reset in `db::get_settings` (which discards ALL of
// the user's customization). Field-level `#[serde(default …)]` still takes
// precedence, so `defaults_version` keeps deserializing to 0 (the type default)
// when absent — preserving the one-time defaults migrations.
#[serde(rename_all = "camelCase", default)]
pub struct AppSettings {
    /// Version of the shipped defaults already applied to these settings.
    /// Missing in pre-versioning DBs, which deserialize as 0.
    #[serde(default)]
    pub defaults_version: u32,
    pub launch_at_startup: bool,
    pub minimize_to_tray: bool,
    pub show_floating_pill: bool,
    /// What the floating pill shows while recording: a minimal status dot,
    /// the waveform visualizer, or the visualizer with live transcript text.
    #[serde(default = "default_pill_display_mode")]
    pub pill_display_mode: PillDisplayMode,
    /// The dashboard hotkey hides the window again when it is already
    /// focused, instead of only ever opening it.
    #[serde(default = "default_dashboard_hotkey_toggles")]
    pub dashboard_hotkey_toggles: bool,
    pub notifications_enabled: bool,
    pub sounds_enabled: bool,
    /// Reveals a Developer panel in the sidebar with diagnostics (e.g. the live
    /// window resolution). Off by default; opt-in from Settings.
    #[serde(default)]
    pub developer_settings_enabled: bool,
    /// Selectable color theme for the MAIN window. The value is a theme key
    /// (e.g. "midnight", "ocean") that the frontend maps to a CSS palette via
    /// `data-theme`. Defaults to "midnight", which equals the historical look,
    /// so existing installs are visually unchanged. The floating pill keeps its
    /// own separate color settings and is not affected.
    #[serde(default = "default_theme")]
    pub theme: String,
    /// The three core colors of the user-defined "custom" theme. Only consulted
    /// when `theme == "custom"`; the frontend derives the full palette from
    /// these (see `deriveCustomThemeVars`). Absent from pre-custom-theme
    /// settings JSON, so `#[serde(default)]` fills it with the slate-like dark
    /// defaults — existing installs are unaffected.
    #[serde(default)]
    pub custom_theme: CustomTheme,
    /// Poll GitHub for new releases in the background (on launch, on window
    /// focus, and on a timer). On by default; turn it off in About. Manual
    /// "Check for updates" still works when off.
    #[serde(default = "default_auto_update_check_enabled")]
    pub auto_update_check_enabled: bool,
    /// Silently download and install a detected update on launch behind a
    /// Scribe-branded screen (no native Windows installer popups), then
    /// relaunch. On by default; opt out in About. Only ever runs on launch
    /// (never mid-session) and only when `auto_update_check_enabled` is also on.
    /// Any failure falls back to the manual "Install" path — it never blocks
    /// the app.
    #[serde(default = "default_auto_install_updates")]
    pub auto_install_updates: bool,
    /// "Get beta versions": update checks also read the beta channel's feed
    /// and take a release candidate when it is newer than the stable
    /// release (`docs/BETA.md`). Off by default, and absent from settings
    /// saved before the beta channel, so every existing copy stays on the
    /// stable feed. Turning it off never goes back a version: the copy
    /// keeps its candidate until a stable release is newer.
    #[serde(default)]
    pub beta_updates: bool,
    /// True once the Scribe Dev flavor has seeded its non-conflicting hotkey
    /// defaults (or the user loaded production defaults), so the one-shot dev
    /// seeding never overrides the binds again.
    #[serde(default)]
    pub dev_hotkeys_seeded: bool,
    /// Inert: hold-to-talk and toggle hotkeys both always work now. The field
    /// is kept so existing DB settings JSON (and serde round-trips) keep
    /// working unchanged.
    pub recording_mode: RecordingMode,
    pub min_recording_ms: u32,
    /// The long-recording point. It never cuts a recording off: past it the
    /// silence auto-stop rule also covers hold-to-talk and no longer needs
    /// speech first, so a stuck key or a forgotten open mic still ends.
    pub max_recording_ms: u32,
    /// Safety ceiling: a recording stops at this length even mid-sentence.
    /// Bounded so the recording buffer and transcription time stay safe.
    #[serde(default = "default_recording_ceiling_ms")]
    pub recording_ceiling_ms: u32,
    pub silence_trim_enabled: bool,
    /// Automatically stop toggle/UI-started recordings after a stretch of
    /// continuous silence. Never applies to hold-to-talk or test clips.
    #[serde(default = "default_silence_auto_stop_enabled")]
    pub silence_auto_stop_enabled: bool,
    /// How long the audio must stay silent before auto-stop fires.
    #[serde(default = "default_silence_auto_stop_ms")]
    pub silence_auto_stop_ms: u32,
    /// Transcribe finished phrases in the background while the user is still
    /// talking, so stopping only has to transcribe the tail phrase. Applies
    /// to dictation recordings only — never test clips.
    #[serde(default = "default_incremental_transcription_enabled")]
    pub incremental_transcription_enabled: bool,
    /// When incremental transcription is on, finalize the current segment after
    /// this much continuous silence (a pause). Turning this off leaves only the
    /// max-length cap, so a phrase is split only when it gets long — never at a
    /// pause.
    #[serde(default = "default_segment_pause_enabled")]
    pub segment_pause_enabled: bool,
    /// The pause length (ms) that finalizes a segment. Longer = fewer sentence
    /// breaks manufactured at brief mid-speech pauses (less stray punctuation),
    /// at a little more stop-to-text latency. Only used when
    /// `segment_pause_enabled`.
    #[serde(default = "default_segment_pause_ms")]
    pub segment_pause_ms: u32,
    /// Hard cap (ms) on segment length. Bounded to Whisper's safe window: it can
    /// only transcribe ~30 s at once, so a longer segment would be truncated and
    /// silently lose words. 25 s is the safe maximum, 10 s the minimum.
    #[serde(default = "default_segment_max_ms")]
    pub segment_max_ms: u32,
    pub selected_mic_id: Option<String>,
    pub selected_model_id: Option<String>,
    pub language: Language,
    /// Run Whisper's translate task: transcribe any spoken language and emit
    /// English. Requires a multilingual model. Off by default and absent from
    /// pre-multilingual settings JSON, so `#[serde(default)]` fills it false —
    /// existing installs are unaffected.
    #[serde(default)]
    pub translate_to_english: bool,
    /// GPU (Vulkan) acceleration for transcription. `Auto` uses the GPU when a
    /// usable Vulkan device is present (whisper.cpp's default) and falls back to
    /// CPU otherwise; `Off` forces CPU (`--no-gpu`). Absent from pre-GPU settings
    /// JSON, so serde fills `Auto` — existing installs transparently start using
    /// the GPU once the Vulkan-enabled binaries ship.
    #[serde(default)]
    pub gpu_acceleration: GpuAcceleration,
    /// Which Vulkan device index to pin (via `GGML_VK_VISIBLE_DEVICES`) when GPU
    /// acceleration is on. `None` lets ggml pick its default device (index 0,
    /// usually the discrete card). Set from the Audio view's device picker on a
    /// machine that exposes more than one GPU (e.g. a discrete card next to an
    /// integrated one), so the strong card is always the one used.
    #[serde(default)]
    pub gpu_device_index: Option<u32>,
    /// "Keep the speech model loaded" for Whisper. On (the default), the
    /// model stays loaded in its own process so every dictation starts
    /// instantly. Off, Scribe unloads it a while after the last dictation
    /// (`unload_model_after_minutes`) and loads it again when the next one
    /// starts.
    #[serde(default = "default_keep_model_loaded")]
    pub keep_whisper_loaded: bool,
    /// The same choice for Parakeet, remembered separately.
    #[serde(default = "default_keep_model_loaded")]
    pub keep_parakeet_loaded: bool,
    /// With "Keep the speech model loaded" off: how many minutes after the
    /// last dictation the model is unloaded, one of
    /// [`UNLOAD_MODEL_AFTER_MINUTES`]. One choice for both engines.
    #[serde(default = "default_unload_model_after_minutes")]
    pub unload_model_after_minutes: u32,
    /// Custom vocabulary / spelling hints passed to whisper.cpp via
    /// `--prompt` when non-empty.
    #[serde(default)]
    pub vocabulary_prompt: String,
    /// Deterministic post-transcription "say X -> get Y" replacements, applied
    /// to the final Whisper text. Distinct from `vocabulary_prompt`, which only
    /// biases recognition. Empty by default.
    #[serde(default)]
    pub text_replacements: Vec<crate::text_replace::TextReplacement>,
    pub output_mode: OutputMode,
    pub paste_method: PasteMethod,
    pub history_enabled: bool,
    pub save_audio_clips: bool,
    /// How long the text of dictations is kept (7, 30, 90 or 365 days;
    /// `None` is forever). Their audio has its own timer,
    /// `history_audio_retention_days`, and never outlives the text.
    pub history_retention_days: Option<u16>,
    /// How long the audio of dictations is kept. Read it through
    /// [`AppSettings::retention_windows`], which knows what a missing one
    /// means and that audio never outlives its text.
    #[serde(default)]
    pub history_audio_retention_days: AudioRetention,
    /// The same for the audio of notes, whose text usually stays.
    #[serde(default)]
    pub notes_audio_retention_days: AudioRetention,
    /// "Keep usage stats": daily totals of what was dictated and the apps it
    /// was pasted into (`usage_stats`), and how often each hotkey is used
    /// (`hotkey_uses`). They never leave this computer. Off, nothing more is
    /// recorded; what there is stays until the user deletes it.
    #[serde(default = "default_keep_usage_stats")]
    pub keep_usage_stats: bool,
    /// Auto-prune saved notes (`is_note = 1`) older than N days. Unlike
    /// dictation transcripts, notes are deliberate saves, so this defaults to
    /// `None` (keep forever) and the user opts in. Same allowed values as
    /// `history_retention_days`; tracked separately so the two never share a
    /// window.
    #[serde(default)]
    pub notes_retention_days: Option<u16>,
    /// Local-LLM analysis of notes (on demand from the Notes view). Off by
    /// default; talks to an OpenAI-compatible server (LM Studio, Ollama, ...).
    #[serde(default)]
    pub notes_analysis_enabled: bool,
    /// The user-editable instruction sent as the system prompt; the note text
    /// is the user message. Defines what "analysis" produces.
    #[serde(default = "default_notes_analysis_prompt")]
    pub notes_analysis_prompt: String,
    /// Base URL of the OpenAI-compatible API (no trailing /chat/completions).
    #[serde(default = "default_notes_analysis_endpoint")]
    pub notes_analysis_endpoint: String,
    /// Model name to request. Empty means "first model the server lists",
    /// which on LM Studio is whatever model is loaded.
    #[serde(default)]
    pub notes_analysis_model: String,
    /// Deterministic, pause-aware filler removal: strip a `filler_words` entry
    /// from a transcript only when Whisper's word timestamps show an adjacent
    /// silence >= `filler_pause_threshold_ms`, so fluent uses ("oh no") survive.
    /// Off by default; needs no LLM. See `filler.rs`.
    #[serde(default)]
    pub filler_suppression_enabled: bool,
    /// The user's editable filler list. Matched case/punctuation-insensitively
    /// (see `filler::suppress_fillers`); an empty list removes nothing.
    #[serde(default = "default_filler_words")]
    pub filler_words: Vec<String>,
    /// How long an adjacent silence (ms) must be for a filler to count as a
    /// hesitation worth removing. Lower = more aggressive.
    #[serde(default = "default_filler_pause_threshold_ms")]
    pub filler_pause_threshold_ms: u32,
    /// Back up dictated notes as dated Markdown to a private GitHub repo via the
    /// Contents API. Off until the user connects GitHub (device flow) and turns
    /// this on. The OAuth access token lives in the OS keyring (see
    /// `github_oauth.rs`), never in this JSON.
    #[serde(default)]
    pub github_sync_enabled: bool,
    /// Target repo in "owner/name" form (e.g. "alice/scribe-notes"). Empty until
    /// set.
    #[serde(default)]
    pub github_repo: String,
    /// Also back up every transcript (not just notes) as Markdown to a separate
    /// `transcripts/` folder in the repo, for a full-history backup. Default off.
    #[serde(default)]
    pub github_sync_all_transcripts: bool,
    /// GitHub login of the connected account, for display only. Empty when not
    /// connected. The token itself lives in the OS keyring.
    #[serde(default)]
    pub github_account_login: String,
    /// Saved floating pill window position (physical pixels). None means the
    /// frontend places the pill at its bottom-center default.
    #[serde(default)]
    pub pill_x: Option<i32>,
    #[serde(default)]
    pub pill_y: Option<i32>,
    /// Waveform / dot color for normal dictation on the floating pill (CSS
    /// color string). Defaults to the shipped amber.
    #[serde(default = "default_pill_color_normal")]
    pub pill_color_normal: String,
    /// Waveform / dot color while a note-taking session is recording (CSS
    /// color string). Defaults to the shipped cyan.
    #[serde(default = "default_pill_color_note")]
    pub pill_color_note: String,
    /// Background color of the floating pill (hex; applied with slight
    /// translucency by the frontend). Defaults to the shipped dark blue.
    #[serde(default = "default_pill_color_background")]
    pub pill_color_background: String,
    /// Where Scribe stores FUTURE data (DB, clips, models) when the user picks
    /// a custom folder. None means the OS app-data directory. Changing it does
    /// not migrate existing data.
    #[serde(default)]
    pub data_dir: Option<String>,
    /// Saved main-window size. None means the shipped default from
    /// tauri.conf.json. Logical pixels when `window_size_logical` is set
    /// (every save since window presets); physical pixels from older versions.
    #[serde(default)]
    pub window_width: Option<i32>,
    #[serde(default)]
    pub window_height: Option<i32>,
    /// Whether `window_width`/`window_height` are logical pixels.
    #[serde(default)]
    pub window_size_logical: bool,
    /// The one-time "Small English gets more words right" suggestion on the
    /// Models page was answered (switched or kept the current model).
    #[serde(default)]
    pub model_suggestion_dismissed: bool,
    /// The user went through the setup of all-day listening. Only the end of
    /// it sets this (`ambient::Listening::finish_setup`), and it does nothing
    /// by itself: see `ambient::is_set_up`.
    #[serde(default)]
    pub listening_set_up: bool,
    /// Shows the small mark of all-day listening on the screen, once that is
    /// set up.
    #[serde(default = "on_by_default")]
    pub show_listening_mark: bool,
    /// Where the user dragged that mark to (physical pixels, its top left
    /// corner while it says nothing). None means beside the pill's place.
    #[serde(default)]
    pub listening_mark_x: Option<i32>,
    #[serde(default)]
    pub listening_mark_y: Option<i32>,
    /// All-day listening asks whether anybody is still there when nobody uses
    /// the PC. Off, it rests only while the PC is locked.
    #[serde(default = "default_listening_asks_when_away")]
    pub listening_asks_when_away: bool,
    /// All-day listening goes on when Scribe starts, if it was on. A pause of
    /// the user's own stays either way.
    #[serde(default = "on_by_default")]
    pub listening_starts_with_scribe: bool,
    /// The microphone of all-day listening, in the form of `selected_mic_id`.
    /// `None` is the one dictation uses.
    #[serde(default)]
    pub listening_mic_id: Option<String>,
    /// All-day listening plays a sound when it opens the microphone. It does
    /// not follow `sounds_enabled`: this one is for the people in the room.
    #[serde(default = "on_by_default")]
    pub listening_open_sound: bool,
    /// All-day listening keeps its audio. Off, each file goes once its text
    /// exists, those from before too.
    #[serde(default = "on_by_default")]
    pub listening_saves_audio: bool,
    /// For how many days all-day listening keeps its text and audio: 30, or
    /// `None` for ever.
    #[serde(default)]
    pub listening_keep_days: Option<u16>,
    /// "Ask to record calls": when another app takes the microphone, Scribe
    /// asks whether to record the call, with all-day listening or without it.
    /// It does nothing in an app that can't (`Host::records_calls`).
    #[serde(default)]
    pub calls_ask: bool,
    /// What becomes of the Timeline's own copy of a dictation or a note that
    /// the user deletes in History. It does nothing before all-day listening
    /// is set up.
    #[serde(default)]
    pub delete_from_timeline_too: DeleteFromTimelineToo,
    pub hotkeys: HotkeySettings,
}

/// The five core colors of the user-defined "custom" theme (hex strings). The
/// frontend derives the full `--scribe-*` palette from these, mirroring how the
/// preset dark themes relate their tones, so a custom dark theme stays coherent.
/// Defaults are slate-like (a dark indigo-blue) so a fresh "custom" pick is
/// already readable before the user touches anything. `surface` and `text_muted`
/// were added after the original 3-color version, so they carry per-field serde
/// defaults — legacy JSON with only the old three keys still deserializes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomTheme {
    pub background: String,
    #[serde(default = "default_custom_surface")]
    pub surface: String,
    pub accent: String,
    pub text: String,
    #[serde(default = "default_custom_text_muted")]
    pub text_muted: String,
}

fn default_custom_surface() -> String {
    "#151a23".to_string()
}

fn default_custom_text_muted() -> String {
    "#94a3b8".to_string()
}

impl Default for CustomTheme {
    fn default() -> Self {
        Self {
            background: "#0b0e14".to_string(),
            surface: default_custom_surface(),
            accent: "#818cf8".to_string(),
            text: "#f1f5f9".to_string(),
            text_muted: default_custom_text_muted(),
        }
    }
}

/// 30 minutes.
fn default_recording_ceiling_ms() -> u32 {
    1_800_000
}

/// Allowed range of `recording_ceiling_ms`: 1 to 60 minutes. Capture keeps
/// the whole recording in memory at the microphone's rate (about 690 MB for
/// an hour at 48 kHz), so an hour is the most that stays safe.
pub const RECORDING_CEILING_RANGE_MS: std::ops::RangeInclusive<u32> = 60_000..=3_600_000;

fn default_silence_auto_stop_enabled() -> bool {
    true
}

/// Also for a microphone that is open all day: it is never open unseen or
/// unheard by default.
fn on_by_default() -> bool {
    true
}

/// The one that records less, also in a file from before there was a choice.
fn default_listening_asks_when_away() -> bool {
    true
}

fn default_silence_auto_stop_ms() -> u32 {
    60_000
}

fn default_keep_model_loaded() -> bool {
    true
}

fn default_keep_usage_stats() -> bool {
    true
}

/// The choices for "Unload the model after", in minutes. A minute was the
/// only delay before 0.19, so it stays the default.
pub const UNLOAD_MODEL_AFTER_MINUTES: [u32; 3] = [1, 5, 15];

fn default_unload_model_after_minutes() -> u32 {
    1
}

fn default_incremental_transcription_enabled() -> bool {
    true
}

fn default_segment_pause_enabled() -> bool {
    true
}

fn default_segment_pause_ms() -> u32 {
    3_000
}

fn default_filler_words() -> Vec<String> {
    // Safe defaults — words that are almost always genuine disfluency. The user
    // can add the riskier ones (oh/like/so); the pause check guards them.
    ["um", "umm", "uh", "uhh", "er", "erm", "hmm"]
        .iter()
        .map(|word| word.to_string())
        .collect()
}

fn default_filler_pause_threshold_ms() -> u32 {
    300
}

fn default_segment_max_ms() -> u32 {
    25_000
}

fn default_pill_display_mode() -> PillDisplayMode {
    PillDisplayMode::VisualizerWithText
}

fn default_dashboard_hotkey_toggles() -> bool {
    true
}

fn default_auto_update_check_enabled() -> bool {
    true
}

fn default_theme() -> String {
    // "midnight" maps to the historical default palette, so the app looks
    // identical when no theme has been chosen.
    "midnight".to_string()
}

fn default_auto_install_updates() -> bool {
    true
}

fn default_pill_color_normal() -> String {
    "#fbbf24".to_string()
}

fn default_pill_color_note() -> String {
    "#38bdf8".to_string()
}

fn default_pill_color_background() -> String {
    "#0f1e38".to_string()
}

fn default_notes_analysis_prompt() -> String {
    "Summarize this dictated note in one or two sentences, then list any \
     action items as bullet points. If there are none, say \"No action items.\""
        .to_string()
}

fn default_notes_analysis_endpoint() -> String {
    // LM Studio's local server default.
    "http://127.0.0.1:1234/v1".to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PillDisplayMode {
    Dot,
    Visualizer,
    VisualizerWithText,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordingMode {
    Hold,
    Toggle,
    Both,
}

/// The transcription language preference, stored as a lowercase ISO-639-1 code
/// (e.g. "en", "es", "fr") or the sentinel "auto" for Whisper's language
/// auto-detection.
///
/// Serialized transparently as a bare string, so settings JSON written by
/// earlier English-only builds — which only ever stored `"auto"` or `"en"` —
/// deserializes unchanged. New codes round-trip the same way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Language(String);

/// Whisper's auto-detect sentinel.
pub const LANGUAGE_AUTO: &str = "auto";

/// Curated set of languages offered in the UI: the code Whisper expects and an
/// English display name. Deliberately a sensible subset of Whisper's ~99
/// languages (not the full list, which is unwieldy in a dropdown). "auto" is
/// surfaced separately as the auto-detect option, so it is not repeated here.
/// Any code Whisper itself accepts still works if stored directly; this list
/// only drives the picker and validation.
pub const SUPPORTED_LANGUAGES: &[(&str, &str)] = &[
    ("en", "English"),
    ("es", "Spanish"),
    ("fr", "French"),
    ("de", "German"),
    ("it", "Italian"),
    ("pt", "Portuguese"),
    ("nl", "Dutch"),
    ("ru", "Russian"),
    ("uk", "Ukrainian"),
    ("pl", "Polish"),
    ("tr", "Turkish"),
    ("sv", "Swedish"),
    ("no", "Norwegian"),
    ("da", "Danish"),
    ("fi", "Finnish"),
    ("cs", "Czech"),
    ("el", "Greek"),
    ("ro", "Romanian"),
    ("hu", "Hungarian"),
    ("ar", "Arabic"),
    ("he", "Hebrew"),
    ("hi", "Hindi"),
    ("id", "Indonesian"),
    ("vi", "Vietnamese"),
    ("th", "Thai"),
    ("ko", "Korean"),
    ("ja", "Japanese"),
    ("zh", "Chinese"),
    ("ca", "Catalan"),
];

impl Language {
    /// Auto-detect (`"auto"`).
    pub fn auto() -> Self {
        Self(LANGUAGE_AUTO.to_string())
    }

    /// English (`"en"`), the historical default.
    pub fn english() -> Self {
        Self("en".to_string())
    }

    /// The raw stored code ("auto" or an ISO-639-1 code).
    pub fn code(&self) -> &str {
        &self.0
    }

    /// True for the auto-detect sentinel.
    pub fn is_auto(&self) -> bool {
        self.0 == LANGUAGE_AUTO
    }

    /// True when the selection is plain English (so an English-only model is
    /// fine). Auto-detect is treated as needing a multilingual model.
    pub fn is_english(&self) -> bool {
        self.0 == "en"
    }

    /// Whether the code is recognized: "auto" or one of the curated codes.
    pub fn is_known(&self) -> bool {
        self.is_auto() || SUPPORTED_LANGUAGES.iter().any(|(code, _)| *code == self.0)
    }
}

impl Default for Language {
    fn default() -> Self {
        Self::english()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputMode {
    SaveOnly,
    AutoPaste,
    CopyClipboard,
    CopyAndPaste,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PasteMethod {
    /// Opt-in fallback. Inject the transcript as synthetic keystrokes; the
    /// system clipboard is never read or written. Use this for apps that block
    /// synthetic Ctrl+V — the trade-off is that long inserts can visibly stream
    /// character by character.
    DirectInsert,
    /// Default. Borrow the clipboard to send a real Ctrl+V (one atomic paste),
    /// then restore the user's previous clipboard text. Lands cleanly in
    /// chat/browser/Electron apps without permanently consuming the clipboard.
    /// Text-clipboard restore only (see `clipboard_paste` in `output.rs`).
    ///
    /// `serde(alias)` keeps settings stored under the old `clipboard_restore`
    /// name deserializing into this variant, so existing installs are
    /// unaffected by the rename.
    #[serde(alias = "clipboard_restore")]
    ClipboardPaste,
}

/// GPU (Vulkan) acceleration preference for transcription. Kept deliberately to
/// two states: whisper.cpp has no "force GPU or fail" mode — when built with
/// Vulkan it already uses the GPU if one is present and otherwise runs on CPU —
/// so the only meaningful user choice is "use the GPU (Auto)" vs "stay on CPU
/// (Off)". Multi-GPU device choice is a separate setting (`gpu_device_index`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum GpuAcceleration {
    /// Use the GPU when a usable Vulkan device is present, else CPU. GPU init
    /// failure falls back to CPU automatically (see whisper_server / whisper).
    #[default]
    Auto,
    /// Force CPU-only transcription (`--no-gpu`).
    Off,
}

impl GpuAcceleration {
    /// True when transcription should run on CPU only (pass `--no-gpu`).
    pub fn is_off(self) -> bool {
        matches!(self, GpuAcceleration::Off)
    }
}

/// Whether what the user deletes in History goes from the Timeline of all-day
/// listening too, which has a copy of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DeleteFromTimelineToo {
    /// History offers it in a box that is not ticked.
    #[default]
    Ask,
    /// It stays on the Timeline, and nothing is asked.
    Never,
    /// It goes too, and History says so before it deletes.
    Always,
}

/// Which key edge a single-shot hotkey acts on. Hold-to-Talk is excluded — it
/// is push-to-talk and inherently uses both edges (press starts, release stops).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TriggerEdge {
    /// Fire as soon as the chord is pressed down.
    #[default]
    Press,
    /// Fire when the chord is released. Required for the Toggle key's
    /// hold-and-tap-Q note chord, which needs the key to stay held to arm Q.
    Release,
}

impl TriggerEdge {
    fn is_press(&self) -> bool {
        *self == Self::Press
    }
}

fn default_discard_dictation() -> String {
    "Ctrl+Alt+X".to_string()
}

fn default_transform_selection() -> String {
    "Ctrl+Alt+R".to_string()
}

fn default_toggle_trigger() -> TriggerEdge {
    // Toggle fires on release by default so the note chord (hold the toggle
    // key, tap Q) keeps working, matching the shipped Backquote behavior.
    TriggerEdge::Release
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeySettings {
    pub hold_to_talk: String,
    pub toggle_dictation: String,
    pub paste_last_transcript: String,
    pub open_dashboard: String,
    /// Cancels (discards) the in-progress recording without transcribing.
    /// Single-shot; absent from pre-discard settings JSON, so #[serde(default)]
    /// fills the shipped Ctrl+Alt+X.
    #[serde(default = "default_discard_dictation")]
    pub discard_dictation: String,
    /// Selected-text transform: copy the highlighted text, rewrite it with the
    /// local LLM per a typed/spoken instruction, and paste the result back over
    /// the selection. Single-shot; absent from pre-transform settings JSON, so
    /// #[serde(default)] fills the shipped Ctrl+Alt+R.
    #[serde(default = "default_transform_selection")]
    pub transform_selection: String,
    /// Pastes the audio of the last thing recorded. Empty: no shortcut, which
    /// only this one and the next can be. `None`: Scribe has not given it one
    /// yet ([`crate::hotkeys::give_new_keys`]), which differs from a shortcut
    /// the user took away.
    #[serde(default)]
    pub paste_last_audio: Option<String>,
    /// Pastes the last note, as text. Empty and `None` as above.
    #[serde(default)]
    pub paste_last_note: Option<String>,
    /// Turns all-day listening on and off. Empty and `None` as above. This one
    /// and the next are written down only once they are decided, so a Scribe
    /// without all-day listening stores what it always did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toggle_listening: Option<String>,
    /// Deletes the last 10 minutes of all-day listening. Empty and `None` as
    /// above.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delete_last_minutes: Option<String>,
    /// Which edge Toggle Dictation acts on. Release (default) keeps the
    /// hold-and-tap-Q note chord; Press fires immediately and disables it.
    #[serde(default = "default_toggle_trigger")]
    pub toggle_dictation_trigger: TriggerEdge,
    /// Which edge Paste Last Transcript acts on (default Press).
    #[serde(default)]
    pub paste_last_transcript_trigger: TriggerEdge,
    /// Which edge Open Dashboard acts on (default Press).
    #[serde(default)]
    pub open_dashboard_trigger: TriggerEdge,
    /// Which edge Discard / Cancel acts on (default Press).
    #[serde(default)]
    pub discard_dictation_trigger: TriggerEdge,
    /// Which edge Transform Selection acts on (default Press).
    #[serde(default)]
    pub transform_selection_trigger: TriggerEdge,
    /// Which edge Paste Last Audio acts on (default Press).
    #[serde(default)]
    pub paste_last_audio_trigger: TriggerEdge,
    /// Which edge Paste Last Note acts on (default Press).
    #[serde(default)]
    pub paste_last_note_trigger: TriggerEdge,
    /// Which edge the key of all-day listening acts on (default Press, and
    /// then not written down).
    #[serde(default, skip_serializing_if = "TriggerEdge::is_press")]
    pub toggle_listening_trigger: TriggerEdge,
    /// Which edge Delete the last 10 minutes acts on (as above).
    #[serde(default, skip_serializing_if = "TriggerEdge::is_press")]
    pub delete_last_minutes_trigger: TriggerEdge,
}

/// The dictation binds a new install starts with: (hold to talk, toggle,
/// toggle trigger). Saved hotkeys never change with these.
///
/// Linux can't register Ctrl+Win (modifier-only chords are polled from the
/// keyboard state, which only Windows does), and a bare Backquote is an X11
/// key grab that steals every backtick typed in other apps. Both Linux
/// binds use Ctrl+Alt, which desktops leave free for these keys and which
/// typing never produces. Toggle fires on press there: the hold-and-tap-Q
/// note chord that needs the release edge is Windows-only.
///
/// macOS has the same two limits (global shortcuts are Carbon hot keys, which
/// need a key, and a bare Backquote would be taken from every app). Its binds
/// use Control+Option too, like the other Scribe defaults, because Option
/// alone types characters and the Command chords belong to apps. Hold to talk
/// is Control+Option+Z, not Space: macOS reserves Control+Option+Space for
/// switching input sources (and Control+Space and Command+Space too).
#[cfg(target_os = "linux")]
const DEFAULT_DICTATION_BINDS: (&str, &str, TriggerEdge) =
    ("Ctrl+Alt+Space", "Ctrl+Alt+Backquote", TriggerEdge::Press);
#[cfg(target_os = "macos")]
const DEFAULT_DICTATION_BINDS: (&str, &str, TriggerEdge) =
    ("Ctrl+Alt+Z", "Ctrl+Alt+Backquote", TriggerEdge::Press);
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
const DEFAULT_DICTATION_BINDS: (&str, &str, TriggerEdge) =
    ("Ctrl+Win", "Backquote", TriggerEdge::Release);

/// The Dev flavor's dictation binds: the defaults above plus Shift.
#[cfg(target_os = "linux")]
const DEV_DICTATION_BINDS: (&str, &str, TriggerEdge) = (
    "Ctrl+Alt+Shift+Space",
    "Ctrl+Alt+Shift+Backquote",
    TriggerEdge::Press,
);
#[cfg(target_os = "macos")]
const DEV_DICTATION_BINDS: (&str, &str, TriggerEdge) = (
    "Ctrl+Alt+Shift+Z",
    "Ctrl+Alt+Shift+Backquote",
    TriggerEdge::Press,
);
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
const DEV_DICTATION_BINDS: (&str, &str, TriggerEdge) = (
    "Ctrl+Shift+Win",
    "Ctrl+Shift+Backquote",
    TriggerEdge::Release,
);

impl Default for HotkeySettings {
    fn default() -> Self {
        let (hold_to_talk, toggle_dictation, toggle_dictation_trigger) = DEFAULT_DICTATION_BINDS;
        Self {
            hold_to_talk: hold_to_talk.to_string(),
            toggle_dictation: toggle_dictation.to_string(),
            paste_last_transcript: "Ctrl+Alt+V".to_string(),
            open_dashboard: "Ctrl+Alt+F".to_string(),
            discard_dictation: default_discard_dictation(),
            transform_selection: default_transform_selection(),
            paste_last_audio: None,
            paste_last_note: None,
            toggle_listening: None,
            delete_last_minutes: None,
            toggle_dictation_trigger,
            paste_last_transcript_trigger: TriggerEdge::Press,
            open_dashboard_trigger: TriggerEdge::Press,
            discard_dictation_trigger: TriggerEdge::Press,
            transform_selection_trigger: TriggerEdge::Press,
            paste_last_audio_trigger: TriggerEdge::Press,
            paste_last_note_trigger: TriggerEdge::Press,
            toggle_listening_trigger: TriggerEdge::Press,
            delete_last_minutes_trigger: TriggerEdge::Press,
        }
    }
}

impl HotkeySettings {
    /// The defaults that shipped before modifier-only chord support. Windows
    /// intercepts Ctrl+Win+Space (layout switcher) and Ctrl+Win+D (new
    /// virtual desktop), so installs still on these exact values are migrated
    /// to the current defaults.
    pub fn matches_legacy_defaults(&self) -> bool {
        self.hold_to_talk == "Ctrl+Win+Space"
            && self.toggle_dictation == "Ctrl+Win+D"
            && self.paste_last_transcript == "Ctrl+Alt+V"
            && self.open_dashboard == "Ctrl+Win+H"
    }

    /// Replaces the stored hotkeys with the current defaults when they still
    /// exactly equal the legacy defaults. Returns true when a migration
    /// happened and the settings should be saved back.
    pub fn migrate_legacy_defaults(&mut self) -> bool {
        if self.matches_legacy_defaults() {
            *self = Self::default();
            true
        } else {
            false
        }
    }

    /// Replaces every bind Linux can't use (see [`unusable_on_linux`]) with
    /// the default for that action; Toggle also gets the default trigger
    /// edge. When that leaves two actions on the same keys, every bind goes
    /// back to the defaults. Returns true when anything changed.
    pub fn make_linux_safe(&mut self) -> bool {
        let defaults = Self::default();
        let mut changed = false;
        let mut fix = |bind: &mut String, default: &str| {
            if unusable_on_linux(bind) {
                *bind = default.to_string();
                changed = true;
                true
            } else {
                false
            }
        };
        fix(&mut self.hold_to_talk, &defaults.hold_to_talk);
        if fix(&mut self.toggle_dictation, &defaults.toggle_dictation) {
            self.toggle_dictation_trigger = defaults.toggle_dictation_trigger;
        }
        fix(
            &mut self.paste_last_transcript,
            &defaults.paste_last_transcript,
        );
        fix(&mut self.open_dashboard, &defaults.open_dashboard);
        fix(&mut self.discard_dictation, &defaults.discard_dictation);
        fix(&mut self.transform_selection, &defaults.transform_selection);
        if changed && crate::hotkeys::validate_hotkeys(self).is_err() {
            *self = defaults;
        }
        changed
    }

    /// Non-conflicting binds for the Scribe Dev flavor, so running Dev next to
    /// stable Scribe doesn't fight over the same global shortcuts. Each differs
    /// from the production default by an extra Shift.
    pub fn dev_defaults() -> Self {
        let (hold_to_talk, toggle_dictation, toggle_dictation_trigger) = DEV_DICTATION_BINDS;
        Self {
            hold_to_talk: hold_to_talk.to_string(),
            toggle_dictation: toggle_dictation.to_string(),
            paste_last_transcript: "Ctrl+Alt+Shift+V".to_string(),
            open_dashboard: "Ctrl+Alt+Shift+F".to_string(),
            discard_dictation: "Ctrl+Alt+Shift+X".to_string(),
            transform_selection: "Ctrl+Alt+Shift+R".to_string(),
            paste_last_audio: None,
            paste_last_note: None,
            toggle_listening: None,
            delete_last_minutes: None,
            toggle_dictation_trigger,
            paste_last_transcript_trigger: TriggerEdge::Press,
            open_dashboard_trigger: TriggerEdge::Press,
            discard_dictation_trigger: TriggerEdge::Press,
            transform_selection_trigger: TriggerEdge::Press,
            paste_last_audio_trigger: TriggerEdge::Press,
            paste_last_note_trigger: TriggerEdge::Press,
            toggle_listening_trigger: TriggerEdge::Press,
            delete_last_minutes_trigger: TriggerEdge::Press,
        }
    }
}

/// Whether `shortcut` can't work as a Linux hotkey: modifiers only (X11
/// grabs and the GlobalShortcuts portal both need a key), or a key without
/// modifiers other than F1 to F24 (an X11 grab would take it from every app,
/// so typing a backtick would start a dictation).
pub fn unusable_on_linux(shortcut: &str) -> bool {
    let tokens: Vec<String> = shortcut
        .split('+')
        .map(|token| token.trim().to_ascii_lowercase())
        .filter(|token| !token.is_empty())
        .collect();
    let is_modifier = |token: &str| {
        matches!(
            token,
            "ctrl"
                | "control"
                | "shift"
                | "alt"
                | "option"
                | "win"
                | "windows"
                | "super"
                | "meta"
                | "cmd"
                | "command"
        )
    };
    let keys: Vec<&String> = tokens.iter().filter(|token| !is_modifier(token)).collect();
    if keys.is_empty() {
        return true;
    }
    if keys.len() < tokens.len() {
        return false;
    }
    !keys.iter().all(|key| {
        key.strip_prefix('f')
            .and_then(|number| number.parse::<u8>().ok())
            .is_some_and(|number| (1..=24).contains(&number))
    })
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            defaults_version: CURRENT_DEFAULTS_VERSION,
            // On for new Windows installs: a dictation app that is not
            // running when the hotkey is pressed loses that dictation. It
            // starts in the tray, and the user can turn it off in Settings,
            // the tray menu or Windows' Startup apps list. macOS and Linux
            // keep their earlier default (off).
            launch_at_startup: cfg!(windows),
            minimize_to_tray: true,
            show_floating_pill: true,
            pill_display_mode: default_pill_display_mode(),
            dashboard_hotkey_toggles: default_dashboard_hotkey_toggles(),
            notifications_enabled: true,
            sounds_enabled: true,
            developer_settings_enabled: false,
            auto_update_check_enabled: true,
            theme: default_theme(),
            custom_theme: CustomTheme::default(),
            auto_install_updates: true,
            beta_updates: false,
            dev_hotkeys_seeded: false,
            recording_mode: RecordingMode::Both,
            min_recording_ms: 300,
            max_recording_ms: 600_000,
            recording_ceiling_ms: default_recording_ceiling_ms(),
            silence_trim_enabled: true,
            silence_auto_stop_enabled: default_silence_auto_stop_enabled(),
            silence_auto_stop_ms: default_silence_auto_stop_ms(),
            incremental_transcription_enabled: default_incremental_transcription_enabled(),
            segment_pause_enabled: default_segment_pause_enabled(),
            segment_pause_ms: default_segment_pause_ms(),
            segment_max_ms: default_segment_max_ms(),
            selected_mic_id: None,
            selected_model_id: Some("small.en-q5_1".to_string()),
            language: Language::english(),
            translate_to_english: false,
            gpu_acceleration: GpuAcceleration::Auto,
            gpu_device_index: None,
            keep_whisper_loaded: default_keep_model_loaded(),
            keep_parakeet_loaded: default_keep_model_loaded(),
            unload_model_after_minutes: default_unload_model_after_minutes(),
            vocabulary_prompt: String::new(),
            text_replacements: Vec::new(),
            output_mode: OutputMode::AutoPaste,
            paste_method: PasteMethod::ClipboardPaste,
            history_enabled: true,
            save_audio_clips: true,
            // A new install keeps every word and a month of audio. An older
            // one stored its window, and has no audio timers: they follow it.
            history_retention_days: None,
            history_audio_retention_days: AudioRetention::Days(30),
            notes_audio_retention_days: AudioRetention::Days(30),
            keep_usage_stats: default_keep_usage_stats(),
            notes_retention_days: None,
            notes_analysis_enabled: false,
            notes_analysis_prompt: default_notes_analysis_prompt(),
            notes_analysis_endpoint: default_notes_analysis_endpoint(),
            notes_analysis_model: String::new(),
            filler_suppression_enabled: false,
            filler_words: default_filler_words(),
            filler_pause_threshold_ms: default_filler_pause_threshold_ms(),
            github_sync_enabled: false,
            github_repo: String::new(),
            github_sync_all_transcripts: false,
            github_account_login: String::new(),
            pill_x: None,
            pill_y: None,
            pill_color_normal: default_pill_color_normal(),
            pill_color_note: default_pill_color_note(),
            pill_color_background: default_pill_color_background(),
            data_dir: None,
            window_width: None,
            window_height: None,
            window_size_logical: false,
            model_suggestion_dismissed: false,
            listening_set_up: false,
            show_listening_mark: true,
            listening_mark_x: None,
            listening_mark_y: None,
            listening_asks_when_away: default_listening_asks_when_away(),
            listening_starts_with_scribe: true,
            listening_mic_id: None,
            listening_open_sound: true,
            listening_saves_audio: true,
            listening_keep_days: None,
            calls_ask: false,
            delete_from_timeline_too: DeleteFromTimelineToo::default(),
            hotkeys: HotkeySettings::default(),
        }
    }
}

/// How long recordings are kept, for dictations or for notes.
///
/// A stored number is that many days and `null` is forever, as for the text
/// windows. Settings from before the audio had a timer hold neither, which is
/// [`AudioRetention::WithHistory`]: what those versions did, and still do when
/// one of them wrote the settings last.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "StoredAudioRetention", into = "StoredAudioRetention")]
pub enum AudioRetention {
    /// Nobody chose yet: the audio, a note's too, goes when "Keep dictations
    /// for" says, whatever that is now or becomes later.
    #[default]
    WithHistory,
    Forever,
    Days(u16),
}

/// The stored word for [`AudioRetention::WithHistory`].
const WITH_HISTORY: &str = "history";

/// [`AudioRetention`] in JSON: a number, `null` or `"history"`. Always
/// written, because a patch can only name a setting that is there.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum StoredAudioRetention {
    Days(u16),
    WithHistory(WithHistoryWord),
    Forever(()),
}

#[derive(Serialize, Deserialize)]
enum WithHistoryWord {
    #[serde(rename = "history")]
    History,
}

impl From<StoredAudioRetention> for AudioRetention {
    fn from(stored: StoredAudioRetention) -> Self {
        match stored {
            StoredAudioRetention::Days(days) => Self::Days(days),
            StoredAudioRetention::WithHistory(WithHistoryWord::History) => Self::WithHistory,
            StoredAudioRetention::Forever(()) => Self::Forever,
        }
    }
}

impl From<AudioRetention> for StoredAudioRetention {
    fn from(audio: AudioRetention) -> Self {
        match audio {
            AudioRetention::Days(days) => Self::Days(days),
            AudioRetention::WithHistory => Self::WithHistory(WithHistoryWord::History),
            AudioRetention::Forever => Self::Forever(()),
        }
    }
}

impl From<Option<u16>> for AudioRetention {
    fn from(window: Option<u16>) -> Self {
        window.map_or(Self::Forever, Self::Days)
    }
}

impl AudioRetention {
    /// The window itself, before the text's window is applied.
    fn window(self, history: Option<u16>) -> Option<u16> {
        match self {
            Self::WithHistory => history,
            Self::Forever => None,
            Self::Days(days) => Some(days),
        }
    }
}

/// How long each thing is really kept, in days (`None` is forever): what the
/// clean-ups apply ([`AppSettings::retention_windows`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetentionWindows {
    /// Dictations, with whatever audio they still have.
    pub dictations: Option<u16>,
    /// Notes, with whatever audio they still have.
    pub notes: Option<u16>,
    /// The audio of dictations, and the recordings that belong to no entry:
    /// failed ones and the kept "Nothing heard" one.
    pub dictation_audio: Option<u16>,
    /// The audio of notes.
    pub note_audio: Option<u16>,
}

/// What the GitHub backup has: nothing while it is not connected.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BackupKinds {
    pub dictations: bool,
    pub notes: bool,
}

impl BackupKinds {
    pub fn has(self, note: bool) -> bool {
        if note {
            self.notes
        } else {
            self.dictations
        }
    }
}

/// The shorter of two windows (`None` is forever).
fn shorter(one: Option<u16>, other: Option<u16>) -> Option<u16> {
    match (one, other) {
        (Some(one), Some(other)) => Some(one.min(other)),
        (one, other) => one.or(other),
    }
}

impl AppSettings {
    /// How long each thing is kept. Audio never outlives its text, whatever
    /// was chosen for it; the choice itself stays as it is, so it counts again
    /// when the text is kept longer.
    pub fn retention_windows(&self) -> RetentionWindows {
        let history = self.history_retention_days;
        let notes = self.notes_retention_days;
        RetentionWindows {
            dictations: history,
            notes,
            dictation_audio: shorter(self.history_audio_retention_days.window(history), history),
            note_audio: shorter(self.notes_audio_retention_days.window(history), notes),
        }
    }

    pub fn backup_kinds(&self) -> BackupKinds {
        let is_connected = !self.github_repo.trim().is_empty();
        BackupKinds {
            dictations: is_connected && self.github_sync_all_transcripts,
            notes: is_connected && self.github_sync_enabled,
        }
    }

    /// Stores how long audio is kept now as the choice for it. To be called
    /// before a text window changes, so that change moves no audio window it
    /// was not asked to: an audio timer that follows the dictations, or one
    /// longer than its text, would otherwise move along.
    pub fn keep_audio_windows(&mut self) {
        let windows = self.retention_windows();
        self.history_audio_retention_days = windows.dictation_audio.into();
        self.notes_audio_retention_days = windows.note_audio.into();
    }

    /// One-time migration of changed shipped defaults. Settings stored before
    /// defaults version 1 (i.e. `defaults_version` 0) move from the old
    /// SaveOnly default output mode to AutoPaste — but only when the stored
    /// value still is SaveOnly. After this runs once, `defaults_version` is
    /// current, so a user who later deliberately picks SaveOnly is never
    /// overridden again. Returns true when the settings changed and should be
    /// saved back.
    pub fn migrate_defaults(&mut self) -> bool {
        if self.defaults_version >= CURRENT_DEFAULTS_VERSION {
            return false;
        }

        if self.defaults_version < 1 && self.output_mode == OutputMode::SaveOnly {
            self.output_mode = OutputMode::AutoPaste;
        }

        // v2: auto-stop on silence became opt-in. It shipped enabled by
        // default, so installs that still have it on never chose it.
        if self.defaults_version < 2 && self.silence_auto_stop_enabled {
            self.silence_auto_stop_enabled = false;
        }

        // v3: default binds changed (Ctrl+Win hold, Ctrl+Shift+V paste,
        // Ctrl+Alt+V dashboard). Only installs still on the exact v2 default
        // set are moved; customized binds are never touched.
        if self.defaults_version < 3
            && self.hotkeys.hold_to_talk == "Ctrl+Shift"
            && self.hotkeys.toggle_dictation == "Backquote"
            && self.hotkeys.paste_last_transcript == "Ctrl+Alt+V"
            && self.hotkeys.open_dashboard == "Ctrl+Alt+D"
        {
            self.hotkeys = HotkeySettings::default();
        }

        if self.defaults_version < 4 {
            // v4: longer dictations by default (10 min cap), silence
            // auto-stop on with a 60 s threshold, raw audio kept for in-app
            // playback, and paste/dashboard binds moved to Ctrl+Alt+V /
            // Ctrl+Alt+F. As everywhere above, only values still on the old
            // defaults are moved.
            if self.max_recording_ms == 180_000 {
                self.max_recording_ms = 600_000;
            }
            if !self.silence_auto_stop_enabled {
                self.silence_auto_stop_enabled = true;
            }
            if self.silence_auto_stop_ms == 5_000 {
                self.silence_auto_stop_ms = 60_000;
            }
            // save_audio_clips was inert before v4, so no install chose it.
            self.save_audio_clips = true;
            if self.hotkeys.hold_to_talk == "Ctrl+Win"
                && self.hotkeys.toggle_dictation == "Backquote"
                && self.hotkeys.paste_last_transcript == "Ctrl+Shift+V"
                && self.hotkeys.open_dashboard == "Ctrl+Alt+V"
            {
                self.hotkeys = HotkeySettings::default();
            }
        }

        // v5: the default paste method changed from DirectInsert (types the
        // transcript out as keystrokes) to ClipboardPaste (one Ctrl+V that
        // restores your clipboard). Installs still on the old DirectInsert
        // default are moved; a deliberate "Type it out" choice made after this
        // migration runs is preserved.
        if self.defaults_version < 5 && self.paste_method == PasteMethod::DirectInsert {
            self.paste_method = PasteMethod::ClipboardPaste;
        }

        // v6 (Linux): binds that can't work there are moved to the Linux
        // defaults: modifier-only chords (X11 grabs and the Wayland portal
        // need a key) and bare typing keys such as Backquote (an X11 grab
        // takes that key from every app). Other binds are kept.
        #[cfg(target_os = "linux")]
        if self.defaults_version < 6 && self.hotkeys.make_linux_safe() {
            log::info!("Moved hotkeys that can't work on Linux to the Linux defaults");
        }

        self.defaults_version = CURRENT_DEFAULTS_VERSION;
        true
    }

    pub fn validate(&self) -> Result<(), SettingsValidationError> {
        if self.min_recording_ms == 0 {
            return Err(SettingsValidationError::new(
                "minRecordingMs must be greater than zero.",
            ));
        }

        if self.max_recording_ms < self.min_recording_ms {
            return Err(SettingsValidationError::new(
                "maxRecordingMs must be greater than or equal to minRecordingMs.",
            ));
        }

        if !RECORDING_CEILING_RANGE_MS.contains(&self.recording_ceiling_ms) {
            return Err(SettingsValidationError::new(
                "recordingCeilingMs must be between 60000 and 3600000.",
            ));
        }

        if !(500..=300_000).contains(&self.silence_auto_stop_ms) {
            return Err(SettingsValidationError::new(
                "silenceAutoStopMs must be between 500 and 300000.",
            ));
        }

        if !(200..=10_000).contains(&self.segment_pause_ms) {
            return Err(SettingsValidationError::new(
                "segmentPauseMs must be between 200 and 10000.",
            ));
        }

        // Bounded to Whisper's ~30 s window so a segment can never be truncated.
        if !(10_000..=25_000).contains(&self.segment_max_ms) {
            return Err(SettingsValidationError::new(
                "segmentMaxMs must be between 10000 and 25000.",
            ));
        }

        if !(100..=1_500).contains(&self.filler_pause_threshold_ms) {
            return Err(SettingsValidationError::new(
                "fillerPauseThresholdMs must be between 100 and 1500.",
            ));
        }

        // The language must be "auto" or a code from the curated list. Legacy
        // values ("auto"/"en") are covered by the list, so old settings stay
        // valid.
        if !self.language.is_known() {
            return Err(SettingsValidationError::new(
                "language must be \"auto\" or a supported ISO-639-1 code.",
            ));
        }

        if !UNLOAD_MODEL_AFTER_MINUTES.contains(&self.unload_model_after_minutes) {
            return Err(SettingsValidationError::new(
                "unloadModelAfterMinutes must be 1, 5 or 15.",
            ));
        }

        if !matches!(self.history_retention_days, Some(7 | 30 | 90 | 365) | None) {
            return Err(SettingsValidationError::new(
                "historyRetentionDays must be 7, 30, 90, 365, or null.",
            ));
        }

        if !matches!(self.notes_retention_days, Some(7 | 30 | 90 | 365) | None) {
            return Err(SettingsValidationError::new(
                "notesRetentionDays must be 7, 30, 90, 365, or null.",
            ));
        }

        if !matches!(self.listening_keep_days, Some(30) | None) {
            return Err(SettingsValidationError::new(
                "listeningKeepDays must be 30 or null.",
            ));
        }

        for (name, audio) in [
            (
                "historyAudioRetentionDays",
                self.history_audio_retention_days,
            ),
            ("notesAudioRetentionDays", self.notes_audio_retention_days),
        ] {
            if let AudioRetention::Days(days) = audio {
                if !matches!(days, 7 | 30 | 90 | 365) {
                    return Err(SettingsValidationError::new(format!(
                        "{name} must be 7, 30, 90, 365, null, or \"{WITH_HISTORY}\"."
                    )));
                }
            }
        }

        if self.notes_analysis_enabled {
            let endpoint = self.notes_analysis_endpoint.trim();
            if !endpoint.starts_with("http://") && !endpoint.starts_with("https://") {
                return Err(SettingsValidationError::new(
                    "notesAnalysisEndpoint must be an http(s) URL when notes analysis is enabled.",
                ));
            }
            if self.notes_analysis_prompt.trim().is_empty() {
                return Err(SettingsValidationError::new(
                    "notesAnalysisPrompt cannot be empty when notes analysis is enabled.",
                ));
            }
        }

        if self.github_sync_enabled {
            let repo = self.github_repo.trim();
            let mut parts = repo.split('/');
            let owner = parts.next().unwrap_or("");
            let name = parts.next().unwrap_or("");
            let extra = parts.next();
            // A segment is valid only with the allowed chars AND when it isn't a
            // dot-name: "." / ".." or any segment that starts with '.' (e.g.
            // ".git") would otherwise slip through as "owner/.." or "owner/.git".
            let valid_segment = |segment: &str| {
                !segment.is_empty()
                    && segment != "."
                    && segment != ".."
                    && !segment.starts_with('.')
                    && segment
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
            };
            let ok = extra.is_none() && valid_segment(owner) && valid_segment(name);
            if !ok {
                return Err(SettingsValidationError::new(
                    "githubRepo must be in \"owner/name\" form when GitHub sync is enabled.",
                ));
            }
        }

        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsValidationError {
    message: String,
}

impl SettingsValidationError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl std::fmt::Display for SettingsValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for SettingsValidationError {}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a new install keeps, deletes and sends without being asked. A
    /// change to any of these is a decision about the user's data, so it
    /// must be made here too.
    #[test]
    fn privacy_retention_and_deletion_defaults() {
        let settings = AppSettings::default();

        assert!(settings.history_enabled);
        assert!(settings.save_audio_clips);
        // Every word is kept; the audio of both goes after a month.
        assert_eq!(
            settings.retention_windows(),
            RetentionWindows {
                dictations: None,
                notes: None,
                dictation_audio: Some(30),
                note_audio: Some(30),
            }
        );
        // Notes go to a model only when asked, and then to this PC.
        assert!(!settings.notes_analysis_enabled);
        assert_eq!(settings.notes_analysis_endpoint, "http://127.0.0.1:1234/v1");
        // Nothing goes to GitHub, and no beta is offered, until asked for.
        assert!(!settings.github_sync_enabled);
        assert!(!settings.github_sync_all_transcripts);
        assert!(!settings.beta_updates);
    }

    #[test]
    fn custom_theme_round_trips_through_json() {
        // The default custom_theme survives a JSON round-trip (camelCase keys),
        // and pre-custom-theme JSON (the field absent) falls back to the
        // slate-like defaults rather than failing to deserialize.
        let settings = AppSettings::default();
        let json = serde_json::to_string(&settings).unwrap();
        let restored: AppSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.custom_theme, settings.custom_theme);
        assert_eq!(restored.custom_theme, CustomTheme::default());

        // Legacy JSON without the customTheme key still loads with the defaults.
        let mut value = serde_json::to_value(AppSettings::default()).unwrap();
        value.as_object_mut().unwrap().remove("customTheme");
        let legacy: AppSettings = serde_json::from_value(value).unwrap();
        assert_eq!(legacy.custom_theme, CustomTheme::default());

        // Legacy JSON with only the original three custom-theme keys (no surface
        // / textMuted) still deserializes, filling the two new fields from their
        // per-field serde defaults.
        let mut value = serde_json::to_value(AppSettings::default()).unwrap();
        value.as_object_mut().unwrap().insert(
            "customTheme".to_string(),
            serde_json::json!({
                "background": "#101010",
                "accent": "#abcdef",
                "text": "#fefefe",
            }),
        );
        let legacy_three: AppSettings = serde_json::from_value(value).unwrap();
        assert_eq!(legacy_three.custom_theme.background, "#101010");
        assert_eq!(legacy_three.custom_theme.accent, "#abcdef");
        assert_eq!(legacy_three.custom_theme.text, "#fefefe");
        assert_eq!(legacy_three.custom_theme.surface, "#151a23");
        assert_eq!(legacy_three.custom_theme.text_muted, "#94a3b8");
    }

    #[test]
    fn github_defaults_off_and_legacy_drive_keys_still_deserialize() {
        // Old DB JSON carrying stale drive_* keys (which no longer exist on the
        // struct) must still load — AppSettings has no deny_unknown_fields, so
        // unknown keys are ignored — and the new github_* fields default
        // off/empty when absent.
        // Start from a serialized default (so all required base fields are
        // present), then graft on the stale drive_* keys an older build wrote.
        let mut json = serde_json::to_value(AppSettings::default()).unwrap();
        let object = json.as_object_mut().unwrap();
        // Remove the new github_* keys so this looks like pre-GitHub JSON.
        object.remove("githubSyncEnabled");
        object.remove("githubRepo");
        object.remove("githubSyncAllTranscripts");
        object.remove("githubAccountLogin");
        // And add the stale drive_* keys that no longer exist on the struct.
        object.insert("driveSyncEnabled".into(), serde_json::json!(true));
        object.insert("driveSyncAllTranscripts".into(), serde_json::json!(true));
        object.insert("driveAccountEmail".into(), serde_json::json!("x@y.com"));
        object.insert("driveOrganizeEnabled".into(), serde_json::json!(true));

        let settings: AppSettings = serde_json::from_value(json).unwrap();
        assert!(!settings.github_sync_enabled);
        assert_eq!(settings.github_repo, "");
        assert!(!settings.github_sync_all_transcripts);
        assert_eq!(settings.github_account_login, "");
    }

    #[test]
    fn legacy_drive_sync_blob_does_not_enable_github_sync() {
        // A realistic pre-GitHub settings blob from the Drive era: it has the old
        // drive_* sync flags ON but none of the new github_* keys. The Drive→
        // GitHub migration must NOT carry that "on" state over — the drive keys
        // don't exist on the struct, so they're ignored, and the github_* fields
        // fall back to their off/empty serde defaults. (Migrating those flags on
        // would silently start pushing to GitHub without consent.)
        let json = serde_json::json!({
            "launchAtStartup": false,
            "minimizeToTray": true,
            "showFloatingPill": true,
            "notificationsEnabled": true,
            "soundsEnabled": true,
            "recordingMode": "both",
            "minRecordingMs": 300,
            "maxRecordingMs": 600000,
            "silenceTrimEnabled": true,
            "selectedMicId": null,
            "selectedModelId": "small.en-q5_1",
            "language": "en",
            "outputMode": "auto_paste",
            "pasteMethod": "clipboard_paste",
            "historyEnabled": true,
            "saveAudioClips": true,
            "historyRetentionDays": 30,
            // Old Drive-era sync flags, both ON.
            "driveSyncEnabled": true,
            "driveSyncAllTranscripts": true,
            "driveAccountEmail": "old@example.com",
            "hotkeys": {
                "holdToTalk": "Ctrl+Win",
                "toggleDictation": "Backquote",
                "pasteLastTranscript": "Ctrl+Alt+V",
                "openDashboard": "Ctrl+Alt+F"
            }
        });

        let settings: AppSettings = serde_json::from_value(json).unwrap();
        assert!(!settings.github_sync_enabled);
        assert!(!settings.github_sync_all_transcripts);
        assert_eq!(settings.github_repo, "");
        assert_eq!(settings.github_account_login, "");
    }

    #[test]
    fn missing_non_defaulted_fields_degrade_to_defaults_instead_of_failing() {
        // R3: a stored blob that omits fields which never carried a per-field
        // serde default (a future rename, a downgrade to an older binary, a
        // hand-edited DB) must still load by degrading those fields to the
        // Default impl — NOT fail the whole deserialize and trip the blunt
        // corrupt-settings reset that discards every customization.
        let mut json = serde_json::to_value(AppSettings::default()).unwrap();
        let object = json.as_object_mut().unwrap();
        // Drop a representative spread of previously-required base fields.
        object.remove("minRecordingMs");
        object.remove("historyRetentionDays");
        object.remove("selectedModelId");
        object.remove("recordingMode");
        object.remove("outputMode");
        object.remove("hotkeys");

        let settings: AppSettings = serde_json::from_value(json).unwrap();
        // Each fell back to its Default impl value (not the bare type default).
        assert_eq!(settings.min_recording_ms, 300);
        assert_eq!(settings.history_retention_days, None);
        assert_eq!(
            settings.selected_model_id,
            Some("small.en-q5_1".to_string())
        );
        assert_eq!(settings.recording_mode, RecordingMode::Both);
        assert_eq!(settings.output_mode, OutputMode::AutoPaste);
        assert_eq!(settings.hotkeys, HotkeySettings::default());
    }

    #[test]
    fn linux_can_use_keys_with_modifiers_and_function_keys() {
        for usable in [
            "Ctrl+Alt+Space",
            "Ctrl+Alt+Backquote",
            "Super+V",
            "F9",
            "f12",
            "Shift+F1",
        ] {
            assert!(!unusable_on_linux(usable), "{usable}");
        }
        for unusable in [
            "Ctrl+Win",
            "Ctrl+Shift",
            "Backquote",
            "`",
            "A",
            "Space",
            "F25",
            "",
        ] {
            assert!(unusable_on_linux(unusable), "{unusable}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_safe_hotkeys_replace_only_the_unusable_binds() {
        let mut hotkeys = HotkeySettings {
            hold_to_talk: "Ctrl+Win".to_string(),
            toggle_dictation: "Backquote".to_string(),
            toggle_dictation_trigger: TriggerEdge::Release,
            paste_last_transcript: "Ctrl+Shift+F7".to_string(),
            ..HotkeySettings::default()
        };
        assert!(hotkeys.make_linux_safe());
        let defaults = HotkeySettings::default();
        assert_eq!(hotkeys.hold_to_talk, defaults.hold_to_talk);
        assert_eq!(hotkeys.toggle_dictation, defaults.toggle_dictation);
        assert_eq!(
            hotkeys.toggle_dictation_trigger,
            defaults.toggle_dictation_trigger
        );
        assert_eq!(hotkeys.paste_last_transcript, "Ctrl+Shift+F7");
        assert!(!hotkeys.make_linux_safe());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_safe_hotkeys_fall_back_to_defaults_on_a_clash() {
        let defaults = HotkeySettings::default();
        // The custom paste bind already uses the default hold-to-talk keys.
        let mut hotkeys = HotkeySettings {
            hold_to_talk: "Ctrl+Win".to_string(),
            paste_last_transcript: defaults.hold_to_talk.clone(),
            ..HotkeySettings::default()
        };
        assert!(hotkeys.make_linux_safe());
        assert_eq!(hotkeys, defaults);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_installs_move_off_unusable_hotkeys_once() {
        let mut settings = AppSettings {
            defaults_version: 5,
            hotkeys: HotkeySettings {
                hold_to_talk: "Ctrl+Win".to_string(),
                toggle_dictation: "Backquote".to_string(),
                ..HotkeySettings::default()
            },
            ..AppSettings::default()
        };
        assert!(settings.migrate_defaults());
        assert_eq!(settings.hotkeys, HotkeySettings::default());
        assert_eq!(settings.defaults_version, CURRENT_DEFAULTS_VERSION);

        // A later choice is never touched again.
        settings.hotkeys.toggle_dictation = "Backquote".to_string();
        assert!(!settings.migrate_defaults());
        assert_eq!(settings.hotkeys.toggle_dictation, "Backquote");
    }

    #[test]
    fn validates_github_repo_when_sync_enabled() {
        // Enabled + a well-formed slug is OK.
        let mut settings = AppSettings {
            github_sync_enabled: true,
            github_repo: "owner/name".to_string(),
            ..AppSettings::default()
        };
        assert!(settings.validate().is_ok());

        // Enabled + a malformed slug is an error. Includes dot-name segments
        // ("." / ".." / a leading-dot name) which must be rejected even though
        // '.' is otherwise an allowed character.
        for bad in [
            "",
            "bad",
            "a/b/c",
            "/name",
            "owner/",
            "owner/..",
            "owner/.",
            "owner/.git",
            "../name",
            "./name",
        ] {
            settings.github_repo = bad.to_string();
            assert!(
                settings.validate().is_err(),
                "github_repo {bad:?} should be rejected when sync is on"
            );
        }

        // A dot *inside* a segment is still fine (e.g. a repo literally named
        // "my.notes").
        settings.github_repo = "owner/my.notes".to_string();
        assert!(settings.validate().is_ok());

        // Disabled: any junk repo is fine (the rule only fires when enabled).
        settings.github_sync_enabled = false;
        settings.github_repo = "totally bogus".to_string();
        assert!(settings.validate().is_ok());
    }

    #[test]
    fn language_legacy_values_round_trip() {
        // The two values earlier builds ever stored must still deserialize, as
        // the bare strings they always were.
        let auto: Language = serde_json::from_str("\"auto\"").unwrap();
        assert!(auto.is_auto());
        assert_eq!(auto.code(), "auto");

        let en: Language = serde_json::from_str("\"en\"").unwrap();
        assert!(en.is_english());
        assert_eq!(en.code(), "en");

        // And they serialize back to the same bare strings (transparent repr).
        assert_eq!(
            serde_json::to_string(&Language::auto()).unwrap(),
            "\"auto\""
        );
        assert_eq!(
            serde_json::to_string(&Language::english()).unwrap(),
            "\"en\""
        );
    }

    #[test]
    fn language_new_codes_round_trip_and_validate() {
        let es: Language = serde_json::from_str("\"es\"").unwrap();
        assert_eq!(es.code(), "es");
        assert!(es.is_known());
        assert!(!es.is_english());
        assert!(!es.is_auto());

        let mut settings = AppSettings {
            language: es,
            ..AppSettings::default()
        };
        assert!(settings.validate().is_ok());

        // An unknown code is rejected by validation.
        settings.language = Language("zz".to_string());
        assert!(settings.validate().is_err());
    }

    #[test]
    fn translate_to_english_defaults_off_and_is_absent_from_legacy_json() {
        assert!(!AppSettings::default().translate_to_english);

        // Legacy settings JSON never had translateToEnglish; serde default
        // fills it false so existing installs keep the English-only behavior.
        let json = serde_json::json!({
            "launchAtStartup": false,
            "minimizeToTray": true,
            "showFloatingPill": true,
            "notificationsEnabled": true,
            "soundsEnabled": true,
            "recordingMode": "both",
            "minRecordingMs": 300,
            "maxRecordingMs": 600000,
            "silenceTrimEnabled": true,
            "selectedMicId": null,
            "selectedModelId": "small.en-q5_1",
            "language": "en",
            "outputMode": "auto_paste",
            "pasteMethod": "clipboard_paste",
            "historyEnabled": true,
            "saveAudioClips": true,
            "historyRetentionDays": 30,
            "hotkeys": {
                "holdToTalk": "Ctrl+Win",
                "toggleDictation": "Backquote",
                "pasteLastTranscript": "Ctrl+Alt+V",
                "openDashboard": "Ctrl+Alt+F"
            }
        });

        let settings: AppSettings = serde_json::from_value(json).unwrap();
        assert!(!settings.translate_to_english);
        assert!(settings.language.is_english());
    }

    #[test]
    fn gpu_acceleration_defaults_to_auto_and_is_absent_from_legacy_json() {
        assert_eq!(
            AppSettings::default().gpu_acceleration,
            GpuAcceleration::Auto
        );
        assert_eq!(AppSettings::default().gpu_device_index, None);
        // Models stay loaded by default: dictation starts instantly.
        assert!(AppSettings::default().keep_whisper_loaded);
        assert!(AppSettings::default().keep_parakeet_loaded);
        assert!(!GpuAcceleration::Auto.is_off());
        assert!(GpuAcceleration::Off.is_off());

        // Pre-GPU settings JSON lacks both keys; serde fills Auto / None so
        // existing installs transparently start using the GPU.
        let mut json = serde_json::to_value(AppSettings::default()).unwrap();
        let object = json.as_object_mut().unwrap();
        object.remove("gpuAcceleration");
        object.remove("gpuDeviceIndex");
        let settings: AppSettings = serde_json::from_value(json).unwrap();
        assert_eq!(settings.gpu_acceleration, GpuAcceleration::Auto);
        assert_eq!(settings.gpu_device_index, None);

        // Settings saved before the keep-loaded switches keep today's
        // behavior: the model stays loaded.
        let mut json = serde_json::to_value(AppSettings::default()).unwrap();
        let object = json.as_object_mut().unwrap();
        object.remove("keepWhisperLoaded");
        object.remove("keepParakeetLoaded");
        object.remove("unloadModelAfterMinutes");
        let settings: AppSettings = serde_json::from_value(json).unwrap();
        assert!(settings.keep_whisper_loaded && settings.keep_parakeet_loaded);
        // ... and, with the switch off, the minute they always had.
        assert_eq!(settings.unload_model_after_minutes, 1);

        // Round-trips as snake_case.
        assert_eq!(
            serde_json::to_string(&GpuAcceleration::Off).unwrap(),
            "\"off\""
        );
    }

    #[test]
    fn notes_analysis_validation_only_applies_when_enabled() {
        let mut settings = AppSettings {
            notes_analysis_endpoint: "not a url".to_string(),
            ..AppSettings::default()
        };
        assert!(settings.validate().is_ok());

        settings.notes_analysis_enabled = true;
        assert!(settings.validate().is_err());

        settings.notes_analysis_endpoint = "http://127.0.0.1:1234/v1".to_string();
        assert!(settings.validate().is_ok());

        settings.notes_analysis_prompt = "  ".to_string();
        assert!(settings.validate().is_err());
    }

    #[test]
    fn listening_begins_as_its_page_shows_it() {
        // Settings from before the page have none of its keys.
        let mut json = serde_json::to_value(AppSettings::default()).unwrap();
        let object = json.as_object_mut().unwrap();
        for key in [
            "listeningSetUp",
            "listeningAsksWhenAway",
            "listeningStartsWithScribe",
            "listeningMicId",
            "listeningOpenSound",
            "listeningSavesAudio",
            "listeningKeepDays",
            "callsAsk",
        ] {
            // A patch can name only a key that is written.
            assert!(object.remove(key).is_some(), "{key}");
        }
        let mut settings: AppSettings = serde_json::from_value(json).unwrap();
        assert_eq!(settings, AppSettings::default());
        assert!(!settings.listening_set_up);
        assert!(settings.listening_asks_when_away);
        assert!(settings.listening_starts_with_scribe);
        assert_eq!(settings.listening_mic_id, None);
        assert!(settings.listening_open_sound);
        assert!(settings.listening_saves_audio);
        assert_eq!(settings.listening_keep_days, None);
        assert!(!settings.calls_ask);

        settings.listening_keep_days = Some(30);
        assert!(settings.validate().is_ok());
        settings.listening_keep_days = Some(7);
        assert!(settings.validate().is_err());
    }

    #[test]
    fn validates_unload_model_after_choices() {
        for minutes in UNLOAD_MODEL_AFTER_MINUTES {
            let settings = AppSettings {
                unload_model_after_minutes: minutes,
                ..AppSettings::default()
            };
            assert!(settings.validate().is_ok(), "{minutes}");
        }
        for minutes in [0, 2, 60] {
            let settings = AppSettings {
                unload_model_after_minutes: minutes,
                ..AppSettings::default()
            };
            assert!(settings.validate().is_err(), "{minutes}");
        }
    }

    #[test]
    fn validates_history_retention_options() {
        let settings = AppSettings {
            history_retention_days: Some(14),
            ..AppSettings::default()
        };

        assert!(settings.validate().is_err());
    }

    #[test]
    fn validates_notes_retention_options() {
        // Same allowed set as transcripts; an off-list value is rejected.
        let mut settings = AppSettings {
            notes_retention_days: Some(14),
            ..AppSettings::default()
        };
        assert!(settings.validate().is_err());

        for ok in [None, Some(7), Some(30), Some(90), Some(365)] {
            settings.notes_retention_days = ok;
            assert!(settings.validate().is_ok());
        }
    }

    /// Settings stored by a version with no audio timers, with these windows
    /// for the text.
    fn from_before_audio_timers(history: Option<u16>, notes: Option<u16>) -> AppSettings {
        let mut stored = serde_json::to_value(AppSettings {
            history_retention_days: history,
            notes_retention_days: notes,
            ..AppSettings::default()
        })
        .unwrap();
        let fields = stored.as_object_mut().unwrap();
        fields.remove("historyAudioRetentionDays").unwrap();
        fields.remove("notesAudioRetentionDays").unwrap();
        serde_json::from_value(stored).unwrap()
    }

    /// Before the audio had timers, a dictation's went with its text, and a
    /// note's went after the dictations' window, or with the note.
    #[test]
    fn settings_from_before_the_audio_timers_keep_audio_as_long_as_before() {
        for (history, notes, dictation_audio, note_audio) in [
            (Some(30), None, Some(30), Some(30)),
            (Some(365), None, Some(365), Some(365)),
            (None, None, None, None),
            (Some(90), Some(7), Some(90), Some(7)),
            (Some(7), Some(90), Some(7), Some(7)),
            (None, Some(30), None, Some(30)),
        ] {
            let settings = from_before_audio_timers(history, notes);
            assert_eq!(
                settings.retention_windows(),
                RetentionWindows {
                    dictations: history,
                    notes,
                    dictation_audio,
                    note_audio,
                },
                "{history:?} {notes:?}"
            );
        }
        // And they follow a change of that window, as they did.
        let mut settings = from_before_audio_timers(Some(30), None);
        settings.history_retention_days = None;
        assert_eq!(settings.retention_windows().dictation_audio, None);
        assert_eq!(settings.retention_windows().note_audio, None);
    }

    /// Not chosen, forever and a number are three things in the stored
    /// settings, and each comes back as itself. The name is always there, or
    /// no patch could set it.
    #[test]
    fn an_audio_timer_keeps_not_chosen_apart_from_forever() {
        for (audio, stored) in [
            (AudioRetention::WithHistory, serde_json::json!("history")),
            (AudioRetention::Forever, serde_json::Value::Null),
            (AudioRetention::Days(90), serde_json::json!(90)),
        ] {
            let settings = AppSettings {
                history_audio_retention_days: audio,
                notes_audio_retention_days: audio,
                ..AppSettings::default()
            };
            let json = serde_json::to_value(&settings).unwrap();
            assert_eq!(json["historyAudioRetentionDays"], stored);
            assert_eq!(json["notesAudioRetentionDays"], stored);
            assert_eq!(
                serde_json::from_value::<AppSettings>(json).unwrap(),
                settings
            );
        }
        for unknown in [serde_json::json!("later"), serde_json::json!(-1)] {
            assert!(serde_json::from_value::<AudioRetention>(unknown).is_err());
        }
    }

    /// Audio never outlives its text, and the choice for it stays as chosen.
    #[test]
    fn audio_is_never_kept_longer_than_its_text() {
        let mut settings = AppSettings {
            history_retention_days: Some(7),
            notes_retention_days: Some(30),
            history_audio_retention_days: AudioRetention::Days(90),
            notes_audio_retention_days: AudioRetention::Forever,
            ..AppSettings::default()
        };
        let windows = settings.retention_windows();
        assert_eq!(windows.dictation_audio, Some(7));
        assert_eq!(windows.note_audio, Some(30));

        settings.history_retention_days = None;
        settings.notes_retention_days = None;
        let windows = settings.retention_windows();
        assert_eq!(windows.dictation_audio, Some(90), "the choice was kept");
        assert_eq!(windows.note_audio, None);
    }

    /// With the audio windows kept first, a text window that becomes longer
    /// lengthens no audio, and a shorter one for dictations leaves the notes'
    /// audio alone, whatever was stored before.
    #[test]
    fn audio_windows_that_are_kept_do_not_move_with_a_text_window() {
        use AudioRetention::{Days, Forever, WithHistory};
        for (stored, dictation_audio, note_audio) in [
            // From before the timers: both follow the dictations' 30 days.
            ((WithHistory, WithHistory), Some(30), Some(30)),
            // Longer than the text: what is in force is kept.
            ((Days(90), Forever), Some(30), Some(90)),
            ((Days(7), Days(7)), Some(7), Some(7)),
        ] {
            let before = AppSettings {
                history_retention_days: Some(30),
                notes_retention_days: Some(90),
                history_audio_retention_days: stored.0,
                notes_audio_retention_days: stored.1,
                ..AppSettings::default()
            };
            let mut kept = before.clone();
            kept.keep_audio_windows();
            assert_eq!(kept.retention_windows(), before.retention_windows());

            kept.history_retention_days = None;
            kept.notes_retention_days = None;
            let windows = kept.retention_windows();
            assert_eq!(windows.dictation_audio, dictation_audio, "{stored:?}");
            assert_eq!(windows.note_audio, note_audio, "{stored:?}");

            kept.history_retention_days = Some(7);
            assert_eq!(kept.retention_windows().dictation_audio, Some(7));
            assert_eq!(kept.retention_windows().note_audio, note_audio);
        }
    }

    #[test]
    fn validates_audio_retention_options() {
        use AudioRetention::{Days, Forever, WithHistory};
        for (audio, holds) in [
            (Days(7), true),
            (Days(30), true),
            (Days(90), true),
            (Days(365), true),
            (Forever, true),
            (WithHistory, true),
            (Days(14), false),
            (Days(0), false),
        ] {
            for settings in [
                AppSettings {
                    history_audio_retention_days: audio,
                    ..AppSettings::default()
                },
                AppSettings {
                    notes_audio_retention_days: audio,
                    ..AppSettings::default()
                },
            ] {
                assert_eq!(settings.validate().is_ok(), holds, "{audio:?}");
            }
        }
    }

    #[test]
    fn filler_suppression_defaults_off_with_a_safe_word_list() {
        let settings = AppSettings::default();
        assert!(!settings.filler_suppression_enabled);
        assert_eq!(settings.filler_pause_threshold_ms, 300);
        assert!(settings.filler_words.contains(&"um".to_string()));
        assert!(settings.filler_words.contains(&"uh".to_string()));
        // Risky words are NOT shipped by default; the user opts in.
        assert!(!settings.filler_words.contains(&"like".to_string()));
        assert!(!settings.filler_words.contains(&"so".to_string()));
    }

    #[test]
    fn validates_filler_pause_threshold_range() {
        let mut settings = AppSettings {
            filler_pause_threshold_ms: 99,
            ..AppSettings::default()
        };
        assert!(settings.validate().is_err());
        settings.filler_pause_threshold_ms = 100;
        assert!(settings.validate().is_ok());
        settings.filler_pause_threshold_ms = 1_500;
        assert!(settings.validate().is_ok());
        settings.filler_pause_threshold_ms = 1_501;
        assert!(settings.validate().is_err());
    }

    #[test]
    fn validates_recording_ceiling_range() {
        let mut settings = AppSettings {
            recording_ceiling_ms: 59_999,
            ..AppSettings::default()
        };
        assert!(settings.validate().is_err());
        settings.recording_ceiling_ms = 60_000;
        assert!(settings.validate().is_ok());
        settings.recording_ceiling_ms = 3_600_000;
        assert!(settings.validate().is_ok());
        settings.recording_ceiling_ms = 3_600_001;
        assert!(settings.validate().is_err());

        // The long-recording point may sit past the ceiling (it then never
        // comes into play): old installs with a long custom maximum must
        // still save.
        settings.recording_ceiling_ms = 600_000;
        settings.max_recording_ms = 7_200_000;
        assert!(settings.validate().is_ok());
    }

    #[test]
    fn validates_silence_auto_stop_ms_range() {
        let mut settings = AppSettings {
            silence_auto_stop_ms: 499,
            ..AppSettings::default()
        };
        assert!(settings.validate().is_err());

        settings.silence_auto_stop_ms = 500;
        assert!(settings.validate().is_ok());

        settings.silence_auto_stop_ms = 300_000;
        assert!(settings.validate().is_ok());

        settings.silence_auto_stop_ms = 300_001;
        assert!(settings.validate().is_err());
    }

    #[test]
    fn validates_segment_pause_and_max_ranges() {
        // Pause threshold: 200..=10000 ms.
        let mut settings = AppSettings {
            segment_pause_ms: 199,
            ..AppSettings::default()
        };
        assert!(settings.validate().is_err());
        settings.segment_pause_ms = 200;
        assert!(settings.validate().is_ok());
        settings.segment_pause_ms = 10_000;
        assert!(settings.validate().is_ok());
        settings.segment_pause_ms = 10_001;
        assert!(settings.validate().is_err());
        settings.segment_pause_ms = default_segment_pause_ms();

        // Max segment length is clamped to Whisper's safe window: 10000..=25000.
        settings.segment_max_ms = 9_999;
        assert!(settings.validate().is_err());
        settings.segment_max_ms = 10_000;
        assert!(settings.validate().is_ok());
        settings.segment_max_ms = 25_000;
        assert!(settings.validate().is_ok());
        settings.segment_max_ms = 25_001;
        assert!(settings.validate().is_err());
    }

    #[test]
    fn migrates_direct_insert_paste_to_clipboard_once() {
        let mut settings = AppSettings {
            defaults_version: 4,
            paste_method: PasteMethod::DirectInsert,
            ..AppSettings::default()
        };

        assert!(settings.migrate_defaults());
        assert_eq!(settings.paste_method, PasteMethod::ClipboardPaste);
        assert_eq!(settings.defaults_version, CURRENT_DEFAULTS_VERSION);
    }

    #[test]
    fn does_not_override_deliberate_type_it_out_after_migration() {
        // A user who deliberately picks "Type it out" after the v5 migration
        // (defaults_version already current) is never flipped back.
        let mut settings = AppSettings {
            paste_method: PasteMethod::DirectInsert,
            ..AppSettings::default()
        };

        assert!(!settings.migrate_defaults());
        assert_eq!(settings.paste_method, PasteMethod::DirectInsert);
    }

    #[test]
    fn migrates_save_only_default_to_auto_paste_once() {
        let mut settings = AppSettings {
            defaults_version: 0,
            output_mode: OutputMode::SaveOnly,
            ..AppSettings::default()
        };

        assert!(settings.migrate_defaults());
        assert_eq!(settings.output_mode, OutputMode::AutoPaste);
        assert_eq!(settings.defaults_version, CURRENT_DEFAULTS_VERSION);

        // Already migrated: never runs again.
        assert!(!settings.migrate_defaults());
    }

    #[test]
    fn migrates_auto_stop_to_enabled_with_60s_threshold() {
        let mut settings = AppSettings {
            defaults_version: 1,
            silence_auto_stop_enabled: false,
            silence_auto_stop_ms: 5_000,
            ..AppSettings::default()
        };

        assert!(settings.migrate_defaults());
        assert!(settings.silence_auto_stop_enabled);
        assert_eq!(settings.silence_auto_stop_ms, 60_000);
        assert_eq!(settings.defaults_version, CURRENT_DEFAULTS_VERSION);

        // Disabling after migration sticks.
        settings.silence_auto_stop_enabled = false;
        assert!(!settings.migrate_defaults());
        assert!(!settings.silence_auto_stop_enabled);
    }

    #[test]
    fn migrates_v3_defaults_to_v4_once() {
        let mut settings = AppSettings {
            defaults_version: 3,
            max_recording_ms: 180_000,
            silence_auto_stop_enabled: false,
            silence_auto_stop_ms: 5_000,
            save_audio_clips: false,
            hotkeys: HotkeySettings {
                hold_to_talk: "Ctrl+Win".to_string(),
                toggle_dictation: "Backquote".to_string(),
                paste_last_transcript: "Ctrl+Shift+V".to_string(),
                open_dashboard: "Ctrl+Alt+V".to_string(),
                ..Default::default()
            },
            ..AppSettings::default()
        };

        assert!(settings.migrate_defaults());
        assert_eq!(settings.max_recording_ms, 600_000);
        assert!(settings.silence_auto_stop_enabled);
        assert_eq!(settings.silence_auto_stop_ms, 60_000);
        assert!(settings.save_audio_clips);
        assert_eq!(settings.hotkeys, HotkeySettings::default());
        assert_eq!(settings.defaults_version, CURRENT_DEFAULTS_VERSION);
    }

    #[test]
    fn v4_does_not_touch_customized_duration_or_hotkeys() {
        let mut settings = AppSettings {
            defaults_version: 3,
            max_recording_ms: 240_000,
            silence_auto_stop_ms: 10_000,
            hotkeys: HotkeySettings {
                hold_to_talk: "Ctrl+Win".to_string(),
                toggle_dictation: "F9".to_string(),
                paste_last_transcript: "Ctrl+Shift+V".to_string(),
                open_dashboard: "Ctrl+Alt+V".to_string(),
                ..Default::default()
            },
            ..AppSettings::default()
        };

        assert!(settings.migrate_defaults());
        assert_eq!(settings.max_recording_ms, 240_000);
        assert_eq!(settings.silence_auto_stop_ms, 10_000);
        assert_eq!(settings.hotkeys.toggle_dictation, "F9");
        assert_eq!(settings.hotkeys.paste_last_transcript, "Ctrl+Shift+V");
    }

    #[test]
    fn does_not_migrate_non_default_output_mode() {
        let mut settings = AppSettings {
            defaults_version: 0,
            output_mode: OutputMode::CopyClipboard,
            ..AppSettings::default()
        };

        assert!(settings.migrate_defaults());
        assert_eq!(settings.output_mode, OutputMode::CopyClipboard);
        assert_eq!(settings.defaults_version, CURRENT_DEFAULTS_VERSION);
    }

    #[test]
    fn legacy_settings_json_gains_new_field_defaults() {
        // Pre-versioning settings JSON: no defaultsVersion,
        // silenceAutoStop*, or vocabularyPrompt fields.
        let json = serde_json::json!({
            "launchAtStartup": false,
            "minimizeToTray": true,
            "showFloatingPill": true,
            "notificationsEnabled": true,
            "soundsEnabled": true,
            "recordingMode": "both",
            "minRecordingMs": 300,
            "maxRecordingMs": 180000,
            "silenceTrimEnabled": true,
            "selectedMicId": null,
            "selectedModelId": "small.en-q5_1",
            "language": "en",
            "outputMode": "save_only",
            "pasteMethod": "direct_insert",
            "historyEnabled": true,
            "saveAudioClips": false,
            "historyRetentionDays": 30,
            "hotkeys": {
                "holdToTalk": "Ctrl+Shift",
                "toggleDictation": "Backquote",
                "pasteLastTranscript": "Ctrl+Alt+V",
                "openDashboard": "Ctrl+Alt+D"
            }
        });

        let settings: AppSettings = serde_json::from_value(json).unwrap();

        // The struct's own default must not shadow the field's: a missing
        // version reads as 0, so `migrate_defaults` runs on those installs.
        assert_eq!(settings.defaults_version, 0);
        assert!(settings.silence_auto_stop_enabled);
        assert_eq!(settings.silence_auto_stop_ms, 60_000);
        // Absent from settings saved before the safety ceiling existed.
        assert_eq!(settings.recording_ceiling_ms, 1_800_000);
        assert!(settings.incremental_transcription_enabled);
        assert_eq!(settings.vocabulary_prompt, "");
        // Absent from this legacy JSON; #[serde(default)] fills it as empty.
        assert!(settings.text_replacements.is_empty());
        // The new field is absent from this legacy JSON, so #[serde(default)]
        // must fill it in as false rather than failing to deserialize.
        assert!(!settings.developer_settings_enabled);
        // Settings saved before the beta channel stay on the stable feed.
        assert!(!settings.beta_updates);
        // `theme` is absent from this legacy JSON; the serde default fills it
        // with "midnight" so existing installs keep the historical look.
        assert_eq!(settings.theme, "midnight");
        assert!(!settings.dev_hotkeys_seeded);
        // Absent from this legacy JSON, so the serde defaults fill them in.
        assert_eq!(settings.pill_color_normal, "#fbbf24");
        assert_eq!(settings.pill_color_note, "#38bdf8");
        assert_eq!(settings.output_mode, OutputMode::SaveOnly);
        assert_eq!(
            settings.pill_display_mode,
            PillDisplayMode::VisualizerWithText
        );
        // Trigger fields are absent from this legacy hotkeys JSON, so the serde
        // defaults preserve today's behavior: toggle on release (note chord),
        // paste/dashboard on press.
        assert_eq!(
            settings.hotkeys.toggle_dictation_trigger,
            TriggerEdge::Release
        );
        assert_eq!(
            settings.hotkeys.paste_last_transcript_trigger,
            TriggerEdge::Press
        );
        assert_eq!(settings.hotkeys.open_dashboard_trigger, TriggerEdge::Press);
    }

    #[test]
    fn explicit_triggers_round_trip_through_json() {
        let mut settings = AppSettings::default();
        settings.hotkeys.toggle_dictation_trigger = TriggerEdge::Press;
        settings.hotkeys.paste_last_transcript_trigger = TriggerEdge::Release;

        let json = serde_json::to_string(&settings).unwrap();
        // snake_case rename: enum variants serialize lowercase.
        assert!(json.contains("\"toggleDictationTrigger\":\"press\""));
        assert!(json.contains("\"pasteLastTranscriptTrigger\":\"release\""));

        let restored: AppSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(
            restored.hotkeys.toggle_dictation_trigger,
            TriggerEdge::Press
        );
        assert_eq!(
            restored.hotkeys.paste_last_transcript_trigger,
            TriggerEdge::Release
        );
        assert_eq!(restored.hotkeys.open_dashboard_trigger, TriggerEdge::Press);
    }

    #[test]
    fn paste_method_serializes_with_new_name() {
        let json = serde_json::to_string(&PasteMethod::ClipboardPaste).unwrap();
        assert_eq!(json, "\"clipboard_paste\"");

        let json = serde_json::to_string(&PasteMethod::DirectInsert).unwrap();
        assert_eq!(json, "\"direct_insert\"");
    }

    #[test]
    fn paste_method_accepts_legacy_clipboard_restore_alias() {
        // Settings stored before the ClipboardRestore -> ClipboardPaste rename
        // must still deserialize so existing installs are not broken.
        let legacy: PasteMethod = serde_json::from_str("\"clipboard_restore\"").unwrap();
        assert_eq!(legacy, PasteMethod::ClipboardPaste);

        let current: PasteMethod = serde_json::from_str("\"clipboard_paste\"").unwrap();
        assert_eq!(current, PasteMethod::ClipboardPaste);
    }

    /// Settings from before Paste Last Audio and Paste Last Note have not
    /// decided on their shortcuts; one that was taken away stays apart from it.
    #[test]
    fn the_new_paste_keys_are_undecided_until_scribe_gives_them() {
        let mut stored = serde_json::to_value(HotkeySettings::default()).unwrap();
        let fields = stored.as_object_mut().unwrap();
        for name in ["pasteLastAudio", "pasteLastNote"] {
            assert_eq!(fields.remove(name), Some(serde_json::Value::Null));
            assert!(fields.remove(&format!("{name}Trigger")).is_some());
        }
        let mut hotkeys: HotkeySettings = serde_json::from_value(stored).unwrap();
        assert_eq!(hotkeys, HotkeySettings::default());
        assert_eq!(hotkeys.paste_last_note, None);
        assert_eq!(hotkeys.paste_last_note_trigger, TriggerEdge::Press);

        hotkeys.paste_last_note = Some(String::new());
        let stored = serde_json::to_string(&hotkeys).unwrap();
        let read: HotkeySettings = serde_json::from_str(&stored).unwrap();
        assert_eq!(read.paste_last_note.as_deref(), Some(""));
    }

    /// Undecided keys of all-day listening are not written down at all, so a
    /// Scribe without it stores what it did before they existed.
    #[test]
    fn the_listening_keys_are_stored_only_once_decided() {
        let named = |hotkeys: &HotkeySettings| {
            let stored = serde_json::to_string(hotkeys).unwrap();
            assert_eq!(
                &serde_json::from_str::<HotkeySettings>(&stored).unwrap(),
                hotkeys
            );
            ["toggleListening", "deleteLastMinutes"].map(|name| stored.matches(name).count())
        };
        for mut hotkeys in [HotkeySettings::default(), HotkeySettings::dev_defaults()] {
            assert_eq!(named(&hotkeys), [0, 0]);
            hotkeys.toggle_listening = Some("Ctrl+Alt+L".into());
            hotkeys.delete_last_minutes = Some(String::new());
            assert_eq!(named(&hotkeys), [1, 1]);
            hotkeys.toggle_listening_trigger = TriggerEdge::Release;
            assert_eq!(named(&hotkeys), [2, 1]);
        }
    }

    #[test]
    fn default_hotkeys_avoid_windows_reserved_shortcuts() {
        let hotkeys = HotkeySettings::default();

        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            assert_eq!(hotkeys.hold_to_talk, "Ctrl+Win");
            assert_eq!(hotkeys.toggle_dictation, "Backquote");
            assert_eq!(hotkeys.toggle_dictation_trigger, TriggerEdge::Release);
        }
        #[cfg(target_os = "linux")]
        {
            assert_eq!(hotkeys.hold_to_talk, "Ctrl+Alt+Space");
            assert_eq!(hotkeys.toggle_dictation, "Ctrl+Alt+Backquote");
            assert_eq!(hotkeys.toggle_dictation_trigger, TriggerEdge::Press);
        }
        #[cfg(target_os = "macos")]
        {
            assert_eq!(hotkeys.hold_to_talk, "Ctrl+Alt+Z");
            assert_eq!(hotkeys.toggle_dictation, "Ctrl+Alt+Backquote");
            assert_eq!(hotkeys.toggle_dictation_trigger, TriggerEdge::Press);
        }
        assert_eq!(hotkeys.paste_last_transcript, "Ctrl+Alt+V");
        assert_eq!(hotkeys.open_dashboard, "Ctrl+Alt+F");
    }

    #[test]
    fn migrates_v2_default_hotkeys_to_v3_once() {
        let mut settings = AppSettings {
            defaults_version: 2,
            hotkeys: HotkeySettings {
                hold_to_talk: "Ctrl+Shift".to_string(),
                toggle_dictation: "Backquote".to_string(),
                paste_last_transcript: "Ctrl+Alt+V".to_string(),
                open_dashboard: "Ctrl+Alt+D".to_string(),
                ..Default::default()
            },
            ..AppSettings::default()
        };

        assert!(settings.migrate_defaults());
        assert_eq!(settings.hotkeys, HotkeySettings::default());
        assert_eq!(settings.defaults_version, CURRENT_DEFAULTS_VERSION);
    }

    #[test]
    fn does_not_migrate_customized_hotkeys_to_v3() {
        let mut settings = AppSettings {
            defaults_version: 2,
            hotkeys: HotkeySettings {
                hold_to_talk: "Ctrl+Shift".to_string(),
                toggle_dictation: "F9".to_string(),
                paste_last_transcript: "Ctrl+Alt+V".to_string(),
                open_dashboard: "Ctrl+Alt+D".to_string(),
                ..Default::default()
            },
            ..AppSettings::default()
        };

        assert!(settings.migrate_defaults());
        assert_eq!(settings.hotkeys.toggle_dictation, "F9");
        // Linux can't register a modifier-only chord, so v6 moves that one
        // bind (and only it) to the Linux default.
        let hold = if cfg!(target_os = "linux") {
            HotkeySettings::default().hold_to_talk
        } else {
            "Ctrl+Shift".to_string()
        };
        assert_eq!(settings.hotkeys.hold_to_talk, hold);
        assert_eq!(settings.defaults_version, CURRENT_DEFAULTS_VERSION);
    }

    #[test]
    fn migrates_exact_legacy_default_hotkeys() {
        let mut hotkeys = HotkeySettings {
            hold_to_talk: "Ctrl+Win+Space".to_string(),
            toggle_dictation: "Ctrl+Win+D".to_string(),
            paste_last_transcript: "Ctrl+Alt+V".to_string(),
            open_dashboard: "Ctrl+Win+H".to_string(),
            ..Default::default()
        };

        assert!(hotkeys.migrate_legacy_defaults());
        assert_eq!(hotkeys, HotkeySettings::default());
    }

    #[test]
    fn does_not_migrate_customized_hotkeys() {
        let mut hotkeys = HotkeySettings {
            hold_to_talk: "Ctrl+Win+Space".to_string(),
            toggle_dictation: "Ctrl+Win+D".to_string(),
            paste_last_transcript: "Ctrl+Alt+V".to_string(),
            open_dashboard: "Ctrl+Alt+J".to_string(),
            ..Default::default()
        };
        let before = hotkeys.clone();

        assert!(!hotkeys.migrate_legacy_defaults());
        assert_eq!(hotkeys, before);
    }

    #[test]
    fn deleting_from_the_timeline_too_asks_unless_the_user_said_otherwise() {
        use DeleteFromTimelineToo::{Always, Ask, Never};
        let mut value = serde_json::to_value(AppSettings::default()).unwrap();
        assert_eq!(value["deleteFromTimelineToo"], "ask");
        // A file from before there was a choice.
        value
            .as_object_mut()
            .unwrap()
            .remove("deleteFromTimelineToo");
        let old: AppSettings = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(old, AppSettings::default());
        for (name, choice) in [("ask", Ask), ("never", Never), ("always", Always)] {
            value["deleteFromTimelineToo"] = name.into();
            let read: AppSettings = serde_json::from_value(value.clone()).unwrap();
            assert_eq!(read.delete_from_timeline_too, choice);
            assert_eq!(serde_json::to_value(&read).unwrap(), value);
        }
    }

    #[test]
    fn does_not_migrate_current_defaults() {
        let mut hotkeys = HotkeySettings::default();

        assert!(!hotkeys.migrate_legacy_defaults());
        assert_eq!(hotkeys, HotkeySettings::default());
    }
}
