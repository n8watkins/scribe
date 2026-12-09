import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { getName as getAppName } from "@tauri-apps/api/app";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  activityKey,
  checkForUpdates,
  overlayStateFrom,
  updateInfoFrom,
  updatesInstallInApp,
  useUpdateSnapshot,
} from "./lib/updates";
import { deriveCustomThemeVars } from "./lib/customTheme";
import { transcribedAnywayMessage } from "./lib/nothingHeard";
import { Download, Eraser, Mic, Minus, Square, X } from "lucide-react";
import {
  cancelRecording,
  clearLastTranscript,
  commandErrorMessage,
  copyLastTranscript,
  getDashboardData,
  isMicrophoneOffError,
  listMicrophones,
  listModels,
  pasteLastTranscript,
  startRecording,
  SETTINGS_CHANGED_EVENT,
  stopDictation,
  transcribeNothingHeard,
  updateSettings,
  type AppSettings,
  type AppStateSnapshot,
  type UpdateCheckResult,
  type DashboardData,
  type DictationResult,
  type HotkeyRegistrationFailedEvent,
  type MicrophoneInfo,
  type ModelDownloadProgress,
  type ModelInfo,
  type OutputResult,
  type PartialTranscriptEvent,
  type RecordingResult,
  type RecordingSessionInfo,
  type RecordingErrorEvent,
} from "./backend";
import "./App.css";
import type {
  LoadState,
  SettingsPatch,
  ToastNotice,
  ViewActions,
  ViewName,
} from "./types";
import { canStartRecording, formatHotkey } from "./lib/format";
import { changedSettings, settingsFor } from "./lib/settingsPatch";
import {
  routeToView,
  settingsTabToView,
  visibleNavGroups,
} from "./lib/navigation";
import { ErrorPanel, InlineError, LoadingPanel, Toast } from "./components/feedback";
import { UpdateOverlay } from "./components/UpdateOverlay";
import { DashboardView } from "./views/Dashboard";
import { HotkeysView } from "./views/Hotkeys";
import { AboutView } from "./views/About";
import { DeveloperView } from "./views/Developer";
import {
  AppearancePage,
  DictationPage,
  GeneralPage,
  GitHubBackupPage,
  HistoryPage,
  LocalAiPage,
  MicrophonePage,
  ModelsAndLanguagePage,
  TranscribeFilePage,
  WordsPage,
  YourDataPage,
} from "./views/pages";
import { SettingsSearch } from "./components/SettingsSearch";
import { WhatsNewBanner } from "./components/ReleaseNotes";
import { requestAboutTab } from "./lib/aboutTab";
import scribeIcon from "./assets/scribe-icon.png";

// Dummy colors used only to enumerate the `--scribe-*` keys the custom theme
// owns, so the theme effect can `removeProperty` exactly those when switching
// away from custom (the values are irrelevant — only the key set is read).
const EMPTY_CUSTOM_THEME = {
  background: "#000000",
  surface: "#000000",
  accent: "#000000",
  text: "#000000",
  textMuted: "#000000",
} as const;

/** Custom window title bar (the main window runs with `decorations: false`).
 * The bar itself is the OS drag region (`data-tauri-drag-region`); the three
 * controls drive the native window. Replaces the native chrome so there's no
 * second "Scribe" in the top-left. */
function TitleBar({ isDev }: { isDev: boolean }) {
  const win = getCurrentWindow();
  return (
    <div className="titlebar" data-tauri-drag-region>
      <span className="titlebar-brand" data-tauri-drag-region>
        <img alt="" aria-hidden="true" className="titlebar-mark" src={scribeIcon} />
        Scribe
        {isDev ? <span className="brand-badge">DEV</span> : null}
      </span>
      <div className="window-controls">
        <button
          aria-label="Minimize"
          className="win-ctl"
          onClick={() => void win.minimize()}
          type="button"
        >
          <Minus aria-hidden="true" size={15} />
        </button>
        <button
          aria-label="Maximize"
          className="win-ctl"
          onClick={() => void win.toggleMaximize()}
          type="button"
        >
          <Square aria-hidden="true" size={12} />
        </button>
        <button
          aria-label="Close"
          className="win-ctl win-close"
          onClick={() => void win.close()}
          type="button"
        >
          <X aria-hidden="true" size={16} />
        </button>
      </div>
    </div>
  );
}

