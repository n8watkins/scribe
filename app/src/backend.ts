import { invoke } from "@tauri-apps/api/core";
import { currentPlatform, forPlatform } from "./lib/platform";

export type AppStatus =
  | "Idle"
  | "Recording"
  | "Stopping"
  | "Transcribing"
  | "Pasting"
  | "Ready"
  | "Error"
  | "Paused";

export type AppErrorInfo = {
  code: string;
  message: string;
};

export type AppStateSnapshot = {
  status: AppStatus;
  error: AppErrorInfo | null;
  updatedAt: string;
};

export type RecordingMode = "hold" | "toggle" | "both";
/** Transcription language preference: the Whisper auto-detect sentinel "auto",
 * or a lowercase ISO-639-1 code ("en", "es", "fr", ...). Stored as a bare
 * string, so values written by older English-only builds ("auto"/"en") still
 * load. See SUPPORTED_LANGUAGES for the curated picker set. */
export type Language = string;

/** GPU (Vulkan) acceleration preference. "auto" uses the GPU when a usable
 * Vulkan device is present (with automatic CPU fallback); "off" forces CPU. */
export type GpuAcceleration = "auto" | "off";

/** Auto-detect sentinel value for `AppSettings.language`. */
export const LANGUAGE_AUTO = "auto";

/** Curated [code, label] languages for the picker — a sensible subset of
 * Whisper's ~99 languages. Kept in sync with `SUPPORTED_LANGUAGES` in the Rust
 * `settings.rs`. "auto" (auto-detect) is offered separately in the UI. */
export const SUPPORTED_LANGUAGES: readonly (readonly [string, string])[] = [
  ["en", "English"],
  ["es", "Spanish"],
  ["fr", "French"],
  ["de", "German"],
  ["it", "Italian"],
  ["pt", "Portuguese"],
  ["nl", "Dutch"],
  ["ru", "Russian"],
  ["uk", "Ukrainian"],
  ["pl", "Polish"],
  ["tr", "Turkish"],
  ["sv", "Swedish"],
  ["no", "Norwegian"],
  ["da", "Danish"],
  ["fi", "Finnish"],
  ["cs", "Czech"],
  ["el", "Greek"],
  ["ro", "Romanian"],
  ["hu", "Hungarian"],
  ["ar", "Arabic"],
  ["he", "Hebrew"],
  ["hi", "Hindi"],
  ["id", "Indonesian"],
  ["vi", "Vietnamese"],
  ["th", "Thai"],
  ["ko", "Korean"],
  ["ja", "Japanese"],
  ["zh", "Chinese"],
  ["ca", "Catalan"],
];
export type OutputMode =
  | "save_only"
  | "auto_paste"
  | "copy_clipboard"
  | "copy_and_paste";
// "clipboard_paste" is the current opt-in mode. "clipboard_restore" is its
// legacy name, still accepted by the Rust enum via a serde alias and kept here
// for back-compat (e.g. settings stored before the rename, and the UI's
// not-yet-migrated option list). New code should use "clipboard_paste".
export type PasteMethod =
  | "direct_insert"
  | "clipboard_paste"
  | "clipboard_restore";
export type HistoryRetentionDays = 7 | 30 | 90 | 365 | null;
export type PillDisplayMode = "dot" | "visualizer" | "visualizer_with_text";

/** Which key edge a single-shot bind acts on. Hold-to-Talk has no trigger —
 * it is push-to-talk and uses both edges (press starts, release stops). */
export type TriggerEdge = "press" | "release";

export type HotkeySettings = {
  holdToTalk: string;
  toggleDictation: string;
  pasteLastTranscript: string;
  /** Null until Scribe gave them their keys once, "" for none (cleared, or
   * the keys were not free). */
  pasteLastAudio: string | null;
  pasteLastNote: string | null;
  openDashboard: string;
  discardDictation: string;
  /** Selected-text transform: rewrite the highlighted text with the local LLM
   * per a typed/spoken instruction, replacing it in place. */
  transformSelection: string;
  toggleDictationTrigger: TriggerEdge;
  pasteLastTranscriptTrigger: TriggerEdge;
  pasteLastAudioTrigger: TriggerEdge;
  pasteLastNoteTrigger: TriggerEdge;
  openDashboardTrigger: TriggerEdge;
  discardDictationTrigger: TriggerEdge;
  transformSelectionTrigger: TriggerEdge;
};

/** Deterministic post-transcription replacement: whenever `from` is spoken,
 * Scribe writes `to`. Matched case-insensitively on word boundaries. */
export type TextReplacement = { from: string; to: string };

