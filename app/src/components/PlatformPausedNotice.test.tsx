import "@testing-library/jest-dom/vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  pending: true,
  snapshot: null as unknown,
}));

vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(() => Promise.resolve(() => {})),
}));
vi.mock("@tauri-apps/api/app", () => ({
  getVersion: vi.fn(() => Promise.resolve("0.20.0")),
}));

import { PlatformPausedNotice } from "./PlatformPausedNotice";
import { UpdatesPanel } from "./UpdatesPanel";
import { AboutView } from "../views/About";
import {
  PAUSED_PARAGRAPHS,
  PAUSED_TITLE,
  PAUSED_UPDATES_LINE,
  platformPaused,
  showPlatformPausedNotice,
} from "../lib/platformPause";

function commands(): string[] {
  return mocks.invoke.mock.calls.map(([command]) => command as string);
}

beforeEach(() => {
  mocks.pending = true;
  mocks.snapshot = null;
  mocks.invoke.mockReset();
  mocks.invoke.mockImplementation((command: string) => {
    switch (command) {
      case "platform_paused_notice_pending":
        return Promise.resolve(mocks.pending);
      case "update_state":
        return Promise.resolve(mocks.snapshot);
      default:
        return Promise.resolve(undefined);
    }
  });
});

afterEach(() => {
  cleanup();
  delete window.__SCRIBE_PLATFORM__;
});

describe("platformPaused", () => {
  it("is macOS and Linux, never Windows", () => {
    expect(platformPaused("macos")).toBe(true);
    expect(platformPaused("linux")).toBe(true);
    expect(platformPaused("windows")).toBe(false);
  });

  it("reads the platform the backend injects, Windows when none is", () => {
    expect(platformPaused()).toBe(false);
    window.__SCRIBE_PLATFORM__ = "macos";
    expect(platformPaused()).toBe(true);
    window.__SCRIBE_PLATFORM__ = "linux";
    expect(platformPaused()).toBe(true);
  });
});

describe("the paused notice's wording", () => {
  const all = [PAUSED_TITLE, ...PAUSED_PARAGRAPHS, PAUSED_UPDATES_LINE].join(" ");

  it("says what the owner asked it to say", () => {
    expect(PAUSED_TITLE).toBe("Scribe for macOS and Linux is paused");
    expect(all).toContain("This version keeps working as it is.");
    expect(all).toContain(
      "There will be no updates for macOS or Linux for now. If they come back, Scribe will offer the update in General, under Updates.",
    );
    expect(all).toContain("Scribe continues on Windows");
    expect(all).toContain("may come back later");
  });

  it("has no em dash", () => {
    expect(all).not.toContain("—");
  });
});

