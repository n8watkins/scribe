import { useCallback, useEffect, useRef, useState } from "react";
import { AlertTriangle, RefreshCw, RotateCcw } from "lucide-react";
import {
  commandErrorMessage,
  getHotkeyStatus,
  rebindHotkey,
  resetHotkeysToDefaults,
  setHotkeyTrigger,
  type AppSettings,
  type HotkeyAction,
  type HotkeyBinding,
  type HotkeyStatus,
  type TriggerEdge,
} from "../backend";
import type { ViewActions } from "../types";
import { formatHotkey, HOTKEY_LABELS, hotkeyRows } from "../lib/format";
import { InlineError } from "../components/feedback";
import { WaylandShortcutHelp } from "../components/WaylandShortcuts";
import "./hotkeys.css";

const hotkeyActionLabels: Record<string, string> = HOTKEY_LABELS;

const hotkeyActionHints: Record<string, string> = {
  holdToTalk: "Hold to record, release to transcribe",
  toggleDictation: "Toggle dictation on and off",
  pasteLastTranscript: "Paste your last dictation again",
  pasteLastAudio:
    "Paste your last recording as an audio file, or its text in a terminal",
  pasteLastNote: "Paste the last note you saved, as text",
  openDashboard: "Show this window",
  discardDictation: "Cancel the current recording without transcribing",
  transformSelection:
    "Tap, say how to rewrite the selected text, then tap again. Or type the instruction on the Local AI page.",
};

const triggerLabels: Record<TriggerEdge, string> = {
  press: "Press",
  release: "Release",
};

/** The Toggle hint explains the note-chord trade-off right where the user
 * flips the edge: it is only available while Toggle acts on release, and only
 * on systems that have it (Windows). */
function toggleHint(
  trigger: TriggerEdge | null,
  noteChordActive: boolean,
  noteChordSupported: boolean,
): string {
  if (!noteChordSupported) {
    return trigger === "press" ? "Acts on press" : "Acts on release";
  }
  if (trigger === "press") {
    return "Acts on press. The hold-and-tap-Q note chord is off in this mode";
  }
  return noteChordActive
    ? "Acts on release. Hold it and tap Q to dictate a note"
    : "Acts on release";
}

const hotkeyModifierOrder = ["Ctrl", "Shift", "Alt", "Super"] as const;

function modifierFromEventKey(key: string): string | null {
  switch (key) {
    case "Control":
      return "Ctrl";
    case "Shift":
      return "Shift";
    case "Alt":
      return "Alt";
    case "Meta":
      return "Super";
    default:
      return null;
  }
}

function captureKeyName(code: string): string | null {
  if (!code) {
    return null;
  }

  const letter = /^Key([A-Z])$/.exec(code);
  if (letter) {
    return letter[1];
  }

  const digit = /^Digit([0-9])$/.exec(code);
  if (digit) {
    return digit[1];
  }

  // Everything else already uses W3C code names the backend understands:
  // F1..F12, Space, Backquote, Minus, Comma, Enter, Tab, ArrowUp, ...
  return code;
}

function orderedModifiers(modifiers: Set<string>): string[] {
  return hotkeyModifierOrder.filter((modifier) => modifiers.has(modifier));
}