export type AppSettings = {
  defaultsVersion: number;
  launchAtStartup: boolean;
  minimizeToTray: boolean;
  showFloatingPill: boolean;
  pillDisplayMode: PillDisplayMode;
  dashboardHotkeyToggles: boolean;
  notificationsEnabled: boolean;
  soundsEnabled: boolean;
  developerSettingsEnabled: boolean;
  autoUpdateCheckEnabled: boolean;
  autoInstallUpdates: boolean;
  /** "Get beta versions": update checks also read the beta channel's feed
   * and take a release candidate when it is newer. Off by default. */
  betaUpdates: boolean;
  /** Selected color theme key for the main window (e.g. "midnight", "ocean").
   * Maps to a CSS palette via `data-theme`; "midnight" is the default look.
   * "custom" derives its palette from `customTheme` (see deriveCustomThemeVars). */
  theme: string;
  /** The five core colors of the user-defined "custom" theme. Only used when
   * `theme === "custom"`; the rest of the palette is derived from these. */
  customTheme: {
    background: string;
    surface: string;
    accent: string;
    text: string;
    textMuted: string;
  };
  devHotkeysSeeded: boolean;
  recordingMode: RecordingMode;
  minRecordingMs: number;
  /** Past this length the silence auto-stop also covers hold-to-talk and no
   * longer needs speech first. Never cuts anyone off while talking. */
  maxRecordingMs: number;
  /** Safety ceiling (ms, 60000-3600000): stops even mid-sentence. */
  recordingCeilingMs: number;
  silenceTrimEnabled: boolean;
  silenceAutoStopEnabled: boolean;
  silenceAutoStopMs: number;
  incrementalTranscriptionEnabled: boolean;
  /** When live transcription is on, split a segment after this much silence (a
   * pause). Off = split only at the max length. */
  segmentPauseEnabled: boolean;
  /** Pause length (ms) that splits a segment. Higher = fewer sentence breaks at
   * brief pauses (less stray punctuation), slightly more latency. */
  segmentPauseMs: number;
  /** Max segment length (ms), 10000–25000. Bounded to Whisper's safe window so
   * audio is never truncated. */
  segmentMaxMs: number;
  selectedMicId: string | null;
  selectedModelId: string | null;
  language: Language;
  /** Run Whisper's translate task: emit English for any spoken language.
   * Requires a multilingual model. Defaults false. */
  translateToEnglish: boolean;
  /** GPU (Vulkan) acceleration: "auto" uses the GPU when present (CPU fallback),
   * "off" forces CPU. Defaults "auto". */
  gpuAcceleration: GpuAcceleration;
  /** Pinned Vulkan device index for multi-GPU machines; null = ggml's default
   * device (usually the discrete card). */
  gpuDeviceIndex: number | null;
  /** Keep the Whisper model loaded between dictations (default on). */
  keepWhisperLoaded: boolean;
  /** Keep the Parakeet model loaded between dictations (default on). */
  keepParakeetLoaded: boolean;
  /** With "Keep the speech model loaded" off: minutes after the last
   * dictation before the model is unloaded (1, 5 or 15). Both engines. */
  unloadModelAfterMinutes: UnloadModelAfterMinutes;
  vocabularyPrompt: string;
  textReplacements: TextReplacement[];
  outputMode: OutputMode;
  pasteMethod: PasteMethod;
  historyEnabled: boolean;
  saveAudioClips: boolean;
  historyRetentionDays: HistoryRetentionDays;
  notesRetentionDays: HistoryRetentionDays;
  notesAnalysisEnabled: boolean;
  notesAnalysisPrompt: string;
  notesAnalysisEndpoint: string;
  notesAnalysisModel: string;
  // FILLER: pause-aware filler suppression (deterministic, no LLM).
  fillerSuppressionEnabled: boolean;
  fillerWords: string[];
  fillerPauseThresholdMs: number;
  githubSyncEnabled: boolean;
  githubRepo: string;
  githubSyncAllTranscripts: boolean;
  githubAccountLogin: string;
  hotkeys: HotkeySettings;
  pillX: number | null;
  pillY: number | null;
  pillColorNormal: string;
  pillColorNote: string;
  pillColorBackground: string;
  /** Custom data directory for FUTURE data; null uses the OS app-data dir. */
  dataDir: string | null;
  /** Saved default main-window size (physical pixels); null uses the config default. */
  windowWidth: number | null;
  windowHeight: number | null;
  /** Whether the saved window size is in logical pixels. */
  windowSizeLogical: boolean;
  /** The one-time Small English suggestion was answered. */
  modelSuggestionDismissed: boolean;
  /** All-day listening was set up. Only the native app has it. */
  listeningSetUp: boolean;
  /** It asks whether anybody is still there. Only the native app does. */
  listeningAsksWhenAway: boolean;
};

export type Transcript = {
  id: string;
  text: string;
  createdAt: string;
  durationMs: number | null;
  wordCount: number;
  characterCount: number;
  modelId: string | null;
  language: string | null;
  outputMode: OutputMode | null;
  pasteMethod: PasteMethod | null;
  transcriptionLatencyMs: number | null;
  audioPath: string | null;
  isNote: boolean;
  analysis: string | null;
  analysisModel: string | null;
  analysisCreatedAt: string | null;
  /** When the recording began and ended; null when Scribe doesn't know. */
  startedAt?: string | null;
  stoppedAt?: string | null;
  /** The PC's offset from UTC when the recording began. */
  utcOffsetMinutes?: number | null;
  origin?: "spoken" | "combined" | null;
};

export type TranscriptSearchResult = {
  transcripts: Transcript[];
  total: number;
  limit: number;
  offset: number;
};

export type TranscriptSort = "newest" | "oldest" | "longest";

export type OutputAction =
  | "save_only"
  | "copy_clipboard"
  | "paste"
  | "copy_and_paste";

export type OutputStatus =
  | "completed"
  | "clipboard_restore_failed"
  // Scribe left the text on the clipboard instead of pasting: the user
  // switched apps mid-dictation, or the target runs as administrator.
  | "paste_skipped";

export type ClipboardPreservation =
  // The system clipboard was never read or written (the opt-in keystroke insert).
  | "untouched"
  // The transcript was pasted via a borrowed clipboard, then the user's
  // previous clipboard text was restored (the default paste).
  | "restored_after_paste"
  // The transcript was pasted, but the previous clipboard text could not be
  // restored, so the transcript is still on the clipboard.
  | "restore_failed"
  // The transcript was placed on the clipboard and left there on purpose
  // (Copy and Copy + Paste output modes).
  | "replaced_with_transcript";

