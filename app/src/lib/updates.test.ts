import { afterEach, describe, expect, it } from "vitest";
import {
  installStatusFrom,
  isBetaVersion,
  overlayStateFrom,
  updateInfoFrom,
  updatesInstallInApp,
  type UpdateSnapshot,
} from "./updates";

afterEach(() => {
  delete window.__SCRIBE_PLATFORM__;
});

const snapshot = (patch: Partial<UpdateSnapshot> = {}): UpdateSnapshot => ({
  currentVersion: "0.98.0",
  installInApp: true,
  manualReason: null,
  betaChannel: true,
  lastChecked: 1_700_000_000_000,
  available: {
    version: "0.99.0",
    notes: "Fixes",
    releaseUrl: "https://github.com/n8watkins/scribe/releases/latest",
    announced: true,
  },
  activity: { kind: "idle" },
  ...patch,
});

describe("updateInfoFrom", () => {
  it("shows the engine's newest release as the chip's update", () => {
    expect(updateInfoFrom(snapshot())).toEqual({
      currentVersion: "0.98.0",
      latestVersion: "0.99.0",
      updateAvailable: true,
      releaseUrl: "https://github.com/n8watkins/scribe/releases/latest",
      releaseNotes: "Fixes",
    });
  });

  it("is nothing while up to date or before the engine answers", () => {
    expect(updateInfoFrom(snapshot({ available: null }))).toBeNull();
    expect(updateInfoFrom(null)).toBeNull();
  });
});

describe("overlayStateFrom", () => {
  it("shows only an automatic install, phase by phase", () => {
    expect(overlayStateFrom({ kind: "idle" })).toBeNull();
    expect(overlayStateFrom(undefined)).toBeNull();
    expect(
      overlayStateFrom({ kind: "downloading", version: "0.99.0", percent: null, automatic: false }),
    ).toBeNull();
    expect(
      overlayStateFrom({ kind: "downloading", version: "0.99.0", percent: 40, automatic: true }),
    ).toEqual({ phase: "downloading", version: "0.99.0", percent: 40 });
    expect(overlayStateFrom({ kind: "waiting", version: "0.99.0", automatic: true })).toEqual({
      phase: "preparing",
      version: "0.99.0",
    });
    expect(overlayStateFrom({ kind: "installing", version: "0.99.0", automatic: true })).toEqual({
      phase: "restarting",
      version: "0.99.0",
    });
    expect(
      overlayStateFrom({
        kind: "failed",
        version: "0.99.0",
        message: "The update could not be installed.",
        automatic: true,
      }),
    ).toEqual({
      phase: "error",
      version: "0.99.0",
      message:
        "The update could not be installed. You can still install it from General, under Updates.",
    });
  });
});

describe("installStatusFrom", () => {
  it("words each step of an install", () => {
    expect(
      installStatusFrom({ kind: "downloading", version: null, percent: null, automatic: false }),
    ).toBe("Downloading update...");
    expect(
      installStatusFrom({ kind: "downloading", version: "0.99.0", percent: 41.6, automatic: false }),
    ).toBe("Downloading update... 42%");
    expect(installStatusFrom({ kind: "waiting", version: "0.99.0", automatic: false })).toBe(
      "Ready. Installs when your dictation finishes.",
    );
    expect(installStatusFrom({ kind: "installing", version: "0.99.0", automatic: false })).toBe(
      "Installing... the app will restart.",
    );
    expect(installStatusFrom({ kind: "idle" })).toBeNull();
  });
});

describe("isBetaVersion", () => {
  it("knows a release candidate as the engine does", () => {
    expect(isBetaVersion("0.18.0-rc.1")).toBe(true);
    expect(isBetaVersion("0.18.0-rc.12")).toBe(true);
    expect(isBetaVersion("0.18.0")).toBe(false);
    expect(isBetaVersion("0.16.4-75")).toBe(false);
    expect(isBetaVersion("0.18.0-beta.1")).toBe(false);
  });
});

describe("updatesInstallInApp", () => {
  it("follows the engine: an MSI install links to the release", () => {
    expect(updatesInstallInApp(snapshot())).toBe(true);
    expect(updatesInstallInApp(snapshot({ installInApp: false, manualReason: "msi" }))).toBe(false);
  });

  it.each(["macos", "linux"])("is off on %s before the engine answers", (platform) => {
    window.__SCRIBE_PLATFORM__ = platform;
    expect(updatesInstallInApp()).toBe(false);
  });

  it("is on for Windows before the engine answers", () => {
    expect(updatesInstallInApp(null)).toBe(true);
  });
});

/** The webview has no updater of its own any more: the engine installs
 * (docs/NATIVE-PHASE2.md, step 7, item 8). */
describe("the webview's packages", () => {
  const sources = import.meta.glob("../**/*.{ts,tsx}", {
    query: "?raw",
    import: "default",
    eager: true,
  }) as Record<string, string>;

  it("import no updater or process plugin", () => {
    // Written in pieces so this test does not find itself.
    const banned = ["@tauri-apps/plugin-" + "updater", "@tauri-apps/plugin-" + "process"];
    const offenders = Object.entries(sources)
      .filter(([, source]) => banned.some((name) => source.includes(name)))
      .map(([path]) => path);
    expect(offenders).toEqual([]);
    expect(Object.keys(sources)).toContain("../App.tsx");
  });
});