describe("PlatformPausedNotice", () => {
  it("never shows on Windows and never asks the backend", async () => {
    await act(async () => {
      render(<PlatformPausedNotice />);
    });
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(commands()).not.toContain("platform_paused_notice_pending");
    act(() => showPlatformPausedNotice());
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  for (const platform of ["macos", "linux"] as const) {
    it(`shows once on ${platform} and remembers when it is closed`, async () => {
      window.__SCRIBE_PLATFORM__ = platform;
      await act(async () => {
        render(<PlatformPausedNotice />);
      });
      const dialog = await screen.findByRole("dialog", { name: PAUSED_TITLE });
      for (const paragraph of PAUSED_PARAGRAPHS) {
        expect(dialog).toHaveTextContent(paragraph);
      }
      expect(screen.getByRole("button", { name: "Scribe's website" })).toBeInTheDocument();

      fireEvent.click(screen.getByRole("button", { name: "Close" }));
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
      expect(commands()).toContain("dismiss_platform_paused_notice");
    });
  }

  it("stays closed once it was closed, and opens again when asked", async () => {
    window.__SCRIBE_PLATFORM__ = "macos";
    mocks.pending = false;
    await act(async () => {
      render(<PlatformPausedNotice />);
    });
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    act(() => showPlatformPausedNotice());
    expect(screen.getByRole("dialog", { name: PAUSED_TITLE })).toBeInTheDocument();
  });

  it("opens the website through openLink", async () => {
    window.__SCRIBE_PLATFORM__ = "linux";
    await act(async () => {
      render(<PlatformPausedNotice />);
    });
    fireEvent.click(await screen.findByRole("button", { name: "Scribe's website" }));
    expect(mocks.invoke).toHaveBeenCalledWith("open_link", {
      url: "https://n8builds.dev/builds/scribe",
    });
  });
});

describe("General > Updates on a paused system", () => {
  it("says updates are paused and offers no check", async () => {
    window.__SCRIBE_PLATFORM__ = "macos";
    await act(async () => {
      render(<UpdatesPanel autoCheckEnabled />);
    });
    expect(screen.getByText(PAUSED_UPDATES_LINE)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Check for updates" })).not.toBeInTheDocument();
    expect(screen.queryByText("Automatically check for updates")).not.toBeInTheDocument();
    expect(commands()).not.toContain("update_check");
  });

  it("opens the notice again from Read the notice", async () => {
    window.__SCRIBE_PLATFORM__ = "linux";
    mocks.pending = false;
    await act(async () => {
      render(
        <>
          <UpdatesPanel />
          <PlatformPausedNotice />
        </>,
      );
    });
    fireEvent.click(screen.getByRole("button", { name: "Read the notice" }));
    expect(screen.getByRole("dialog", { name: PAUSED_TITLE })).toBeInTheDocument();
  });

  // The way back: the engine offers a version only when the feed lists a
  // release for this system, and then the usual card offers the download.
  for (const [platform, hint] of [
    ["macos", "drag it into Applications"],
    ["linux", "Download the new .deb or AppImage"],
  ] as const) {
    it(`offers the download on ${platform} once a release for it is out`, async () => {
      window.__SCRIBE_PLATFORM__ = platform;
      await act(async () => {
        render(
          <UpdatesPanel
            autoCheckEnabled
            autoUpdateInfo={{
              currentVersion: "0.20.0",
              latestVersion: "0.22.0",
              updateAvailable: true,
              releaseUrl: "https://github.com/n8watkins/scribe/releases/latest",
              releaseNotes: null,
            }}
          />,
        );
      });
      expect(screen.queryByText(PAUSED_UPDATES_LINE)).not.toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Download v0.22.0" })).toBeInTheDocument();
      expect(screen.getByText(new RegExp(hint))).toBeInTheDocument();
    });
  }

  it("keeps the paused card while the newest version is not offered", async () => {
    window.__SCRIBE_PLATFORM__ = "linux";
    await act(async () => {
      render(
        <UpdatesPanel
          autoUpdateInfo={{
            currentVersion: "0.20.0",
            latestVersion: "0.20.0",
            updateAvailable: false,
            releaseUrl: "https://github.com/n8watkins/scribe/releases/latest",
            releaseNotes: null,
          }}
        />,
      );
    });
    expect(screen.getByText(PAUSED_UPDATES_LINE)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Download/ })).not.toBeInTheDocument();
  });

  it("keeps the check on Windows", async () => {
    await act(async () => {
      render(<UpdatesPanel autoCheckEnabled />);
    });
    expect(screen.queryByText(PAUSED_UPDATES_LINE)).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Check for updates" })).toBeInTheDocument();
  });
});

describe("About on a paused system", () => {
  it("says updates are paused and opens the notice again", async () => {
    window.__SCRIBE_PLATFORM__ = "macos";
    mocks.pending = false;
    await act(async () => {
      render(
        <>
          <AboutView setActiveView={() => {}} />
          <PlatformPausedNotice />
        </>,
      );
    });
    expect(screen.getByText(/Updates are paused on macOS and Linux\./)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Open General/ })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Read the notice" }));
    expect(screen.getByRole("dialog", { name: PAUSED_TITLE })).toBeInTheDocument();
  });

  it("points to General, not 'paused', once a version for this system is offered", async () => {
    window.__SCRIBE_PLATFORM__ = "macos";
    mocks.snapshot = {
      currentVersion: "0.20.0",
      installInApp: false,
      manualReason: "platform",
      betaChannel: false,
      lastChecked: null,
      available: {
        version: "0.22.0",
        notes: null,
        releaseUrl: "https://github.com/n8watkins/scribe/releases/latest",
        announced: true,
      },
      activity: { kind: "idle" },
    };
    await act(async () => {
      render(<AboutView setActiveView={() => {}} />);
    });
    expect(await screen.findByRole("button", { name: /Open General/ })).toBeInTheDocument();
    expect(screen.queryByText(/Updates are paused/)).not.toBeInTheDocument();
  });

  it("keeps Open General on Windows", async () => {
    await act(async () => {
      render(<AboutView setActiveView={() => {}} />);
    });
    expect(screen.getByRole("button", { name: /Open General/ })).toBeInTheDocument();
    expect(screen.queryByText(/Updates are paused/)).not.toBeInTheDocument();
  });
});