export type OutputResult = {
  transcriptId: string;
  action: OutputAction;
  status: OutputStatus;
  outputMode: OutputMode;
  pasteMethod: PasteMethod | null;
  copied: boolean;
  pasted: boolean;
  clipboardRestored: boolean | null;
  clipboardPreservation: ClipboardPreservation;
  clipboardRestoreError: string | null;
  message: string;
};

export type BasicStats = {
  wordsToday: number;
  dictationsToday: number;
  averageWpm: number | null;
  averageTranscriptionLatencyMs: number | null;
  averageRecordingDurationMs: number | null;
  mostUsedModel: string | null;
  totalWordsTranscribed: number;
};

export type ModelStatus =
  | "not_downloaded"
  | "downloading"
  | "downloaded"
  | "selected"
  | "loaded"
  | "failed"
  | "update_available";

export type ModelChecksum = {
  kind: "sha1";
  value: string;
};

export type ModelSource = "app_data" | "external_cache";

export type ModelInfo = {
  id: string;
  name: string;
  filename: string;
  downloadUrl: string;
  diskSizeLabel: string;
  localPath: string | null;
  source: ModelSource | null;
  sizeBytes: number | null;
  status: ModelStatus;
  checksum: ModelChecksum | null;
  selected: boolean;
  downloadedAt: string | null;
  /** Whether the model can transcribe non-English languages (and translate to
   * English). English-only (`.en`) builds are false. */
  multilingual: boolean;
  /** The speech engine the model runs on. */
  engine: EngineKind;
  /** Attribution the model's license asks for (Parakeet: NVIDIA, CC BY 4.0). */
  credit: ModelCredit | null;
};

export type ModelCredit = {
  text: string;
  license: string;
  licenseUrl: string;
  sourceUrl: string;
};

/** NVIDIA Parakeet TDT 0.6B v3, the one Parakeet model in the catalog. */
export const PARAKEET_V3_ID = "parakeet-tdt-0.6b-v3";

/** The 25 European languages Parakeet v3 transcribes; it detects which one
 * is spoken by itself. */
export const PARAKEET_V3_LANGUAGES = [
  "Bulgarian", "Croatian", "Czech", "Danish", "Dutch", "English", "Estonian",
  "Finnish", "French", "German", "Greek", "Hungarian", "Italian", "Latvian",
  "Lithuanian", "Maltese", "Polish", "Portuguese", "Romanian", "Russian",
  "Slovak", "Slovenian", "Spanish", "Swedish", "Ukrainian",
] as const;

export type EngineKind = "whisper" | "parakeet";

/** Whether the active model is in memory: `per_dictation` means this engine
 * can't stay resident on this system and loads for each dictation. */
export type EngineLoadState =
  | "not_loaded"
  | "loading"
  | "loaded"
  | "per_dictation";

/** The choices for "Unload the model after", in minutes. */
export const UNLOAD_MODEL_AFTER_MINUTES = [1, 5, 15] as const;
export type UnloadModelAfterMinutes = (typeof UNLOAD_MODEL_AFTER_MINUTES)[number];

/** The memory an engine process holds, each kind on its own (never added
 * up): `ramBytes` is RAM only it uses (Task Manager's "Memory" column on
 * Windows), `gpuBytes` dedicated graphics card memory (Windows only),
 * `commitBytes` the memory Windows has promised it, in RAM or the page file
 * (Task Manager's "Commit size"; Windows only, not RAM in use). */
export type EngineMemory = {
  ramBytes: number | null;
  gpuBytes: number | null;
  commitBytes: number | null;
};

/** What the active model measured on this machine. */
export type EngineMeasurement = {
  loadMs: number | null;
  memory: EngineMemory | null;
};

/** The active speech model and whether it is loaded (Home, Models, tray). */
export type EngineStatus = {
  engine: EngineKind;
  modelId: string | null;
  modelName: string | null;
  state: EngineLoadState;
  memory: EngineMemory | null;
  keepLoaded: boolean;
  measured: EngineMeasurement | null;
};

export const ENGINE_STATUS_EVENT = "scribe:engine-status";

export function getEngineStatus(): Promise<EngineStatus> {
  return invoke("get_engine_status");
}

export type ModelDownloadProgress = {
  modelId: string;
  bytesDownloaded: number;
  totalBytes: number | null;
  percent: number | null;
  status: ModelStatus;
};

export type MicrophoneInfo = {
  id: string;
  name: string;
  endpointId: string | null;
  isDefault: boolean;
  isSelected: boolean;
  isAvailable: boolean;
};

export type StartRecordingRequest = {
  microphoneId?: string | null;
  maxDurationMs?: number;
  isNote?: boolean;
};

export type RecordingSessionInfo = {
  sessionId: string;
  microphoneId: string;
  microphoneName: string;
  sampleRate: number;
  channels: number;
  startedAt: string;
  /** Hard stop for this recording (the safety ceiling). */
  maxDurationMs: number;
  isTestClip: boolean;
  isNote: boolean;
  // The microphone chosen in Settings isn't connected, so this recording
  // uses the system default instead.
  microphoneFallback: boolean;
};

export type RecordingResultStatus =
  | "completed"
  | "too_short"
  | "cancelled"
  | "timed_out";

