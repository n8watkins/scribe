import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  ENGINE_STATUS_EVENT,
  getEngineStatus,
  type EngineMemory,
  type EngineStatus,
} from "../backend";

/** "0.9 GB" from 900 MB up, "374 MB" below (matches the tray). */
export function formatMemory(bytes: number): string {
  const mb = bytes / (1024 * 1024);
  if (mb >= 900) {
    return `${(mb / 1024).toFixed(1)} GB`;
  }
  return `${Math.round(mb)} MB`;
}

/** "1.4 s" from a load time in milliseconds. */
export function formatLoadSeconds(ms: number): string {
  return `${Math.max(0.1, ms / 1000).toFixed(1)} s`;
}

/** "86 MB RAM · 808 MB graphics memory": RAM and graphics card memory, each
 * named and never added up, so the numbers match what Task Manager shows in
 * its Memory and Dedicated GPU memory columns. Commit is left out of this
 * short form (see `keepLoadedMore`). Null when neither is known. The same
 * words as `memory_label` in crates/scribe-core/src/speech_engine.rs (the
 * tray). */
export function memoryLabel(memory: EngineMemory | null): string | null {
  if (!memory) {
    return null;
  }
  const parts: string[] = [];
  if (memory.ramBytes !== null) {
    parts.push(`${formatMemory(memory.ramBytes)} RAM`);
  }
  if (memory.gpuBytes) {
    parts.push(`${formatMemory(memory.gpuBytes)} graphics memory`);
  }
  return parts.length > 0 ? parts.join(" · ") : null;
}

/** The short state after the model name: "Loaded · 86 MB RAM · 808 MB
 * graphics memory", "Not loaded, loads on next dictation", and so on. */
export function engineStateLabel(status: EngineStatus): string {
  switch (status.state) {
    case "loaded": {
      const memory = memoryLabel(status.memory);
      return memory ? `Loaded · ${memory}` : "Loaded";
    }
    case "loading":
      return "Loading...";
    case "not_loaded":
      return "Not loaded, loads on next dictation";
    case "per_dictation":
      return "Loads for each dictation";
  }
}

/** The caveat next to "Keep the speech model loaded", with this machine's
 * own numbers once Scribe has measured them. */
export function keepLoadedCaveat(status: EngineStatus): string {
  if (status.state === "per_dictation") {
    return "On this system Whisper loads the model for each dictation, so it holds no memory between dictations.";
  }
  const memory = status.measured?.memory ?? status.memory;
  const loadMs = status.measured?.loadMs ?? null;
  const freed: string[] = [];
  if (memory?.ramBytes != null) {
    freed.push(`${formatMemory(memory.ramBytes)} of RAM`);
  }
  if (memory?.gpuBytes) {
    freed.push(`${formatMemory(memory.gpuBytes)} of graphics memory`);
  }
  const saves =
    freed.length > 0
      ? `Saves about ${freed.join(" and ")} while you're not dictating.`
      : "Saves the model's memory while you're not dictating.";
  const slower =
    loadMs !== null
      ? `The first dictation after a pause can take up to ${formatLoadSeconds(loadMs)} longer.`
      : "The first dictation after a pause takes longer while the model loads.";
  return `${saves} ${slower}`;
}

/** The "More" behind the caveat: the commit figure, which is the largest
 * number Task Manager shows for the engine and the easiest to misread as
 * RAM. Undefined when it isn't known (off Windows, or not measured yet). */
export function keepLoadedMore(status: EngineStatus): string | undefined {
  if (status.state === "per_dictation") {
    return undefined;
  }
  const commit =
    status.measured?.memory?.commitBytes ?? status.memory?.commitBytes ?? null;
  if (commit === null) {
    return undefined;
  }
  return `Windows also sets aside ${formatMemory(commit)} for it, shown as Commit size in Task Manager's Details tab. That is memory Windows promises it, in RAM or the page file, not RAM in use; it is freed too.`;
}

/** The active speech engine's status, kept current from backend events. */
export function useEngineStatus(): EngineStatus | null {
  const [status, setStatus] = useState<EngineStatus | null>(null);
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | null = null;
    void listen<EngineStatus>(ENGINE_STATUS_EVENT, (event) => {
      setStatus(event.payload);
    }).then((stop) => {
      if (disposed) {
        stop();
      } else {
        unlisten = stop;
      }
    });
    getEngineStatus()
      .then((current) => {
        if (!disposed) {
          setStatus((known) => known ?? current);
        }
      })
      .catch(() => undefined);
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);
  return status;
}
