import "@testing-library/jest-dom/vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { UpdateSnapshot } from "../lib/updates";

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

import { UpdatesPanel } from "./UpdatesPanel";

const available = {
  currentVersion: "0.98.0",
  latestVersion: "0.99.0",
  updateAvailable: true,
  releaseUrl: "https://github.com/n8watkins/scribe/releases/latest",
  releaseNotes: null,
};

function snapshot(patch: Partial<UpdateSnapshot> = {}): UpdateSnapshot {
  return {
    currentVersion: "0.98.0",
    installInApp: true,
    manualReason: null,
    betaChannel: true,
    lastChecked: null,
    available: {
      version: "0.99.0",
      notes: null,
      releaseUrl: available.releaseUrl,
      announced: true,
    },
    activity: { kind: "idle" },
    ...patch,
  };
}

/** Sends the engine's `scribe:update-state` event. */
async function emit(state: UpdateSnapshot) {
  await act(async () => {
    mocks.handlers.get("scribe:update-state")?.({ payload: state });
  });
}

beforeEach(() => {
  mocks.handlers.clear();
  mocks.invoke.mockReset();
  mocks.invoke.mockImplementation((command: string) => {
    switch (command) {
      case "update_state":
        return Promise.resolve(snapshot());
      case "update_install":
        return Promise.resolve();
      case "update_check":
        return Promise.resolve({ ...available, updateAvailable: false, latestVersion: "0.98.0" });
      default:
        return Promise.reject(new Error(`unexpected ${command}`));
    }
  });
});

afterEach(() => {
  cleanup();
  delete window.__SCRIBE_PLATFORM__;
});

describe("UpdatesPanel", () => {
  it("asks the engine to install and shows its progress", async () => {
    render(<UpdatesPanel autoUpdateInfo={available} />);
    await act(async () => {});
    fireEvent.click(screen.getByRole("button", { name: "Install v0.99.0" }));
    expect(mocks.invoke).toHaveBeenCalledWith("update_install");
    // Until the engine's state moves, the click shows as installing.
    expect(screen.getByRole("button", { name: "Installing..." })).toBeDisabled();

    await emit(
      snapshot({
        activity: { kind: "downloading", version: "0.99.0", percent: 50, automatic: false },
      }),
    );
    expect(screen.getByText("Downloading update... 50%")).toBeInTheDocument();
    await emit(snapshot({ activity: { kind: "waiting", version: "0.99.0", automatic: false } }));
    expect(
      screen.getByText("Ready. Installs when your dictation finishes."),
    ).toBeInTheDocument();
    await emit(snapshot({ activity: { kind: "installing", version: "0.99.0", automatic: false } }));
    expect(screen.getByText("Installing... the app will restart.")).toBeInTheDocument();
  });

  it("says why an install failed and lets the user try again", async () => {
    render(<UpdatesPanel autoUpdateInfo={available} />);
    await act(async () => {});
    await emit(
      snapshot({
        activity: {
          kind: "failed",
          version: "0.99.0",
          message: "The update could not be installed: the signature does not match.",
          automatic: false,
        },
      }),
    );
    expect(
      screen.getByText("The update could not be installed: the signature does not match."),
    ).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Install v0.99.0" })).toBeEnabled();
  });

  it("checks through the engine", async () => {
    render(<UpdatesPanel />);
    await act(async () => {});
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Check for updates" }));
    });
    expect(mocks.invoke).toHaveBeenCalledWith("update_check", { background: false });
    expect(screen.getByText("You're on the latest version.")).toBeInTheDocument();
  });

  it("offers beta versions, off by default, and saves the switch", async () => {
    const onToggleBeta = vi.fn();
    const { rerender } = render(<UpdatesPanel onToggleBeta={onToggleBeta} />);
    await act(async () => {});
    const toggle = () => screen.getByRole("button", { name: "Get beta versions" });
    expect(toggle()).toHaveAttribute("aria-pressed", "false");
    expect(screen.getByText(/Try the next version early/)).toBeInTheDocument();
    fireEvent.click(toggle());
    expect(onToggleBeta).toHaveBeenCalledWith(true);

    rerender(<UpdatesPanel betaEnabled onToggleBeta={onToggleBeta} />);
    expect(toggle()).toHaveAttribute("aria-pressed", "true");
    // Turning it off never goes back a version.
    expect(
      screen.getByText(/keeps this version until a regular release is newer/),
    ).toBeInTheDocument();
    fireEvent.click(toggle());
    expect(onToggleBeta).toHaveBeenLastCalledWith(false);
  });

  it("drops a found beta version as soon as beta versions are turned off", async () => {
    const candidate = { ...available, latestVersion: "0.99.0-rc.1" };
    const { rerender } = render(<UpdatesPanel autoUpdateInfo={candidate} betaEnabled />);
    await act(async () => {});
    expect(screen.getByRole("button", { name: "Install v0.99.0-rc.1" })).toBeInTheDocument();

    rerender(<UpdatesPanel autoUpdateInfo={candidate} betaEnabled={false} />);
    expect(screen.queryByRole("button", { name: "Install v0.99.0-rc.1" })).not.toBeInTheDocument();
    expect(screen.queryByText(/v0\.99\.0-rc\.1 is available/)).not.toBeInTheDocument();
    // A regular release found by the same check is still offered.
    rerender(<UpdatesPanel autoUpdateInfo={available} betaEnabled={false} />);
    expect(screen.getByRole("button", { name: "Install v0.99.0" })).toBeInTheDocument();
  });

  it("hides beta versions where the engine does not offer them", async () => {
    mocks.invoke.mockImplementation((command: string) =>
      command === "update_state"
        ? Promise.resolve(snapshot({ betaChannel: false }))
        : Promise.reject(new Error(`unexpected ${command}`)),
    );
    render(<UpdatesPanel betaEnabled />);
    await act(async () => {});
    expect(screen.getByText("Install updates automatically")).toBeInTheDocument();
    expect(screen.queryByText("Get beta versions")).not.toBeInTheDocument();
  });

  it("links an MSI install to the release instead of installing", async () => {
    mocks.invoke.mockImplementation((command: string) =>
      command === "update_state"
        ? Promise.resolve(
            snapshot({ installInApp: false, manualReason: "msi", betaChannel: false }),
          )
        : command === "open_release_page"
          ? Promise.resolve()
          : Promise.reject(new Error(`unexpected ${command}`)),
    );
    render(<UpdatesPanel autoUpdateInfo={available} />);
    await act(async () => {});
    expect(screen.queryByRole("button", { name: "Install v0.99.0" })).not.toBeInTheDocument();
    expect(screen.queryByText("Install updates automatically")).not.toBeInTheDocument();
    expect(screen.getByText(/installed with the MSI package/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Download v0.99.0" }));
    expect(mocks.invoke).toHaveBeenCalledWith("open_release_page", {
      url: available.releaseUrl,
    });
    expect(mocks.invoke).not.toHaveBeenCalledWith("update_install");
  });
});