export type RecordingResult = {
  sessionId: string;
  status: RecordingResultStatus;
  wavPath: string | null;
  durationMs: number;
  sampleRate: number;
  channels: number;
  bitsPerSample: number;
  bytesWritten: number | null;
  reason: string | null;
  startedAt: string;
  stoppedAt: string;
  isNote: boolean;
  isTransform: boolean;
  // True when the recording ended because the mic was disconnected mid-capture
  // (salvaged + saved to History, never auto-pasted).
  disconnected: boolean;
};

export type AudioLevelEvent = {
  sessionId: string;
  level: number;
  peak: number;
  rms: number;
};

export type RecordingErrorEvent = {
  code: string;
  message: string;
};

export type PartialTranscriptEvent = {
  sessionId: string;
  text: string;
  segments: number;
  finalized: boolean;
};

export type TranscribeFileResult = {
  text: string;
  durationMs: number | null;
  latencyMs: number;
};

export type DictationResult = {
  sessionId: string;
  status: "saved" | "not_saved";
  transcript: Transcript;
  modelId: string;
  durationMs: number;
  transcriptionLatencyMs: number;
};

export type CommandError = {
  code?: string;
  message?: string;
};

export type HotkeyAction =
  | "holdToTalk"
  | "toggleDictation"
  | "pasteLastTranscript"
  | "pasteLastAudio"
  | "pasteLastNote"
  | "openDashboard"
  | "discardDictation"
  | "transformSelection";

export type HotkeyBinding = {
  action: string;
  shortcut: string;
  normalizedShortcut: string | null;
  /** Which key edge this bind acts on, or null for Hold-to-Talk (a hold). */
  trigger: TriggerEdge | null;
  registered: boolean;
  error: string | null;
  /** Why the binding is intentionally off (Transform Selection while Local AI
   * is off); not a registration failure. */
  disabledReason: string | null;
  /** The keys the desktop assigned, when its GlobalShortcuts portal owns
   * the hotkeys (Wayland), as the desktop words them. */
  systemTrigger: string | null;
};

/** What delivers the hotkeys: "native" (Windows, macOS, X11 sessions),
 * "portal" (the desktop's GlobalShortcuts portal on Wayland), or
 * "x11OnWayland" (X11 grabs on a Wayland desktop without that portal, which
 * only fire while an X11 app has focus). */
export type HotkeyBackend = "native" | "portal" | "x11OnWayland";

export type PortalShortcutsState =
  | "starting"
  | "unavailable"
  | "declined"
  | "active";

export type HotkeyStatus = {
  bindings: HotkeyBinding[];
  /** Whether the hold-toggle-key + tap-Q note chord is currently usable. */
  noteChordActive: boolean;
  /** False where the note chord can't work at all (it needs Windows). */
  noteChordSupported: boolean;
  holdReleaseVerificationRequired: boolean;
  backend: HotkeyBackend;
  portalState: PortalShortcutsState | null;
  /** The portal can open the desktop's shortcut settings for Scribe. */
  portalConfigurable: boolean;
  /** Linux: the command a desktop keyboard shortcut runs to control Scribe,
   * without the action (`<command> toggle`). */
  controlCommand: string | null;
};

/** How a dictation reaches the app in front: the system's own input
 * (Windows, macOS), X11 keystrokes, the Wayland RemoteDesktop portal, or
 * nothing, so it is copied. */
export type InsertMethod = "native" | "x11" | "portal" | "copyOnly";

/** Whether pasting into other apps needs a permission, whether it has been
 * given, and how dictations reach other apps right now. */
export type PastePermission = {
  required: boolean;
  granted: boolean;
  /** "accessibility" (macOS, granted in System Settings), "waylandPortal"
   * (Linux on Wayland, granted once in a desktop dialog) or "none". */
  kind: "accessibility" | "waylandPortal" | "none";
  /** The Wayland request was turned down; Scribe copies instead. */
  declined: boolean;
  method: InsertMethod;
};

export type HotkeyRegistrationFailure = {
  action: string;
  shortcut: string;
  message: string;
};

export type HotkeyRegistrationFailedEvent = {
  failures: HotkeyRegistrationFailure[];
};

export type DashboardData = {
  appState: AppStateSnapshot;
  settings: AppSettings;
  lastTranscript: Transcript | null;
  recentTranscripts: Transcript[];
  stats: BasicStats;
};

export async function getDashboardData(limit = 8): Promise<DashboardData> {
  const [appState, settings, lastTranscript, recentTranscripts, stats] =
    await Promise.all([
      getAppState(),
      getSettings(),
      getLastTranscript(),
      listRecentTranscripts({ limit }),
      getBasicStats(),
    ]);

  return { appState, settings, lastTranscript, recentTranscripts, stats };
}

export function getAppState(): Promise<AppStateSnapshot> {
  return invoke("get_app_state");
}

export function getSettings(): Promise<AppSettings> {
  return invoke("get_settings");
}

/** Emitted with the full stored settings after every settings write, from any
 * window or the backend itself. */
export const SETTINGS_CHANGED_EVENT = "scribe:settings-changed";

// Settings writes from this window, chained so they reach the backend in the
// order they were made.
let settingsWrites: Promise<unknown> = Promise.resolve();

/** Saves only the given settings fields and resolves to the stored settings.
 * Send just the fields that changed (see changedSettings): the backend merges
 * them over the stored settings, so other fields keep any newer value another
 * window saved. */
export function updateSettings(
  patch: Partial<AppSettings>,
): Promise<AppSettings> {
  const write = () => invoke<AppSettings>("patch_settings", { patch });
  const result = settingsWrites.then(write, write);
  settingsWrites = result.catch(() => undefined);
  return result;
}

export function getPastePermission(): Promise<PastePermission> {
  return invoke("get_paste_permission");
}

