import { describe, expect, it } from "vitest";
import type { EngineStatus } from "../backend";
import {
  engineStateLabel,
  formatMemory,
  keepLoadedCaveat,
  keepLoadedMore,
  memoryLabel,
} from "./engineStatus";

const MB = 1024 * 1024;

// What whisper-server with Whisper Small held on an RX 7800 XT (2026-12-07).
const onTheCard = { ramBytes: 86 * MB, gpuBytes: 815 * MB, commitBytes: 1264 * MB };

function status(overrides: Partial<EngineStatus> = {}): EngineStatus {
  return {
    engine: "whisper",
    modelId: "small.en-q5_1",
    modelName: "Whisper Small English Q5_1",
    state: "loaded",
    memory: onTheCard,
    keepLoaded: true,
    measured: { loadMs: 1030, memory: onTheCard },
    ...overrides,
  };
}

describe("engine status text", () => {
  it("formats memory like the tray", () => {
    expect(formatMemory(374 * MB)).toBe("374 MB");
    expect(formatMemory(922 * MB)).toBe("0.9 GB");
    expect(formatMemory(1700 * MB)).toBe("1.7 GB");
  });

  it("names RAM and graphics memory apart and never adds them up", () => {
    expect(memoryLabel(onTheCard)).toBe("86 MB RAM · 815 MB graphics memory");
    // On the processor (or off Windows) there is no card memory to show.
    expect(memoryLabel({ ramBytes: 900 * MB, gpuBytes: null, commitBytes: null })).toBe(
      "0.9 GB RAM",
    );
    expect(memoryLabel({ ramBytes: 90 * MB, gpuBytes: 0, commitBytes: 1300 * MB })).toBe(
      "90 MB RAM",
    );
    expect(memoryLabel({ ramBytes: null, gpuBytes: null, commitBytes: 1300 * MB })).toBeNull();
    expect(memoryLabel(null)).toBeNull();
  });

  it("says whether the model is loaded", () => {
    expect(engineStateLabel(status())).toBe(
      "Loaded · 86 MB RAM · 815 MB graphics memory",
    );
    expect(engineStateLabel(status({ memory: null }))).toBe("Loaded");
    expect(engineStateLabel(status({ state: "not_loaded", memory: null }))).toBe(
      "Not loaded, loads on next dictation",
    );
    expect(engineStateLabel(status({ state: "loading" }))).toBe("Loading...");
  });

  it("puts this machine's numbers in the caveat", () => {
    expect(keepLoadedCaveat(status())).toBe(
      "Saves about 86 MB of RAM and 815 MB of graphics memory while you're not dictating. The first dictation after a pause can take up to 1.0 s longer.",
    );
    const cpuOnly = { ramBytes: 900 * MB, gpuBytes: null, commitBytes: null };
    expect(keepLoadedCaveat(status({ measured: { loadMs: 2000, memory: cpuOnly } }))).toBe(
      "Saves about 0.9 GB of RAM while you're not dictating. The first dictation after a pause can take up to 2.0 s longer.",
    );
  });

  it("explains itself before anything was measured", () => {
    expect(
      keepLoadedCaveat(status({ state: "not_loaded", memory: null, measured: null })),
    ).toBe(
      "Saves the model's memory while you're not dictating. The first dictation after a pause takes longer while the model loads.",
    );
  });

  it("explains commit behind More, only where Windows measured it", () => {
    expect(keepLoadedMore(status())).toBe(
      "Windows also sets aside 1.2 GB for it, shown as Commit size in Task Manager's Details tab. That is memory Windows promises it, in RAM or the page file, not RAM in use; it is freed too.",
    );
    expect(
      keepLoadedMore(
        status({ memory: null, measured: { loadMs: 900, memory: { ...onTheCard, commitBytes: null } } }),
      ),
    ).toBeUndefined();
    expect(keepLoadedMore(status({ state: "per_dictation" }))).toBeUndefined();
  });
});