// Toast stack limits: at most MAX_TOASTS visible at once — so a later notice
// never instantly clobbers an earlier one the user hasn't read (e.g. the
// mic-disconnect notice immediately followed by the stop notice) — each shown
// for TOAST_DURATION_MS before it auto-dismisses.
const MAX_TOASTS = 2;
// Info/success notices auto-dismiss after TOAST_DURATION_MS; errors linger
// longer (TOAST_ERROR_DURATION_MS) since they often need to be read and acted on.
const TOAST_DURATION_MS = 5000;
const TOAST_ERROR_DURATION_MS = 9000;

// When the mic is unplugged mid-recording the backend salvages + transcribes
// what it captured, which would fire the normal "Transcript ready." and paste
// notices right behind the disconnect notice — three toasts for one event. For
// this window after a disconnect, the routine success/empty notices are
// suppressed so only the single, explanatory disconnect toast shows.
const DISCONNECT_NOTICE_SUPPRESS_MS = 8000;

function App() {
  const [activeView, setActiveView] = useState<ViewName>("Home");
  const [dashboardData, setDashboardData] = useState<DashboardData | null>(
    null,
  );
  const [loadState, setLoadState] = useState<LoadState>("loading");
  const [loadError, setLoadError] = useState<string | null>(null);
  const [saveError, setSaveError] = useState<string | null>(null);
  const [savingSettings, setSavingSettings] = useState(false);
  const [clearingLastTranscript, setClearingLastTranscript] = useState(false);
  const [pastingLastTranscript, setPastingLastTranscript] = useState(false);
  const [copyingLastTranscript, setCopyingLastTranscript] = useState(false);
  const [lastOutput, setLastOutput] = useState<OutputResult | null>(null);
  const [recordingBusy, setRecordingBusy] = useState(false);
  const [microphones, setMicrophones] = useState<MicrophoneInfo[] | null>(null);
  const [models, setModels] = useState<ModelInfo[] | null>(null);
  const [toasts, setToasts] = useState<ToastNotice[]>([]);
  const toastIdRef = useRef(0);
  // Pending toast-dismissal timers, so they can be cleared on unmount.
  const toastTimersRef = useRef<number[]>([]);
  // Epoch (ms) until which routine dictation notices are suppressed because a
  // mic-disconnect just explained the situation in one toast. 0 = not active.
  const suppressRoutineNoticesUntilRef = useRef(0);
  // True once the "your microphone isn't connected" notice has been shown, so
  // it appears once per unplugging rather than on every dictation.
  const micFallbackNoticeShownRef = useRef(false);
  const [isDevFlavor, setIsDevFlavor] = useState(false);
  // The engine checks for updates (at launch, every six hours) and installs
  // them (on launch when "Install updates automatically" is on, never
  // mid-dictation); this window shows its state (lib/updates.ts). Asking for
  // it is also how the start guard learns this window runs.
  const updateSnapshot = useUpdateSnapshot();
  const updateInfo = updateInfoFrom(updateSnapshot);
  // When the last check answered, surfaced in General so the polling is
  // observable (the "last checked" line ticks each cycle).
  const lastUpdateCheck = updateSnapshot?.lastChecked ?? null;
  // The branded update screen, shown while an automatic (launch) install
  // runs or failed; its Continue button dismisses that failure. Compared by
  // content: every state event (a later check, say) is a new object.
  const [dismissedUpdate, setDismissedUpdate] = useState<string | null>(null);
  const updateActivityKey = updateSnapshot
    ? activityKey(updateSnapshot.activity)
    : null;
  const updateOverlay =
    updateSnapshot && updateActivityKey !== dismissedUpdate
      ? overlayStateFrom(updateSnapshot.activity)
      : null;
  // Mirror the auto-update-check setting into a ref so the long-lived focus
  // listener (deps: []) honors the current value without re-subscribing.
  // Defaults to on until settings load (the engine checks the stored setting
  // again).
  const autoUpdateCheckRef = useRef(true);
  autoUpdateCheckRef.current =
    dashboardData?.settings.autoUpdateCheckEnabled ?? true;
  // Whether History is on, for where "Transcribe anyway" says the text went.
  const historyEnabledRef = useRef(true);
  historyEnabledRef.current = dashboardData?.settings.historyEnabled ?? true;
  // The version the "update available" toast was shown for, so it shows
  // once per version the engine announced.
  const toastedUpdateRef = useRef<string | null>(null);

  // The dev flavor labels itself so two running instances are tellable apart.
  useEffect(() => {
    void getAppName()
      .then((name) => setIsDevFlavor(name.includes("Dev")))
      .catch(() => {});
  }, []);
  const [liveTranscript, setLiveTranscript] =
    useState<PartialTranscriptEvent | null>(null);
  const notificationsEnabledRef = useRef(false);

  // The Developer page is opt-in (General -> Developer settings) and sits just
  // before About when on, so the diagnostics stay at the end of the list.
  const developerEnabled =
    dashboardData?.settings.developerSettingsEnabled ?? false;
  const navGroups = visibleNavGroups(developerEnabled);

  useEffect(() => {
    notificationsEnabledRef.current =
      dashboardData?.settings.notificationsEnabled ?? false;
  }, [dashboardData?.settings.notificationsEnabled]);

  // Apply the selected color theme to the document root. The CSS palette is keyed
  // off `[data-theme]` (see App.css). Default to "midnight" — which equals the
  // historical look — so there's no flash before settings load and an unknown or
  // blank stored value still renders the standard theme.
  //
  // The "custom" theme has no static CSS block: its palette is derived from the
  // user's three core colors (see deriveCustomThemeVars) and written as inline
  // `--scribe-*` properties on the root, which override the [data-theme] block.
  // Switching away from custom removes those inline props so the chosen preset's
  // block applies cleanly.
  const customTheme = dashboardData?.settings.customTheme;
  useEffect(() => {
    const theme = dashboardData?.settings.theme || "midnight";
    const root = document.documentElement;
    root.setAttribute("data-theme", theme);

    const style = root.style;
    if (theme === "custom" && customTheme) {
      const vars = deriveCustomThemeVars(customTheme);
      for (const [name, value] of Object.entries(vars)) {
        style.setProperty(name, value);
      }
    } else {
      // Not custom: strip any inline overrides a prior custom selection left, so
      // the preset's [data-theme] block is what actually paints. Removing keys
      // that were never set is a harmless no-op.
      for (const name of Object.keys(deriveCustomThemeVars(EMPTY_CUSTOM_THEME))) {
        style.removeProperty(name);
      }
    }

    // Cache it so the inline bootstrap in index.html can set the theme before
    // first paint on the next launch (no midnight flash for non-default themes).
    try {
      localStorage.setItem("scribe.theme", theme);
    } catch {
      // localStorage may be unavailable; the bootstrap just falls back to midnight.
    }
  }, [dashboardData?.settings.theme, customTheme]);

  // If the Developer panel is turned off while it is the active view, fall back
  // to Home so the user isn't stranded on a now-hidden page.
  useEffect(() => {
    if (activeView === "Developer" && !developerEnabled) {
      setActiveView("Home");
    }
  }, [activeView, developerEnabled]);


  // Read `notificationsEnabled` from a ref (kept in sync above) rather than from
  // settings directly, so toggling notifications doesn't change this callback's
  // identity — otherwise the main event-listener effect (which depends on
  // `showNotice`) would tear down and re-subscribe every listener on each
  // toggle. The callback stays stable for the lifetime of the component.
  // Append a toast to the stack and schedule its own dismissal. The stack is
  // capped at MAX_TOASTS (oldest drops out), so two notices fired back-to-back
  // both stay readable instead of the second replacing the first. Stable
  // (no deps) so it doesn't re-subscribe the event listeners below.
  const dismissToast = useCallback((id: number) => {
    setToasts((prev) => prev.filter((existing) => existing.id !== id));
  }, []);

  const pushToast = useCallback((notice: Omit<ToastNotice, "id">) => {
    const id = (toastIdRef.current += 1);
    setToasts((prev) =>
      [
        // A newer notice with the same action replaces the older one: the
        // action works on the latest thing ("Transcribe anyway" on the last
        // recording), so two buttons would do the same.
        ...prev.filter(
          (existing) =>
            !notice.action || existing.action?.label !== notice.action.label,
        ),
        { ...notice, id },
      ].slice(-MAX_TOASTS),
    );
    // A notice with a button stays until it is used or dismissed: five
    // seconds is too short to reach it, by mouse or by keyboard.
    if (notice.action) {
      return;
    }
    const duration =
      notice.tone === "error" ? TOAST_ERROR_DURATION_MS : TOAST_DURATION_MS;
    const timer = window.setTimeout(() => {
      toastTimersRef.current = toastTimersRef.current.filter((t) => t !== timer);
      setToasts((prev) => prev.filter((existing) => existing.id !== id));
    }, duration);
    toastTimersRef.current.push(timer);
  }, []);

  // Clear any pending toast timers on unmount (no setState after unmount).
  useEffect(() => {
    return () => {
      toastTimersRef.current.forEach((timer) => window.clearTimeout(timer));
      toastTimersRef.current = [];
    };
  }, []);

  const showNotice = useCallback(
    (message: string, tone: ToastNotice["tone"] = "info") => {
      if (!notificationsEnabledRef.current) {
        return;
      }

      pushToast({ message, tone });
    },
    [pushToast],
  );

  const refresh = useCallback(async () => {
    setLoadError(null);
    setLoadState((current) => (current === "ready" ? current : "loading"));

    try {
      const [data, devices, modelList] = await Promise.all([
        getDashboardData(),
        listMicrophones().catch(() => null),
        listModels().catch(() => null),
      ]);
      setDashboardData(data);
      if (devices) {
        setMicrophones(devices);
      }
      if (modelList) {
        setModels(modelList);
      }
      setLoadState("ready");
    } catch (error) {
      setLoadError(commandErrorMessage(error));
      setLoadState("error");
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  // A check whenever the window regains focus, beside the engine's launch
  // check and six-hourly poll. Honors "Automatically check for updates" (the
  // engine checks the stored setting too); manual checks in General still
  // work when it's off. Failures (offline, rate limit) are ignored.
  useEffect(() => {
    const onFocus = () => {
      if (autoUpdateCheckRef.current) {
        void checkForUpdates(true).catch(() => {});
      }
    };
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, []);

  // The in-app toast for a new version, once per version the engine
  // announced (it sends the system notification, which reaches the user in
  // the tray). Update availability is high-signal, so it shows regardless of
  // the in-app notifications setting.
  const announcedVersion = updateSnapshot?.available?.announced
    ? updateSnapshot.available.version
    : null;
  const announcedInApp = updatesInstallInApp(updateSnapshot);
  useEffect(() => {
    if (!announcedVersion || toastedUpdateRef.current === announcedVersion) {
      return;
    }
    toastedUpdateRef.current = announcedVersion;
    pushToast({
      tone: "info",
      message: announcedInApp
        ? `Scribe ${announcedVersion} is available. Open General to install it.`
        : `Scribe ${announcedVersion} is available. Open General to download it.`,
    });
  }, [announcedVersion, announcedInApp, pushToast]);

  useEffect(() => {
    let refreshTimer: number | null = null;
    let disposed = false;
    let unlisteners: Array<() => void> = [];

    const scheduleRefresh = () => {
      if (refreshTimer !== null) {
        window.clearTimeout(refreshTimer);
      }

      refreshTimer = window.setTimeout(() => {
        if (!disposed) {
          void refresh();
        }
      }, 250);
    };

    const setup = async () => {
      unlisteners = await Promise.all([
        listen<AppStateSnapshot>("scribe:app-state", (event) => {
          setDashboardData((current) =>
            current ? { ...current, appState: event.payload } : current,
          );
          if (event.payload.status === "Idle") {
            setLiveTranscript(null);
          }
          scheduleRefresh();
        }),
        // Settings saved by any window (or the backend) replace this copy.
        listen<AppSettings>(SETTINGS_CHANGED_EVENT, (event) => {
          setDashboardData((current) =>
            current ? { ...current, settings: event.payload } : current,
          );
        }),
        listen<RecordingSessionInfo>("audio://recording-started", (event) => {
          setLiveTranscript(null);
          // A fresh recording ends any prior disconnect episode, so its own
          // notices are never suppressed by a stale flag.
          suppressRoutineNoticesUntilRef.current = 0;
          // The start and stop sounds play in the backend (sounds.rs), so they
          // work with no window open.
          if (event.payload.microphoneFallback) {
            if (!micFallbackNoticeShownRef.current) {
              micFallbackNoticeShownRef.current = true;
              pushToast({
                tone: "info",
                message: `Your chosen microphone isn't connected, so Scribe is using ${event.payload.microphoneName}.`,
              });
            }
            return;
          }
          micFallbackNoticeShownRef.current = false;
          showNotice(`Recording with ${event.payload.microphoneName}.`);
        }),
        listen<PartialTranscriptEvent>(
          "scribe:partial-transcript",
          (event) => {
            // The finalized event hands off to the dictation-transcribed
            // flow, which refreshes the Last Transcript Buffer.
            setLiveTranscript(event.payload.finalized ? null : event.payload);
          },
        ),
        listen<RecordingResult>("audio://recording-stopped", (event) => {
          if (event.payload.status === "too_short") {
            showNotice(
              event.payload.reason ??
                "Recording was too short. Hold the hotkey longer and try again.",
              "error",
            );
          }
          scheduleRefresh();
        }),
        listen<RecordingErrorEvent>("audio://recording-error", (event) => {
          // A mid-recording disconnect is followed by salvage transcription +
          // paste, whose routine notices would bury this one. Suppress those for
          // a short window so the disconnect speaks for itself.
          if (event.payload.code === "microphone_unavailable") {
            suppressRoutineNoticesUntilRef.current =
              Date.now() + DISCONNECT_NOTICE_SUPPRESS_MS;
          }
          showNotice(event.payload.message, "error");
          scheduleRefresh();
        }),
        listen<DictationResult>("scribe:dictation-transcribed", () => {
          if (Date.now() >= suppressRoutineNoticesUntilRef.current) {
            showNotice("Transcript ready.", "success");
          }
          scheduleRefresh();
        }),
        listen<ModelDownloadProgress>("model://download-progress", (event) => {
          if (
            event.payload.status === "downloaded" ||
            event.payload.status === "selected"
          ) {
            showNotice("Model downloaded.", "success");
          }
          scheduleRefresh();
        }),
        listen<OutputResult>("scribe:output-completed", (event) => {
          setLastOutput(event.payload);
          if (event.payload.status === "paste_skipped") {
            // The text didn't land where the user expected: always say so.
            // The backend also shows a system notification (output.rs),
            // since the user is in another window.
            pushToast({ tone: "info", message: event.payload.message });
          } else if (Date.now() >= suppressRoutineNoticesUntilRef.current) {
            showNotice(event.payload.message, "success");
          }
          scheduleRefresh();
        }),
        listen<{ message: string }>("scribe:dictation-save-failed", (event) => {
          pushToast({ tone: "error", message: event.payload.message });
          scheduleRefresh();
        }),
        listen<{ message: string; recoverable?: boolean }>("scribe:dictation-empty", (event) => {
          if (event.payload.recoverable) {
            // The audio was kept: always offer to transcribe it anyway, so a
            // quiet word judged "nothing" is never lost. On purpose this
            // skips both the in-app notifications setting and the quiet
            // window after a lost microphone: the notice carries the only
            // way (besides History) to get those words back, and the
            // recording a lost microphone salvaged may hold words said
            // before it went. The stack shows two notices, so it never
            // buries the microphone notice.
            pushToast({
              tone: "info",
              message: event.payload.message,
              action: {
                label: "Transcribe anyway",
                run: () => {
                  transcribeNothingHeard()
                    .then((result) =>
                      pushToast({
                        tone: result ? "success" : "info",
                        message: result
                          ? transcribedAnywayMessage(
                              result.transcript.text,
                              result.transcript.isNote,
                              historyEnabledRef.current,
                            )
                          : "Still nothing heard in that recording.",
                      }),
                    )
                    .catch((error: unknown) =>
                      pushToast({ tone: "error", message: commandErrorMessage(error) }),
                    )
                    .finally(scheduleRefresh);
                },
              },
            });
          } else if (Date.now() >= suppressRoutineNoticesUntilRef.current) {
            showNotice(event.payload.message, "info");
          }
          scheduleRefresh();
        }),
        // The microphone is muted, blocked, missing, sent only silence, or went
        // away mid-recording. The user pressed a key expecting a dictation:
        // always say why (the backend also shows a system notification).
        listen<{ reason: string; message: string }>(
          "scribe:microphone-off",
          (event) => {
            // A microphone lost mid-recording is followed by the salvage
            // transcription, whose routine notices would bury this one.
            if (event.payload.reason === "lost" || event.payload.reason === "silent") {
              suppressRoutineNoticesUntilRef.current =
                Date.now() + DISCONNECT_NOTICE_SUPPRESS_MS;
            }
            pushToast({ tone: "error", message: event.payload.message });
            scheduleRefresh();
          },
        ),
        listen<{ message: string }>("scribe:output-failed", (event) => {
          showNotice(event.payload.message, "error");
          scheduleRefresh();
        }),
        // Voice Transform Selection outcome. The user invoked this by hotkey, so
        // its result is high-signal: toast directly (like hotkey-failure notices)
        // rather than gating on the notifications setting — a silent failure
        // would leave the selection unchanged with no explanation.
        listen<string>("scribe:selection-transformed", () => {
          pushToast({
            tone: "success",
            message: "Selection transformed.",
          });
        }),
        listen<string>("scribe:selection-transform-failed", (event) => {
          pushToast({
            tone: "error",
            message: event.payload || "Couldn't transform the selection.",
          });
        }),
        listen<{ route: string }>("scribe:navigate", (event) => {
          const route = routeToView(event.payload.route);
          if (route) {
            setActiveView(route);
          }
        }),
        listen<HotkeyRegistrationFailedEvent>(
          "scribe:hotkey-registration-failed",
          (event) => {
            const details = event.payload.failures
              .map(
                (failure) =>
                  `${formatHotkey(failure.shortcut)}: ${failure.message}`,
              )
              .join("; ");
            // Always surface hotkey failures, regardless of notification setting.
            pushToast({
              tone: "error",
              message: `Hotkey(s) failed to register: ${details}`,
            });
          },
        ),
      ]);

      if (disposed) {
        unlisteners.forEach((unlisten) => unlisten());
      }
    };

    void setup();

    return () => {
      disposed = true;
      if (refreshTimer !== null) {
        window.clearTimeout(refreshTimer);
      }
      unlisteners.forEach((unlisten) => unlisten());
    };
  }, [refresh, showNotice, pushToast]);

  const persistSettings = useCallback(
    async (patch: SettingsPatch) => {
      if (!dashboardData) {
        return;
      }

      // Send only what changed, so this window never writes back a field
      // another window saved since this copy was taken.
      const changes = changedSettings(dashboardData.settings, patch);
      if (Object.keys(changes).length === 0) {
        return;
      }
      const previousValues = settingsFor(dashboardData.settings, changes);

      setSaveError(null);
      setSavingSettings(true);
      setDashboardData((current) =>
        current
          ? { ...current, settings: { ...current.settings, ...changes } }
          : current,
      );

      try {
        // Persist and reconcile with the backend's canonical settings only —
        // do NOT refetch the whole dashboard here. A blanket refresh() re-renders
        // every view (and resets scroll) on each toggle; the optimistic update
        // above plus this reconcile already reflect the change. Dashboard-derived
        // data (app state, last transcript) doesn't depend on a settings toggle.
        const savedSettings = await updateSettings(changes);
        setDashboardData((current) =>
          current ? { ...current, settings: savedSettings } : current,
        );
      } catch (error) {
        setDashboardData((current) =>
          current
            ? { ...current, settings: { ...current.settings, ...previousValues } }
            : current,
        );
        setSaveError(commandErrorMessage(error));
      } finally {
        setSavingSettings(false);
      }
    },
    [dashboardData],
  );

  const handleClearLastTranscript = useCallback(async () => {
    setClearingLastTranscript(true);
    setSaveError(null);

    try {
      await clearLastTranscript();
      await refresh();
    } catch (error) {
      setSaveError(commandErrorMessage(error));
    } finally {
      setClearingLastTranscript(false);
    }
  }, [refresh]);

  const handleOutputResult = useCallback(
    async (result: OutputResult) => {
      setLastOutput(result);
      await refresh();
      if (result.clipboardRestoreError) {
        setSaveError(result.clipboardRestoreError);
      }
    },
    [refresh],
  );

  const handlePasteLastTranscript = useCallback(async () => {
    setPastingLastTranscript(true);
    setSaveError(null);

    try {
      const result = await pasteLastTranscript();
      await handleOutputResult(result);
    } catch (error) {
      setSaveError(commandErrorMessage(error));
      await refresh();
    } finally {
      setPastingLastTranscript(false);
    }
  }, [handleOutputResult, refresh]);

  const handleCopyLastTranscript = useCallback(async () => {
    setCopyingLastTranscript(true);
    setSaveError(null);

    try {
      const result = await copyLastTranscript();
      await handleOutputResult(result);
    } catch (error) {
      setSaveError(commandErrorMessage(error));
      await refresh();
    } finally {
      setCopyingLastTranscript(false);
    }
  }, [handleOutputResult, refresh]);

  const handleStartRecording = useCallback(async () => {
    if (!dashboardData) {
      return;
    }

    setRecordingBusy(true);
    setSaveError(null);

    try {
      await startRecording({
        microphoneId: dashboardData.settings.selectedMicId,
      });
    } catch (error) {
      // An off microphone was already announced (toast, notification and
      // sound): one message per press.
      if (!isMicrophoneOffError(error)) {
        setSaveError(commandErrorMessage(error));
      }
      await refresh();
    } finally {
      setRecordingBusy(false);
    }
  }, [dashboardData, refresh]);

  const handleStopRecording = useCallback(async () => {
    setRecordingBusy(true);
    setSaveError(null);

    try {
      await stopDictation();
      await refresh();
    } catch (error) {
      setSaveError(commandErrorMessage(error));
      await refresh();
    } finally {
      setRecordingBusy(false);
    }
  }, [refresh]);

  const handleCancelRecording = useCallback(async () => {
    setRecordingBusy(true);
    setSaveError(null);

    try {
      await cancelRecording();
      await refresh();
    } catch (error) {
      setSaveError(commandErrorMessage(error));
      await refresh();
    } finally {
      setRecordingBusy(false);
    }
  }, [refresh]);

  // Callers that still name an old Settings tab land on the page that now
  // holds those settings.
  const openSettings = useCallback((tabId?: string) => {
    setActiveView(settingsTabToView(tabId));
  }, []);

  const actions: ViewActions = {
    cancelRecording: handleCancelRecording,
    clearLastTranscript: handleClearLastTranscript,
    clearingLastTranscript,
    copyLastTranscript: handleCopyLastTranscript,
    copyingLastTranscript,
    lastOutput,
    recordingBusy,
    openSettings,
    openView: setActiveView,
    pasteLastTranscript: handlePasteLastTranscript,
    pastingLastTranscript,
    refresh,
    saveError,
    savingSettings,
    startRecording: handleStartRecording,
    stopRecording: handleStopRecording,
    updateSettings: (patch) => {
      void persistSettings(patch);
    },
  };

  return (
    <div className="app-shell">
      {updateOverlay ? (
        <UpdateOverlay
          state={updateOverlay}
          notes={updateSnapshot?.available?.notes ?? null}
          onDismiss={() => setDismissedUpdate(updateActivityKey)}
        />
      ) : null}
      <TitleBar isDev={isDevFlavor} />
      {/* Fixed to the bottom corner, but early in the page so a notice's
          button ("Transcribe anyway") comes right after the title bar when
          tabbing, not after every control on the page. */}
      {toasts.length > 0 ? (
        <div aria-label="Notices" className="toast-stack" role="region">
          {toasts.map((notice) => (
            <Toast
              key={notice.id}
              notice={notice}
              onDismiss={() => dismissToast(notice.id)}
            />
          ))}
        </div>
      ) : null}
      <div className="app-body">
      <aside className="sidebar">
        <SettingsSearch onNavigate={setActiveView} />

        <nav className="nav-list" aria-label="Primary">
          {navGroups.map((group) => (
            <div className="nav-group" key={group.title}>
              <div className="nav-group-label">{group.title}</div>
              {group.items.map((item) => {
                const Icon = item.Icon;
                return (
                  <button
                    aria-current={item.label === activeView ? "page" : undefined}
                    className={
                      item.label === activeView ? "nav-item active" : "nav-item"
                    }
                    key={item.label}
                    onClick={() => setActiveView(item.label)}
                    type="button"
                  >
                    <Icon aria-hidden="true" className="nav-icon" size={15} />
                    {item.label}
                  </button>
                );
              })}
            </div>
          ))}
        </nav>
      </aside>

      <main className="dashboard">
        <header className="topbar">
          <div>
            <h1>{activeView}</h1>
          </div>
          <WhatsNewBanner
            onOpen={() => {
              requestAboutTab("release-notes");
              setActiveView("About");
            }}
          />
          <div className="topbar-actions">
            {updateInfo?.updateAvailable ? (
              <button
                className="secondary-button update-available-button"
                onClick={() => setActiveView("General")}
                title={`Scribe v${updateInfo.latestVersion} is available. Open General to ${updatesInstallInApp(updateSnapshot) ? "install" : "download"} it`}
                type="button"
              >
                <Download aria-hidden="true" size={14} />
                Update v{updateInfo.latestVersion}
              </button>
            ) : null}
            {dashboardData?.appState.status === "Recording" ? (
              <>
                <button
                  className="primary-button stop-button"
                  disabled={recordingBusy}
                  onClick={() => void handleStopRecording()}
                  type="button"
                >
                  <Square aria-hidden="true" size={14} />
                  {recordingBusy ? "Working..." : "Stop"}
                </button>
                <button
                  className="ghost-button"
                  disabled={recordingBusy}
                  onClick={() => void handleCancelRecording()}
                  type="button"
                >
                  <Eraser aria-hidden="true" size={13} />
                  Discard
                </button>
              </>
            ) : (
              <button
                className="primary-button"
                disabled={recordingBusy || !canStartRecording(dashboardData)}
                onClick={() => void handleStartRecording()}
                type="button"
              >
                <Mic aria-hidden="true" size={14} />
                {recordingBusy ? "Working..." : "Start"}
              </button>
            )}
          </div>
        </header>

        {saveError ? (
          <InlineError message={saveError} onRetry={refresh} />
        ) : null}

        {loadState === "loading" && !dashboardData ? <LoadingPanel /> : null}
        {loadState === "error" && !dashboardData ? (
          <ErrorPanel message={loadError} onRetry={refresh} />
        ) : null}
        {dashboardData ? (
          <div className={`view view-${viewSlug(activeView)}`}>
            {renderView(
              activeView,
              setActiveView,
              dashboardData,
              actions,
              microphones,
              models,
              liveTranscript,
              showNotice,
              lastUpdateCheck,
              updateInfo,
            )}
          </div>
        ) : null}
      </main>
      </div>
    </div>
  );
}

/** "Models & language" -> "models-language", for per-view layout rules. */
function viewSlug(view: ViewName): string {
  return view
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-|-$/g, "");
}

function renderView(
  activeView: ViewName,
  setActiveView: (view: ViewName) => void,
  data: DashboardData,
  actions: ViewActions,
  microphones: MicrophoneInfo[] | null,
  models: ModelInfo[] | null,
  liveTranscript: PartialTranscriptEvent | null,
  showNotice: (message: string, tone?: ToastNotice["tone"]) => void,
  lastUpdateCheck: number | null,
  updateInfo: UpdateCheckResult | null,
) {
  switch (activeView) {
    case "History":
      return <HistoryPage actions={actions} data={data} />;
    case "Transcribe a file":
      return <TranscribeFilePage />;
    case "Dictation":
      return <DictationPage actions={actions} settings={data.settings} />;
    case "Words":
      return <WordsPage actions={actions} settings={data.settings} />;
    case "Microphone":
      return <MicrophonePage actions={actions} settings={data.settings} />;
    case "Models & language":
      return (
        <ModelsAndLanguagePage
          actions={actions}
          dictating={["Recording", "Stopping", "Transcribing"].includes(
            data.appState.status,
          )}
          settings={data.settings}
        />
      );
    case "Hotkeys":
      return <HotkeysView actions={actions} settings={data.settings} />;
    case "Local AI":
      return (
        <LocalAiPage
          actions={actions}
          settings={data.settings}
          showNotice={showNotice}
        />
      );
    case "GitHub backup":
      return <GitHubBackupPage actions={actions} settings={data.settings} />;
    case "Your data":
      return <YourDataPage actions={actions} settings={data.settings} />;
    case "Appearance":
      return <AppearancePage actions={actions} settings={data.settings} />;
    case "General":
      return (
        <GeneralPage
          actions={actions}
          lastUpdateCheck={lastUpdateCheck}
          settings={data.settings}
          updateInfo={updateInfo}
        />
      );
    case "Developer":
      return (
        <DeveloperView
          actions={actions}
          refresh={actions.refresh}
          settings={data.settings}
        />
      );
    case "About":
      return <AboutView setActiveView={setActiveView} />;
    case "Home":
    default:
      return (
        <DashboardView
          actions={actions}
          data={data}
          liveTranscript={liveTranscript}
          microphones={microphones}
          models={models}
          setActiveView={setActiveView}
        />
      );
  }
}

export default App;