/** Shows the system prompt and opens the settings where the user grants the
 * paste permission (macOS), or the desktop's one-time dialog (Wayland). */
export function requestPastePermission(): Promise<PastePermission> {
  return invoke("request_paste_permission");
}

/** Wayland: shows the desktop's shortcut dialog again after it was
 * cancelled. */
export function bindPortalShortcuts(): Promise<HotkeyStatus> {
  return invoke("bind_portal_shortcuts");
}

/** Wayland: opens the desktop's own settings for Scribe's shortcuts. */
export function configurePortalShortcuts(): Promise<void> {
  return invoke("configure_portal_shortcuts");
}

export function getLastTranscript(): Promise<Transcript | null> {
  return invoke("get_last_transcript");
}

export function clearLastTranscript(): Promise<void> {
  return invoke("clear_last_transcript");
}

export function pasteLastTranscript(): Promise<OutputResult> {
  return invoke("paste_last_transcript");
}

/** The last recording that ended "Nothing heard", kept so it can be transcribed anyway. */
export type NothingHeardRecording = {
  recordedAt: string;
  durationMs: number;
  isNote: boolean;
};

export function nothingHeardRecording(): Promise<NothingHeardRecording | null> {
  return invoke("nothing_heard_recording");
}

/** Transcribes the kept "Nothing heard" recording and saves the text to History. */
export function transcribeNothingHeard(): Promise<DictationResult | null> {
  return invoke("transcribe_nothing_heard");
}

export function copyLastTranscript(): Promise<OutputResult> {
  return invoke("copy_last_transcript");
}

export function pasteTranscript(id: string): Promise<OutputResult> {
  return invoke("paste_transcript", { id });
}

export function copyTranscript(id: string): Promise<OutputResult> {
  return invoke("copy_transcript", { id });
}

/** Selected-text transform: copies whatever text is highlighted in the focused
 * app, rewrites it with the local LLM per `instruction`, and pastes the result
 * back over the selection. Needs an app Scribe can send Ctrl+C to (Windows,
 * macOS, X11 apps on Linux). */
export function transformSelection(
  instruction: string,
): Promise<OutputResult> {
  return invoke("transform_selection", { instruction });
}

export function listRecentTranscripts({
  limit,
}: {
  limit?: number;
} = {}): Promise<Transcript[]> {
  return invoke("list_recent_transcripts", { limit });
}

export function searchTranscripts({
  query,
  notesOnly,
  from,
  to,
  sort,
  limit,
  offset,
}: {
  query?: string;
  notesOnly?: boolean;
  /** Inclusive RFC3339 lower bound on createdAt. */
  from?: string;
  /** Inclusive RFC3339 upper bound on createdAt. */
  to?: string;
  sort?: TranscriptSort;
  limit?: number;
  offset?: number;
} = {}): Promise<TranscriptSearchResult> {
  return invoke("search_transcripts", {
    query,
    notesOnly,
    from,
    to,
    sort,
    limit,
    offset,
  });
}

export function getTranscript(id: string): Promise<Transcript | null> {
  return invoke("get_transcript", { id });
}

export function updateTranscript(id: string, text: string): Promise<Transcript> {
  return invoke("update_transcript", { id, text });
}

/** Returns the saved dictation clip for a transcript as base64 WAV. */
export function getTranscriptAudio(id: string): Promise<string> {
  return invoke("get_transcript_audio", { id });
}

export function deleteTranscript(id: string): Promise<void> {
  return invoke("delete_transcript", { id });
}

export function clearTranscriptHistory(): Promise<void> {
  return invoke("clear_transcript_history");
}

/** Deletes only notes (is_note=1); leaves dictation transcripts intact. */
export function clearNotes(): Promise<void> {
  return invoke("clear_notes");
}

/** Loads the given transcripts (oldest-first) and joins their text with
 * `separator` (default "\n\n"). Ids that don't resolve are skipped. */
export function combineTranscripts(
  ids: string[],
  separator?: string,
): Promise<string> {
  return invoke("combine_transcripts", { ids, separator });
}

/** Saves `text` as a new history entry and the Last Transcript Buffer;
 * returns the saved transcript. */
export function saveCombinedTranscript(text: string): Promise<Transcript> {
  return invoke("save_combined_transcript", { text });
}

/** Writes a transcript to a temp .txt file and opens it in the OS default app. */
export function openTranscriptExternally(id: string): Promise<void> {
  return invoke("open_transcript_externally", { id });
}

export function getBasicStats(): Promise<BasicStats> {
  return invoke("get_basic_stats");
}

export function refreshBasicStats(): Promise<BasicStats> {
  return invoke("refresh_basic_stats");
}

export function listModels(): Promise<ModelInfo[]> {
  return invoke("list_models");
}

export function downloadModel(modelId: string): Promise<ModelInfo> {
  return invoke("download_model", { modelId });
}

export function cancelModelDownload(modelId: string): Promise<void> {
  return invoke("cancel_model_download", { modelId });
}

export function retryModelDownload(modelId: string): Promise<ModelInfo> {
  return invoke("retry_model_download", { modelId });
}

export function deleteModel(modelId: string): Promise<ModelInfo> {
  return invoke("delete_model", { modelId });
}

export function selectModel(modelId: string): Promise<ModelInfo> {
  return invoke("select_model", { modelId });
}

export function listMicrophones(): Promise<MicrophoneInfo[]> {
  return invoke("list_microphones");
}

export function startRecording(
  request?: StartRecordingRequest,
): Promise<RecordingSessionInfo> {
  return invoke("start_recording", { request });
}

