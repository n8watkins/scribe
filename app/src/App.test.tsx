import "@testing-library/jest-dom/vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { UpdateSnapshot } from "./lib/updates";

// The app's update screen, chip, toast and focus check, driven by the
// engine's `scribe:update-state` event and `update_*` commands
// (docs/NATIVE-PHASE2.md, step 7). Every other command fails, which the app
// shows as its load error; the update parts render regardless.

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  handlers: new Map<string, (event: { payload: unknown }) => void>(),
}));

vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((name: string, handler: (event: { payload: unknown }) => void) => {
    mocks.handlers.set(name, handler);
    return Promise.resolve(() => mocks.handlers.delete(name));
  }),
}));
vi.mock("@tauri-apps/api/app", () => ({
  getName: vi.fn(() => Promise.resolve("Scribe")),
  getVersion: vi.fn(() => Promise.resolve("0.98.0")),
}));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({
    minimize: vi.fn(),
    toggleMaximize: vi.fn(),
    close: vi.fn(),
  }),
}));

import App from "./App";

function snapshot(patch: Partial<UpdateSnapshot> = {}): UpdateSnapshot {
  return {
    currentVersion: "0.98.0",
    installInApp: true,
    manualReason: null,
    betaChannel: true,
    lastChecked: null,
    available: null,
    activity: { kind: "idle" },
    ...patch,
  };
}

const newer = {
  version: "0.99.0",
  notes: "Faster dictation.",
  releaseUrl: "https://github.com/n8watkins/scribe/releases/latest",
  announced: true,
};

async function emit(state: UpdateSnapshot) {
  await act(async () => {
    mocks.handlers.get("scribe:update-state")?.({ payload: state });
  });
}

async function renderApp() {
  render(<App />);
  // Let the mount effects (listeners, the first state) settle.
  await act(async () => {});
}

beforeEach(() => {
  mocks.handlers.clear();
  mocks.invoke.mockReset();
  mocks.invoke.mockImplementation((command: string) => {
    switch (command) {
      case "update_state":
        return Promise.resolve(snapshot());
      case "update_check":
        return Promise.resolve({
          currentVersion: "0.98.0",
          latestVersion: "0.98.0",
          updateAvailable: false,
          releaseUrl: newer.releaseUrl,
        });
      default:
        return Promise.reject({ code: "test", message: `${command} is not part of this test` });
    }
  });
});

afterEach(cleanup);

describe("App and the engine's updater", () => {
  it("asks the engine for its state, which tells the start guard the window runs", async () => {
    await renderApp();
    expect(mocks.invoke).toHaveBeenCalledWith("update_state");
    expect(mocks.handlers.has("scribe:update-state")).toBe(true);
  });

  it("shows the launch install on the update screen, step by step", async () => {
    await renderApp();
    await emit(
      snapshot({
        available: newer,
        activity: { kind: "downloading", version: "0.99.0", percent: 25, automatic: true },
      }),
    );
    expect(screen.getByRole("dialog", { name: "Updating Scribe…" })).toBeInTheDocument();
    expect(screen.getByText("Downloading update v0.99.0… 25%")).toBeInTheDocument();
    await emit(
      snapshot({
        available: newer,
        activity: { kind: "installing", version: "0.99.0", automatic: true },
      }),
    );
    expect(screen.getByRole("dialog", { name: "Restarting Scribe…" })).toBeInTheDocument();
  });

  it("never covers the window for an install the user clicked", async () => {
    await renderApp();
    await emit(
      snapshot({
        available: newer,
        activity: { kind: "downloading", version: "0.99.0", percent: 25, automatic: false },
      }),
    );
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("lets the user dismiss a failed launch install", async () => {
    await renderApp();
    await emit(
      snapshot({
        available: newer,
        activity: {
          kind: "failed",
          version: "0.99.0",
          message: "The update could not be installed: download failed.",
          automatic: true,
        },
      }),
    );
    expect(screen.getByRole("dialog", { name: "Update paused" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Continue" }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    // A later check sends the same failure again: it stays dismissed.
    await emit(
      snapshot({
        available: newer,
        lastChecked: 5,
        activity: {
          kind: "failed",
          version: "0.99.0",
          message: "The update could not be installed: download failed.",
          automatic: true,
        },
      }),
    );
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("shows the chip and one toast for an announced version", async () => {
    await renderApp();
    await emit(snapshot({ available: newer, lastChecked: 1 }));
    expect(screen.getByRole("button", { name: /Update v0\.99\.0/ })).toBeInTheDocument();
    const toast = "Scribe 0.99.0 is available. Open General to install it.";
    expect(screen.getByText(toast)).toBeInTheDocument();
    await emit(snapshot({ available: newer, lastChecked: 2 }));
    expect(screen.getAllByText(toast)).toHaveLength(1);
  });

  it("checks again when the window comes back, through the engine", async () => {
    await renderApp();
    mocks.invoke.mockClear();
    await act(async () => {
      window.dispatchEvent(new Event("focus"));
    });
    expect(mocks.invoke).toHaveBeenCalledWith("update_check", { background: true });
  });
});
