import { useCallback, useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { Cpu, Mic, Play } from "lucide-react";
import {
  commandErrorMessage,
  getTestClipAudio,
  isMicrophoneOffError,
  listMicrophones,
  probeGpuDevices,
  recordTestClip,
  type AppSettings,
  type AppStateSnapshot,
  type AudioLevelEvent,
  type GpuProbe,
  type MicrophoneInfo,
  type RecordingErrorEvent,
} from "../backend";
import type { ViewActions } from "../types";
import {
  cleanMicName,
  microphoneDisplayName,
  resolveMicrophone,
} from "../lib/format";
import { InlineError } from "../components/feedback";
import { BlockedNote, SectionPanel, SettingRow } from "../components/layout";
import { MsInput, Toggle } from "../components/primitives";
import { Waveform } from "../components/transcript";

export function MicrophoneView({
  actions,
  settings,
}: {
  actions: ViewActions;
  settings: AppSettings;
}) {
  const [microphones, setMicrophones] = useState<MicrophoneInfo[]>([]);
  const [microphonesLoading, setMicrophonesLoading] = useState(true);
  const [microphonesError, setMicrophonesError] = useState<string | null>(null);
  const [audioLevel, setAudioLevel] = useState(0);
  const [testingMic, setTestingMic] = useState(false);
  const [hasTestClip, setHasTestClip] = useState(false);
  const [playingTestClip, setPlayingTestClip] = useState(false);
  const [testClipError, setTestClipError] = useState<string | null>(null);

  const loadMicrophones = useCallback(async () => {
    setMicrophonesLoading(true);
    setMicrophonesError(null);

    try {
      setMicrophones(await listMicrophones());
    } catch (error) {
      setMicrophonesError(commandErrorMessage(error));
    } finally {
      setMicrophonesLoading(false);
    }
  }, []);

  useEffect(() => {
    void loadMicrophones();
  }, [loadMicrophones, settings.selectedMicId]);

  useEffect(() => {
    let disposed = false;
    let unlisteners: Array<() => void> = [];

    const setup = async () => {
      unlisteners = await Promise.all([
        listen<AudioLevelEvent>("audio://level", (event) => {
          setAudioLevel(Math.round(event.payload.level * 100));
        }),
        // Level events stop arriving once recording ends, which would otherwise
        // freeze the meter at its last value; zero it whenever we leave the
        // Recording state so the bar returns to rest.
        listen<AppStateSnapshot>("scribe:app-state", (event) => {
          if (event.payload.status !== "Recording") {
            setAudioLevel(0);
          }
        }),
        listen<RecordingErrorEvent>("audio://recording-error", (event) => {
          setMicrophonesError(event.payload.message);
        }),
      ]);

      if (disposed) {
        unlisteners.forEach((unlisten) => unlisten());
      }
    };

    void setup();

    return () => {
      disposed = true;
      unlisteners.forEach((unlisten) => unlisten());
    };
  }, []);

  // Show the resolved default device in parens, e.g. "Default input device
  // (FIFINE Microphone)", and strip the Windows "Microphone (…)" wrapper.
  const defaultMic = microphones.find((microphone) => microphone.isDefault);
  const defaultMicLabel = defaultMic
    ? `Default input device (${cleanMicName(defaultMic.name)})`
    : "Default input device";
  // The device a recording will actually use. Until the first scan finishes
  // (or when it failed) the list is unknown, not empty.
  const resolvedMic = resolveMicrophone(
    microphonesError || (microphonesLoading && microphones.length === 0)
      ? null
      : microphones,
    settings.selectedMicId,
  );
  const micFellBack = resolvedMic.kind === "device" && resolvedMic.fellBack;
  const selectedMicrophone =
    resolvedMic.kind === "device" && settings.selectedMicId === null
      ? defaultMicLabel
      : microphoneDisplayName(resolvedMic);
  // A saved microphone that isn't connected selects "Default input device"
  // rather than a value that matches no option.
  const selectValue =
    resolvedMic.kind === "device" &&
    !resolvedMic.fellBack &&
    settings.selectedMicId !== null
      ? resolvedMic.microphone.id
      : "default";

  const handleRecordTestClip = useCallback(async () => {
    setTestingMic(true);
    setMicrophonesError(null);
    setTestClipError(null);

    try {
      await recordTestClip(1600);
      setHasTestClip(true);
      await loadMicrophones();
      await actions.refresh();
    } catch (error) {
      // An off microphone was already announced (toast, notification and
      // sound): one message per press.
      if (!isMicrophoneOffError(error)) {
        setMicrophonesError(commandErrorMessage(error));
      }
    } finally {
      setTestingMic(false);
    }
  }, [actions, loadMicrophones]);

  const handlePlayTestClip = useCallback(async () => {
    setPlayingTestClip(true);
    setTestClipError(null);

    let url: string | null = null;
    try {
      const base64Wav = await getTestClipAudio();
      const bytes = Uint8Array.from(atob(base64Wav), (char) =>
        char.charCodeAt(0),
      );
      url = URL.createObjectURL(new Blob([bytes], { type: "audio/wav" }));
      const objectUrl = url;
      const audio = new Audio(objectUrl);
      const finish = () => {
        URL.revokeObjectURL(objectUrl);
        setPlayingTestClip(false);
      };
      audio.onended = finish;
      audio.onerror = finish;
      await audio.play();
    } catch (error) {
      // A rejected play() promise won't fire `onerror`, so revoke here too to
      // avoid leaking the object URL.
      if (url !== null) {
        URL.revokeObjectURL(url);
      }
      setTestClipError(commandErrorMessage(error));
      setPlayingTestClip(false);
    }
  }, []);

  return (
    <section className="split-grid">
      {/* Inlined (not <SectionPanel>) so the status badge can sit to the RIGHT
          of the "Input" title: the `.section-heading` is space-between, so the
          <h2> anchors left and the pill is pushed to the right edge. */}
      <article className="panel-card" data-setting="Microphone">
        <div className="section-heading compact">
          <h2>Input</h2>
          <span
            className={
              microphonesError
                ? "pill error"
                : microphonesLoading
                  ? "pill pending"
                  : "pill ready"
            }
          >
            {microphonesError
              ? "Needs attention"
              : microphonesLoading
                ? "Scanning"
                : "Ready"}
          </span>
        </div>
        <div className="settings-list">
          <p className="muted audio-input-name" title={selectedMicrophone}>
            {selectedMicrophone}
          </p>
          {micFellBack ? (
            <p className="muted audio-input-fallback" role="status">
              Your saved microphone isn't connected, so Scribe records with{" "}
              {resolvedMic.microphone.isDefault
                ? "the default microphone"
                : "the first microphone it finds"}{" "}
              instead.
            </p>
          ) : null}

          {microphonesError ? (
            <InlineError message={microphonesError} onRetry={loadMicrophones} />
          ) : null}
          <Waveform />
          <div className="meter">
            <div style={{ width: `${Math.max(4, audioLevel)}%` }} />
          </div>

          <div className="control-grid single">
            <label>
              Microphone
              <select
                className="microphone-select"
                disabled={actions.savingSettings}
                onChange={(event) =>
                  actions.updateSettings({
                    selectedMicId:
                      event.currentTarget.value === "default"
                        ? null
                        : event.currentTarget.value,
                  })
                }
                value={selectValue}
              >
                <option value="default">{defaultMicLabel}</option>
                {microphones.map((microphone) => (
                  <option
                    disabled={!microphone.isAvailable}
                    key={microphone.id}
                    value={microphone.id}
                  >
                    {microphone.name}
                    {microphone.isDefault && !/default/i.test(microphone.name)
                      ? " (default)"
                      : ""}
                  </option>
                ))}
              </select>
            </label>
          </div>

          <div className="button-row">
            <button
              className="primary-button"
              disabled={
                testingMic ||
                actions.recordingBusy ||
                microphonesLoading ||
                Boolean(microphonesError)
              }
              onClick={() => void handleRecordTestClip()}
              type="button"
            >
              <Mic aria-hidden="true" size={16} />
              {testingMic ? "Testing..." : "Record test"}
            </button>
            <button
              className="secondary-button"
              disabled={!hasTestClip || playingTestClip || testingMic}
              onClick={() => void handlePlayTestClip()}
              type="button"
            >
              <Play aria-hidden="true" size={15} />
              {playingTestClip ? "Playing..." : "Play test"}
            </button>
          </div>
          {testClipError ? (
            <p className="field-error">{testClipError}</p>
          ) : null}
        </div>
      </article>
      <div className="stack">
        <SectionPanel title="Recording">
          <SettingRow
            description="Remove quiet space around speech."
            label="Silence trim"
          >
            <Toggle
              checked={settings.silenceTrimEnabled}
              disabled={actions.savingSettings}
              label="Silence trim"
              onChange={(silenceTrimEnabled) =>
                actions.updateSettings({ silenceTrimEnabled })
              }
            />
          </SettingRow>
          <SettingRow
            description="End a hands-free recording after a long pause."
            label="Auto-stop on silence"
          >
            <Toggle
              checked={settings.silenceAutoStopEnabled}
              disabled={actions.savingSettings}
              label="Auto-stop on silence"
              onChange={(silenceAutoStopEnabled) =>
                actions.updateSettings({ silenceAutoStopEnabled })
              }
            />
          </SettingRow>
          <SettingRow
            description="Transcribe while you talk, so text is ready when you stop."
            label="Live transcription"
          >
            <Toggle
              checked={settings.incrementalTranscriptionEnabled}
              disabled={actions.savingSettings}
              label="Live transcription"
              onChange={(incrementalTranscriptionEnabled) =>
                actions.updateSettings({ incrementalTranscriptionEnabled })
              }
            />
          </SettingRow>
          <details className="advanced-disclosure">
            <summary>Advanced timing</summary>
            <div className="settings-list">
              <SettingRow
                description="How long a pause ends the recording."
                blockedBy={!settings.silenceAutoStopEnabled ? { reason: "Off because Auto-stop on silence is off." } : null}
                label="Auto-stop pause (ms)"
              >
                <MsInput
                  ariaLabel="Auto-stop pause length in milliseconds"
                  disabled={
                    actions.savingSettings || !settings.silenceAutoStopEnabled
                  }
                  min={1000}
                  onCommit={(silenceAutoStopMs) =>
                    actions.updateSettings({ silenceAutoStopMs })
                  }
                  value={settings.silenceAutoStopMs}
                />
              </SettingRow>
              <SettingRow
                description="Start a new phrase when you pause."
          more="Off: phrases split only at the longest phrase length, so fewer sentence breaks but bigger chunks."
                blockedBy={!settings.incrementalTranscriptionEnabled ? { reason: "Off because Live transcription is off." } : null}
                label="Split on pause"
              >
                <Toggle
                  checked={settings.segmentPauseEnabled}
                  disabled={
                    actions.savingSettings ||
                    !settings.incrementalTranscriptionEnabled
                  }
                  label="Split on pause"
                  onChange={(segmentPauseEnabled) =>
                    actions.updateSettings({ segmentPauseEnabled })
                  }
                />
              </SettingRow>
              <SettingRow
                description="How long a pause starts a new phrase."
          more="Higher means fewer stray periods mid-sentence, with a little more delay (200 to 10000 ms)."
                blockedBy={!settings.incrementalTranscriptionEnabled ? { reason: "Off because Live transcription is off." } : !settings.segmentPauseEnabled ? { reason: "Off because Split on pause is off." } : null}
                label="Pause before splitting (ms)"
              >
                <MsInput
                  ariaLabel="Pause length before splitting a phrase, in milliseconds"
                  disabled={
                    actions.savingSettings ||
                    !settings.incrementalTranscriptionEnabled ||
                    !settings.segmentPauseEnabled
                  }
                  max={10000}
                  min={200}
                  onCommit={(segmentPauseMs) =>
                    actions.updateSettings({ segmentPauseMs })
                  }
                  value={settings.segmentPauseMs}
                />
              </SettingRow>
              <SettingRow
                description="Split a phrase after this long, pause or not."
          more="The speech model handles about 30 seconds at once (10000 to 25000 ms)."
                blockedBy={!settings.incrementalTranscriptionEnabled ? { reason: "Off because Live transcription is off." } : null}
                label="Longest phrase (ms)"
              >
                <MsInput
                  ariaLabel="Maximum phrase length before forced split, in milliseconds"
                  disabled={
                    actions.savingSettings ||
                    !settings.incrementalTranscriptionEnabled
                  }
                  max={25000}
                  min={10000}
                  onCommit={(segmentMaxMs) =>
                    actions.updateSettings({ segmentMaxMs })
                  }
                  value={settings.segmentMaxMs}
                />
              </SettingRow>
              <SettingRow
                description="Recordings shorter than this are ignored."
                label="Shortest recording (ms)"
              >
                <MsInput
                  ariaLabel="Minimum duration in milliseconds"
                  disabled={actions.savingSettings}
                  min={1}
                  onCommit={(minRecordingMs) =>
                    actions.updateSettings({ minRecordingMs })
                  }
                  value={settings.minRecordingMs}
                />
              </SettingRow>
              <SettingRow
                description="After this long, a pause ends hold-to-talk recordings too."
          more="Nobody is cut off while talking. 600000 ms is 10 minutes."
                blockedBy={!settings.silenceAutoStopEnabled ? { reason: "Off because Auto-stop on silence is off." } : null}
                label="Silence stops any recording after (ms)"
              >
                <MsInput
                  ariaLabel="Length after which silence stops any recording, in milliseconds"
                  disabled={
                    actions.savingSettings || !settings.silenceAutoStopEnabled
                  }
                  min={settings.minRecordingMs}
                  onCommit={(maxRecordingMs) =>
                    actions.updateSettings({ maxRecordingMs })
                  }
                  value={settings.maxRecordingMs}
                />
              </SettingRow>
              <SettingRow
                description="Stops a stuck or forgotten recording; the text is kept."
          more="It stops even mid-sentence. 1800000 ms is 30 minutes (60000 to 3600000)."
                label="Hard stop (ms)"
              >
                <MsInput
                  ariaLabel="Hard stop length in milliseconds"
                  disabled={actions.savingSettings}
                  max={3600000}
                  min={60000}
                  onCommit={(recordingCeilingMs) =>
                    actions.updateSettings({ recordingCeilingMs })
                  }
                  value={settings.recordingCeilingMs}
                />
              </SettingRow>
            </div>
          </details>
        </SectionPanel>
      </div>
    </section>
  );
}

/** GPU acceleration, shown on the Models and language page because it decides
 * how fast the chosen model runs. */
export function GpuSettings({
  actions,
  settings,
}: {
  actions: ViewActions;
  settings: AppSettings;
}) {
  const [gpuProbe, setGpuProbe] = useState<GpuProbe | null>(null);
  const [gpuProbing, setGpuProbing] = useState(true);

  const loadGpuProbe = useCallback(async () => {
    setGpuProbing(true);
    try {
      setGpuProbe(await probeGpuDevices());
    } catch {
      setGpuProbe(null);
    } finally {
      setGpuProbing(false);
    }
  }, []);

  useEffect(() => {
    void loadGpuProbe();
  }, [loadGpuProbe]);

  return (
    <SectionPanel
      icon={
        <span
          className={
            gpuProbing
              ? "pill pending"
              : gpuProbe?.available
                ? "pill ready"
                : "pill preserve"
          }
        >
          {gpuProbing
            ? "Detecting"
            : gpuProbe?.available
              ? "GPU"
              : "CPU"}
        </span>
      }
      title="GPU acceleration"
    >
      <SettingRow
        description="Transcribe on your graphics card."
          more="A big speedup for the larger models. Scribe falls back to the processor if the card isn't available."
        label="Use GPU acceleration"
      >
        <Toggle
          checked={settings.gpuAcceleration !== "off"}
          disabled={actions.savingSettings}
          label="Use GPU acceleration"
          onChange={(on) =>
            actions.updateSettings({ gpuAcceleration: on ? "auto" : "off" })
          }
        />
      </SettingRow>
      <p
        className="muted"
        style={{ display: "flex", alignItems: "center", gap: 6 }}
      >
        <Cpu aria-hidden="true" size={14} />
        {gpuProbing
          ? "Detecting your graphics card..."
          : !gpuProbe?.probed
            ? "Couldn't check yet. Download a model first."
            : !gpuProbe.available
              ? "No supported graphics card found, so Scribe uses the processor."
              : `Detected: ${gpuProbe.devices
                  .map((device) => device.name)
                  .join(", ")}`}
      </p>
      {gpuProbe && gpuProbe.devices.length > 1 ? (
        <div className="control-grid single">
          <label>
            Graphics card
            <select
              disabled={
                actions.savingSettings || settings.gpuAcceleration === "off"
              }
              onChange={(event) =>
                actions.updateSettings({
                  gpuDeviceIndex:
                    event.currentTarget.value === "auto"
                      ? null
                      : Number(event.currentTarget.value),
                })
              }
              value={settings.gpuDeviceIndex ?? "auto"}
            >
              <option value="auto">Automatic</option>
              {gpuProbe.devices.map((device) => (
                <option key={device.index} value={device.index}>
                  {device.name}
                  {device.integrated ? " (integrated)" : ""}
                </option>
              ))}
            </select>
          </label>
          {settings.gpuAcceleration === "off" ? (
            <BlockedNote
              blocked={{ reason: "Off because Use GPU acceleration is off." }}
            />
          ) : null}
        </div>
      ) : null}
    </SectionPanel>
  );
}