/** Stops the dictation and transcribes it, the same way the hotkeys and the
 * tray do. Resolves once the text is out; the result itself arrives through
 * the dictation events. A stop while nothing is recording does nothing. */
export function stopDictation(): Promise<void> {
  return invoke("stop_dictation");
}

/** Shows or hides the floating pill (called from the pill's own window)
 * without activating it, so the app being dictated into keeps the
 * foreground: on Windows a plain `show()` activates the window, and a game in
 * full screen minimizes when it loses activation (src-tauri/src/pill_window.rs). */
export function setPillVisible(visible: boolean): Promise<void> {
  return invoke("set_pill_visible", { visible });
}

export function cancelRecording(): Promise<void> {
  return invoke("cancel_recording");
}

export function recordTestClip(durationMs?: number): Promise<RecordingResult> {
  return invoke("record_test_clip", { durationMs });
}

export function getTestClipAudio(): Promise<string> {
  return invoke("get_test_clip_audio");
}

export function openDataFolder(): Promise<void> {
  return invoke("open_data_folder");
}

export function openModelsFolder(): Promise<void> {
  return invoke("open_models_folder");
}

/** Opens the folder holding Scribe's rotating local log files, so the user can
 * find them to attach to a bug report. */
export function openLogsFolder(): Promise<void> {
  return invoke("open_logs_folder");
}

/** The current effective data directory (custom when set, else the OS app-data
 * dir) as a display string. */
export function getDataDir(): Promise<string> {
  return invoke("get_data_dir");
}

/** The OS log directory where Scribe writes its rotating log files. */
export function getLogsDir(): Promise<string> {
  return invoke("get_logs_dir");
}

/** Opens the folder holding audio from dictations whose transcription failed,
 * so the user can recover the recording from disk. */
export function openFailedRecordingsFolder(): Promise<void> {
  return invoke("open_failed_recordings_folder");
}

/** The folder where audio is kept when a transcription fails (the `failed/`
 * quarantine subfolder of the app-data dir). */
export function getFailedRecordingsDir(): Promise<string> {
  return invoke("get_failed_recordings_dir");
}

/** Opens a native folder picker for the data directory; resolves to the chosen
 * absolute path, or null when the user cancels. Persist the choice with
 * updateSettings({ dataDir }). */
export function pickDataDir(): Promise<string | null> {
  return invoke("pick_data_dir");
}

/** Reads the main window's current size and saves it as the default; returns
 * the updated settings. */
export function saveWindowSize(): Promise<AppSettings> {
  return invoke("save_window_size");
}

/** Transcribes an existing audio/video file; long files can take minutes. */
export function transcribeFile(path: string): Promise<TranscribeFileResult> {
  return invoke("transcribe_file", { path });
}

/** Writes text to `<source>.txt` next to the source file; returns the path written. */
export function saveTextFile(path: string, text: string): Promise<string> {
  return invoke("save_text_file", { path, text });
}

export type UpdateCheckResult = {
  currentVersion: string;
  latestVersion: string;
  updateAvailable: boolean;
  releaseUrl: string;
  /** The release notes of the available update (the GitHub release body),
   * when the update feed carries them. */
  releaseNotes?: string | null;
};

/** The running version when its "What's new" card has not been dismissed. */
export function whatsNewPending(): Promise<string | null> {
  return invoke("whats_new_pending");
}

/** Remembers that the "What's new" card for `version` was dismissed. */
export function dismissWhatsNew(version: string): Promise<void> {
  return invoke("dismiss_whats_new", { version });
}

/** Whether the "Scribe for macOS and Linux is paused" notice should show:
 * on macOS and Linux until it was closed once, never on Windows. */
export function platformPausedNoticePending(): Promise<boolean> {
  return invoke("platform_paused_notice_pending");
}

/** Remembers that the paused notice was closed. */
export function dismissPlatformPausedNotice(): Promise<void> {
  return invoke("dismiss_platform_paused_notice");
}

/** Runs the notes-analysis prompt over a transcript via the configured
 * local LLM server; returns the transcript with its stored analysis. */
export function analyzeNote(transcriptId: string): Promise<Transcript> {
  return invoke("analyze_note", { transcriptId });
}

export type LlmStatus = {
  reachable: boolean;
  endpoint: string;
  models: string[];
  error: string | null;
};

/** Probes the local LLM (notes analysis) server. Pass an endpoint to test a
 * typed-but-unsaved value; omit it to use the saved one. A down server comes
 * back as `reachable: false`, not a rejection. */
export function llmStatus(endpoint?: string): Promise<LlmStatus> {
  return invoke("llm_status", { endpoint });
}

/** A Vulkan GPU detected by whisper.cpp's ggml backend. */
export type VulkanDevice = {
  /** ggml device index — the value pinned via GGML_VK_VISIBLE_DEVICES. */
  index: number;
  name: string;
  /** Integrated GPU (shares system memory). Used to recommend the discrete card. */
  integrated: boolean;
};

export type GpuProbe = {
  /** At least one Vulkan device was detected. */
  available: boolean;
  devices: VulkanDevice[];
  /** The probe actually ran (model present + binary resolved). When false the UI
   * shows "couldn't detect" rather than "no GPU". */
  probed: boolean;
  /** Index the UI should suggest pinning (first discrete device), or null. */
  recommendedIndex: number | null;
};

/** Detects the Vulkan GPU(s) available for transcription. Best-effort: returns
 * an empty list (probed:false) on any failure or on non-Windows. */
export function probeGpuDevices(): Promise<GpuProbe> {
  return invoke("probe_gpu_devices");
}