export function HotkeysView({
  actions,
  settings,
}: {
  actions: ViewActions;
  settings: AppSettings;
}) {
  const [status, setStatus] = useState<HotkeyStatus | null>(null);
  const [statusLoading, setStatusLoading] = useState(true);
  const [statusError, setStatusError] = useState<string | null>(null);
  const [captureAction, setCaptureAction] = useState<HotkeyAction | null>(null);
  const [capturePreview, setCapturePreview] = useState("");
  const [rowErrors, setRowErrors] = useState<Record<string, string>>({});
  const [hotkeyBusy, setHotkeyBusy] = useState(false);
  const heldModifiersRef = useRef<Set<string>>(new Set());
  const captureCommittedRef = useRef(false);

  const loadStatus = useCallback(async () => {
    setStatusLoading(true);
    setStatusError(null);

    try {
      setStatus(await getHotkeyStatus());
    } catch (error) {
      setStatusError(commandErrorMessage(error));
    } finally {
      setStatusLoading(false);
    }
  }, []);

  useEffect(() => {
    void loadStatus();
  }, [loadStatus]);

  const refreshSettings = actions.refresh;

  const applyRebind = useCallback(
    async (action: HotkeyAction, shortcut: string) => {
      setHotkeyBusy(true);
      setRowErrors((current) => {
        const next = { ...current };
        delete next[action];
        return next;
      });

      try {
        setStatus(await rebindHotkey(action, shortcut));
        await refreshSettings();
      } catch (error) {
        setRowErrors((current) => ({
          ...current,
          [action]: commandErrorMessage(error),
        }));
        try {
          setStatus(await getHotkeyStatus());
        } catch {
          // Keep the previous status if the refresh fails.
        }
      } finally {
        setHotkeyBusy(false);
      }
    },
    [refreshSettings],
  );

  const applyTrigger = useCallback(
    async (action: HotkeyAction, trigger: TriggerEdge) => {
      setHotkeyBusy(true);
      setRowErrors((current) => {
        const next = { ...current };
        delete next[action];
        return next;
      });

      try {
        setStatus(await setHotkeyTrigger(action, trigger));
        await refreshSettings();
      } catch (error) {
        setRowErrors((current) => ({
          ...current,
          [action]: commandErrorMessage(error),
        }));
        try {
          setStatus(await getHotkeyStatus());
        } catch {
          // Keep the previous status if the refresh fails.
        }
      } finally {
        setHotkeyBusy(false);
      }
    },
    [refreshSettings],
  );

  const startCapture = useCallback((action: HotkeyAction) => {
    heldModifiersRef.current = new Set();
    captureCommittedRef.current = false;
    setRowErrors((current) => {
      const next = { ...current };
      delete next[action];
      return next;
    });
    setCapturePreview("");
    setCaptureAction(action);
  }, []);

  const cancelCapture = useCallback(() => {
    captureCommittedRef.current = true;
    setCaptureAction(null);
    setCapturePreview("");
  }, []);

  useEffect(() => {
    if (!captureAction) {
      return;
    }

    const commit = (shortcut: string) => {
      if (captureCommittedRef.current) {
        return;
      }

      captureCommittedRef.current = true;
      setCaptureAction(null);
      setCapturePreview("");
      void applyRebind(captureAction, shortcut);
    };

    const onKeyDown = (event: KeyboardEvent) => {
      event.preventDefault();
      event.stopPropagation();

      if (event.key === "Escape") {
        captureCommittedRef.current = true;
        setCaptureAction(null);
        setCapturePreview("");
        return;
      }

      const modifier = modifierFromEventKey(event.key);
      if (modifier) {
        heldModifiersRef.current.add(modifier);
        setCapturePreview(orderedModifiers(heldModifiersRef.current).join("+"));
        return;
      }

      const keyName = captureKeyName(event.code);
      if (!keyName) {
        return;
      }

      const modifiers = new Set<string>();
      if (event.ctrlKey) {
        modifiers.add("Ctrl");
      }
      if (event.shiftKey) {
        modifiers.add("Shift");
      }
      if (event.altKey) {
        modifiers.add("Alt");
      }
      if (event.metaKey) {
        modifiers.add("Super");
      }

      commit([...orderedModifiers(modifiers), keyName].join("+"));
    };

    const onKeyUp = (event: KeyboardEvent) => {
      event.preventDefault();
      event.stopPropagation();

      const modifier = modifierFromEventKey(event.key);
      if (modifier && heldModifiersRef.current.size > 0) {
        // Modifier-only chord: released without a non-modifier key.
        commit(orderedModifiers(heldModifiersRef.current).join("+"));
      }
    };

    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("keyup", onKeyUp, true);

    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("keyup", onKeyUp, true);
    };
  }, [applyRebind, captureAction]);

  const handleResetDefaults = useCallback(async () => {
    setHotkeyBusy(true);
    setRowErrors({});
    setStatusError(null);

    try {
      setStatus(await resetHotkeysToDefaults());
      await refreshSettings();
    } catch (error) {
      setStatusError(commandErrorMessage(error));
    } finally {
      setHotkeyBusy(false);
    }
  }, [refreshSettings]);

  const triggerFromSettings = (action: string): TriggerEdge | null => {
    switch (action) {
      case "toggleDictation":
        return settings.hotkeys.toggleDictationTrigger;
      case "pasteLastTranscript":
        return settings.hotkeys.pasteLastTranscriptTrigger;
      case "pasteLastAudio":
        return settings.hotkeys.pasteLastAudioTrigger;
      case "pasteLastNote":
        return settings.hotkeys.pasteLastNoteTrigger;
      case "openDashboard":
        return settings.hotkeys.openDashboardTrigger;
      case "discardDictation":
        return settings.hotkeys.discardDictationTrigger;
      case "transformSelection":
        return settings.hotkeys.transformSelectionTrigger;
      default:
        return null;
    }
  };

  const bindings: HotkeyBinding[] =
    status?.bindings ??
    hotkeyRows(settings).map((row) => ({
      action: row.action,
      shortcut: row.value,
      normalizedShortcut: null,
      trigger: triggerFromSettings(row.action),
      registered: false,
      error: null,
      disabledReason: null,
      systemTrigger: null,
    }));

  // On Wayland with the GlobalShortcuts portal the desktop owns the keys:
  // the rows show what it assigned and can't be rebound here.
  const desktopManaged = status?.backend === "portal";
  const noteChordActive = status?.noteChordActive ?? false;
  // Assume support until the status loads, so Windows never flickers.
  const noteChordSupported = status?.noteChordSupported ?? true;

  return (
    <section className="view-grid">
      <article className="panel-card span-2" data-setting="Hotkeys">
        <div className="hotkeys-toolbar">
          {desktopManaged ? null : (
            <button
              className="secondary-button"
              disabled={hotkeyBusy || captureAction !== null}
              onClick={() => void handleResetDefaults()}
              type="button"
            >
              <RotateCcw aria-hidden="true" size={13} />
              Reset to defaults
            </button>
          )}
          <button
            className="ghost-button"
            disabled={statusLoading}
            onClick={() => void loadStatus()}
            type="button"
          >
            <RefreshCw aria-hidden="true" size={13} />
            Refresh
          </button>
          <p className="hotkeys-toolbar-note">
            {desktopManaged ? "Managed by your desktop" : "Global shortcuts"}
          </p>
        </div>
        {statusError ? (
          <InlineError message={statusError} onRetry={loadStatus} />
        ) : null}
        {statusLoading && !status ? (
          <div className="pending-panel">
            <RefreshCw aria-hidden="true" size={14} />
            <span>Loading hotkey registration status...</span>
          </div>
        ) : (
          <div className="hotkeys-list">
            {bindings.map((binding) => {
              const isCapturing = captureAction === binding.action;
              const rowError = rowErrors[binding.action] ?? binding.error;
              // A registered bind needs no status; only failures surface. We
              // treat "not registered" as a failure once a real status load has
              // happened (before that we don't know, so don't flag it). One
              // with no shortcut has nothing to register.
              const failed =
                Boolean(status) &&
                binding.shortcut !== "" &&
                !binding.registered &&
                !binding.disabledReason;
              const bindLabel = hotkeyActionLabels[binding.action] ?? binding.action;
              const bindDisabled = hotkeyBusy || (captureAction !== null && !isCapturing);
              return (
                <div
                  className={`hotkeys-row${failed ? " hotkeys-row-failed" : ""}`}
                  data-setting={bindLabel}
                  key={binding.action}
                >
                  <div className="hotkeys-row-info">
                    <strong className="hotkeys-row-label">{bindLabel}</strong>
                    {rowError ? (
                      <span className="hotkeys-row-error">
                        <AlertTriangle aria-hidden="true" size={13} />
                        {rowError}
                      </span>
                    ) : failed ? (
                      <span className="hotkeys-row-error">
                        <AlertTriangle aria-hidden="true" size={13} />
                        Not registered. Another app may already use this
                        shortcut.
                      </span>
                    ) : binding.disabledReason ? (
                      <span className="hotkeys-row-desc">
                        {binding.disabledReason}
                      </span>
                    ) : (
                      <span className="hotkeys-row-desc">
                        {binding.action === "toggleDictation" && !desktopManaged
                          ? toggleHint(
                              binding.trigger,
                              noteChordActive,
                              noteChordSupported,
                            )
                          : (hotkeyActionHints[binding.action] ??
                            "Global shortcut")}
                      </span>
                    )}
                  </div>
                  <div className="hotkeys-row-controls">
                    {binding.trigger && binding.shortcut ? (
                      <div
                        className="trigger-segments segmented-control"
                        role="group"
                        aria-label="Act on key press or release"
                      >
                        {(["press", "release"] as const).map((edge) => (
                          <button
                            key={edge}
                            type="button"
                            className={
                              binding.trigger === edge ? "active-segment" : ""
                            }
                            disabled={hotkeyBusy || captureAction !== null}
                            onClick={() =>
                              void applyTrigger(
                                binding.action as HotkeyAction,
                                edge,
                              )
                            }
                          >
                            {triggerLabels[edge]}
                          </button>
                        ))}
                      </div>
                    ) : null}
                    {desktopManaged ? (
                      <div className="hotkeys-bind-cell">
                        <kbd
                          className={`hotkeys-bind hotkeys-bind-system${
                            failed ? " hotkeys-bind-failed" : ""
                          }`}
                        >
                          {binding.systemTrigger ?? "Not set"}
                        </kbd>
                      </div>
                    ) : (
                      <div className="hotkeys-bind-cell">
                        <button
                          type="button"
                          className={`hotkeys-bind${
                            isCapturing ? " hotkeys-bind-capturing" : ""
                          }${failed && !isCapturing ? " hotkeys-bind-failed" : ""}`}
                          disabled={bindDisabled}
                          aria-label={
                            isCapturing
                              ? `Capturing new keys for ${bindLabel}. Press Escape to cancel`
                              : `${bindLabel}: ${formatHotkey(binding.shortcut)}. Click to change.`
                          }
                          title={isCapturing ? "Press Esc to cancel" : "Click to change"}
                          onClick={() =>
                            isCapturing
                              ? cancelCapture()
                              : startCapture(binding.action as HotkeyAction)
                          }
                        >
                          {isCapturing
                            ? capturePreview
                              ? `${formatHotkey(capturePreview)} ...`
                              : "Press keys..."
                            : formatHotkey(binding.shortcut)}
                        </button>
                        <span className="hotkeys-bind-hint" aria-hidden="true">
                          {isCapturing ? "Esc to cancel" : "click to change"}
                        </span>
                      </div>
                    )}
                  </div>
                </div>
              );
            })}
          </div>
        )}
        {status ? (
          <WaylandShortcutHelp onStatus={setStatus} status={status} />
        ) : null}
        <div className="hotkeys-notes">
          {status?.holdReleaseVerificationRequired ? (
            <p className="hotkey-note">
              Hold-to-talk release is tracked by a native key watcher, so
              modifier-only chords like Ctrl+Shift work for holding.
            </p>
          ) : null}
        </div>
      </article>
    </section>
  );
}