export type GithubStatus = {
  /** Whether this build ships a GitHub OAuth client id (device flow configured). */
  configured: boolean;
  /** Whether an access token is stored in the keyring. */
  connected: boolean;
  /** GitHub login of the connected account, "" when not connected. */
  username: string;
  /** The configured target repo ("owner/name"), "" when unset. */
  repo: string;
};

/** The device-flow code to show the user. `deviceCode` + `intervalSecs` are
 * passed back into githubDevicePoll(). */
export type GithubDeviceCode = {
  deviceCode: string;
  userCode: string;
  verificationUri: string;
  expiresInSecs: number;
  intervalSecs: number;
};

export type GithubSyncReport = {
  syncedNotes: number;
  filesWritten: number;
};

export type GithubSyncActivity = {
  completedAt: string;
  outcome: "success" | "error";
  source: "manual" | "automatic";
  repo: string;
  syncedItems: number;
  filesWritten: number;
  errorCode: string | null;
  errorMessage: string | null;
};

/** Reports whether this build is configured for GitHub sync, the current
 * connection state, the connected username, and the configured repo. */
export function githubStatus(): Promise<GithubStatus> {
  return invoke("github_status");
}

/** Starts the OAuth device flow: opens the verification page and returns the
 * user code to show the user. Does not block on polling. */
export function githubDeviceStart(): Promise<GithubDeviceCode> {
  return invoke("github_device_start");
}

/** Polls until the user authorizes (or the code expires); stores the token in
 * the keyring and returns the updated settings. Long-running. */
export function githubDevicePoll(
  deviceCode: string,
  interval: number,
): Promise<AppSettings> {
  return invoke("github_device_poll", { deviceCode, interval });
}

/** Stops an active device-flow poll and prevents credential persistence. */
export function githubDeviceCancel(deviceCode: string): Promise<void> {
  return invoke("github_device_cancel", { deviceCode });
}

/** Clears the stored GitHub token; returns the updated settings
 * (githubSyncEnabled false). */
export function githubDisconnect(): Promise<AppSettings> {
  return invoke("github_disconnect");
}

/** Backs up notes (and optionally all transcripts) to the configured repo now. */
export function githubSyncNow(): Promise<GithubSyncReport> {
  return invoke("github_sync_now");
}

/** Returns the most recent persisted manual or automatic backup attempt. */
export function githubSyncActivity(): Promise<GithubSyncActivity | null> {
  return invoke("github_sync_activity");
}

/** Which transcripts a local export includes. */
export type ExportScope = "all" | "notes" | "dictation";
/** The file format a local export renders to. */
export type ExportFormat = "markdown" | "csv" | "json";

/** Exports transcripts (by scope) to a local file (in the chosen format) the
 * user picks via a native save dialog. Resolves to the saved absolute path, or
 * null when the user cancels. Purely local — no connected account required. */
export function exportTranscripts(
  scope: ExportScope,
  format: ExportFormat,
): Promise<string | null> {
  return invoke("export_transcripts", { scope, format });
}

export type TranscriptImportPreview = {
  path: string;
  fileName: string;
  total: number;
  notes: number;
  dictations: number;
  conflicts: number;
  audioPathsRemoved: number;
  metadataCorrected: number;
  fingerprint: string;
};

export type TranscriptImportReport = {
  imported: number;
  skipped: number;
  replaced: number;
};

/** Opens and validates a Scribe JSON export without changing local data. */
export function previewTranscriptImport(): Promise<TranscriptImportPreview | null> {
  return invoke("preview_transcript_import");
}

/** Revalidates and atomically restores a previously previewed JSON export. */
export function restoreTranscriptImport(
  path: string,
  replaceExisting: boolean,
  expectedFingerprint: string,
): Promise<TranscriptImportReport> {
  return invoke("restore_transcript_import", {
    path,
    replaceExisting,
    expectedFingerprint,
  });
}

/** A plain-text diagnostics report for bug reports (no transcripts, tokens
 * or personal paths). */
export function collectDiagnostics(): Promise<string> {
  return invoke("collect_diagnostics");
}

/** Shows a system notification (the backend's own, `scribe_desktop::notify`).
 * The caller checks the notifications setting first. */
export function notify(title: string, body: string): Promise<void> {
  return invoke("notify", { title, body });
}

/** Opens an `https` link in the user's browser; the backend refuses any
 * other kind of link. */
export function openLink(url: string): Promise<void> {
  return invoke("open_link", { url });
}

export function openReleasePage(url?: string): Promise<void> {
  return invoke("open_release_page", { url });
}

export function getHotkeyStatus(): Promise<HotkeyStatus> {
  return invoke("get_hotkey_status");
}

export function rebindHotkey(
  action: HotkeyAction,
  shortcut: string,
): Promise<HotkeyStatus> {
  return invoke("rebind_hotkey", { action, shortcut });
}

/** Sets whether a single-shot bind acts on key press or release. Rejected by
 * the backend for Hold-to-Talk, which is push-to-talk. */
export function setHotkeyTrigger(
  action: HotkeyAction,
  trigger: TriggerEdge,
): Promise<HotkeyStatus> {
  return invoke("set_hotkey_trigger", { action, trigger });
}

export function resetHotkeysToDefaults(): Promise<HotkeyStatus> {
  return invoke("reset_hotkeys_to_defaults");
}

/** Switches the Dev flavor's hotkeys to the production (stable) defaults — for
 * running Scribe Dev alone with your real binds. */
export function loadProductionHotkeyDefaults(): Promise<HotkeyStatus> {
  return invoke("load_production_hotkey_defaults");
}

/** Codes of a recording refused because the microphone is muted, blocked,
 * missing or silent (crates/scribe-core/src/mic_check.rs). Scribe already
 * said so (error sound, notification and a `scribe:microphone-off` toast), so
 * callers show nothing more for these. */
const MICROPHONE_OFF_CODES = new Set([
  "microphone_muted",
  "microphone_access_off",
  "microphone_blocked",
  "no_microphone_selected",
  "microphone_silent",
  "microphone_went_silent",
  "microphone_lost",
]);

export function isMicrophoneOffError(error: unknown): boolean {
  if (!error || typeof error !== "object") {
    return false;
  }
  const code = (error as CommandError).code;
  return typeof code === "string" && MICROPHONE_OFF_CODES.has(code);
}

export function commandErrorMessage(error: unknown): string {
  if (error && typeof error === "object") {
    const commandError = error as CommandError;
    if (commandError.code) {
      const mapped = friendlyCommandErrorMessage(commandError.code);
      if (mapped) {
        return mapped;
      }
    }
    if (commandError.message) {
      return commandError.message;
    }
    if (commandError.code) {
      return commandError.code;
    }
  }

  return error instanceof Error ? error.message : String(error);
}

function friendlyCommandErrorMessage(code: string): string | null {
  const whisperCli =
    currentPlatform() === "windows" ? "windows/whisper-cli.exe" : `${currentPlatform()}/whisper-cli`;
  const messages: Record<string, string> = {
    no_microphone_selected:
      "Choose a microphone before recording, or switch back to the default input device.",
    microphone_permission_denied: forPlatform({
      windows:
        "Windows denied microphone access. Enable microphone permission for Scribe in Windows privacy settings.",
      macos:
        "macOS denied microphone access. Allow Scribe under System Settings > Privacy & Security > Microphone.",
      linux:
        "Microphone access was denied. Allow Scribe to use the microphone in your desktop's privacy or sound settings.",
    }),
    microphone_unavailable:
      "The selected microphone is unavailable. Reconnect it or choose another input device.",
    recording_failed:
      "Recording failed. Check the selected microphone, then try again.",
    recording_not_active:
      "No recording is currently active. Start a new dictation first.",
    recording_not_transcribable:
      "This recording cannot be transcribed. Record again and let the capture finish normally.",
    audio_too_short:
      "The recording was too short. Hold the hotkey a little longer and try again.",
    whisper_model_missing:
      "The selected speech model is missing. Re-download the model or choose another downloaded model.",
    missing_whisper_executable:
      `The bundled whisper.cpp executable is missing. Install a build that includes resources/bin/${whisperCli}.`,
    whisper_transcription_failed:
      "Whisper transcription failed. Try again or choose another model.",
    empty_transcript:
      "Whisper returned an empty transcript. The previous Last Transcript Buffer was preserved.",
    model_download_failed:
      "Model download failed. Check your connection and retry the download.",
    model_checksum_mismatch:
      "The downloaded model failed verification. Delete it and retry the download.",
    model_download_in_progress:
      "That model is already downloading. Wait for it to finish or cancel it first.",
    autostart_failed: forPlatform({
      windows:
        "Windows rejected the startup registration, so Launch at startup was not changed. Try again or check Windows startup settings.",
      macos:
        "macOS rejected the login item, so Launch at startup was not changed. Try again or check Login Items in System Settings.",
      linux:
        "Scribe could not write its autostart entry, so Launch at startup was not changed. Check that ~/.config/autostart is writable and try again.",
    }),
    autostart_dev_build:
      "This is a development build, so Launch at startup was not changed. Install Scribe to use it.",
    hotkey_registration_failed:
      "Could not register the hotkey. Another app may be using it; choose a different shortcut.",
    paste_failed:
      "Paste failed. Focus the target app and try again, or switch paste method in Settings.",
    clipboard_restore_failed:
      "The transcript was pasted, but clipboard restore failed. Check your clipboard contents before continuing.",
    app_database_error:
      "Scribe could not access its local database. Restart the app; if it persists, inspect the app data folder.",
    app_data_dir_unavailable:
      currentPlatform() === "windows"
        ? "Scribe could not locate its app data folder. Check Windows profile permissions and restart."
        : "Scribe could not locate its app data folder. Check the permissions on your home folder and restart.",
  };

  return messages[code] ?? null;
}

/** replacements.txt: the replacements in it and lines that couldn't be read. */
export type ReplacementsInfo = {
  path: string;
  rows: TextReplacement[];
  /** 1-based numbers of lines that aren't `heard -> written`. */
  skippedLines: number[];
};

export type AddReplacementsReport = {
  added: number;
  duplicates: number;
  info: ReplacementsInfo;
};

/** Sent with the new contents when replacements.txt changes outside Scribe. */
export const REPLACEMENTS_CHANGED_EVENT = "scribe:replacements-changed";

export function getReplacements(): Promise<ReplacementsInfo> {
  return invoke("get_replacements");
}

/** Appends replacements whose heard phrase isn't in the file yet. */
export function addReplacements(
  rows: TextReplacement[],
): Promise<AddReplacementsReport> {
  return invoke("add_replacements", { rows });
}

/** Removes the first line holding this replacement. */
export function removeReplacement(row: TextReplacement): Promise<ReplacementsInfo> {
  return invoke("remove_replacement", { row });
}

/** Opens replacements.txt in the default text editor. */
export function openReplacementsFile(): Promise<void> {
  return invoke("open_replacements_file");
}
