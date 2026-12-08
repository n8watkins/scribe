import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { UpdateCheckResult } from "../backend";
import type { UpdateOverlayState } from "../components/UpdateOverlay";
import { currentPlatform } from "./platform";

/**
 * The engine owns updates (crates/scribe-core/src/updates.rs): it checks at
 * launch and every six hours, installs on Windows (natively, with the plugin
 * as the stable build's fallback, never mid-dictation), and announces new
 * versions. The webview only shows its state and asks for a check or an
 * install. It imports no updater or process package.
 */

/** The `scribe:update-state` event, and the `update_state` command's answer. */
export const UPDATE_STATE_EVENT = "scribe:update-state";

/** What the updater is doing. `automatic` is the launch install nobody
 * clicked, which shows on the full-window update screen. */
export type UpdateActivity =
  | { kind: "idle" }
  | {
      kind: "downloading";
      version: string | null;
      percent: number | null;
      automatic: boolean;
    }
  | { kind: "waiting"; version: string; automatic: boolean }
  | { kind: "installing"; version: string; automatic: boolean }
  | {
      kind: "failed";
      version: string | null;
      message: string;
      automatic: boolean;
    };

export type AvailableUpdate = {
  version: string;
  notes: string | null;
  releaseUrl: string;
  /** The engine sent its notification; the app shows its toast once. */
  announced: boolean;
};

export type UpdateSnapshot = {
  currentVersion: string;
  /** Windows installs updates from inside Scribe, except an MSI install. */
  installInApp: boolean;
  /** Why this copy links to the release instead. */
  manualReason: "msi" | "platform" | null;
  /** This copy may take beta versions (stable Scribe that installs its own
   * updates), so General > Updates shows "Get beta versions". */
  betaChannel: boolean;
  /** When the last check answered (ms since 1970). */
  lastChecked: number | null;
  available: AvailableUpdate | null;
  activity: UpdateActivity;
};

export function getUpdateState(): Promise<UpdateSnapshot> {
  return invoke("update_state");
}

/** Checks the feed. `background` is the window's focus check: it honors
 * "Automatically check for updates" and lets the engine announce. */
export function checkForUpdates(background: boolean): Promise<UpdateCheckResult> {
  return invoke("update_check", { background });
}

/** Starts installing the newest update; progress arrives as events. */
export function installUpdate(): Promise<void> {
  return invoke("update_install");
}

/** The updater's state, kept current from its event. `null` until the
 * engine answers (and in tests and previews without a backend). */
export function useUpdateSnapshot(): UpdateSnapshot | null {
  const [snapshot, setSnapshot] = useState<UpdateSnapshot | null>(null);
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | null = null;
    // Listen first, so a change between the two is never missed; the first
    // answer never overwrites an event that came in before it.
    let heard = false;
    void listen<UpdateSnapshot>(UPDATE_STATE_EVENT, (event) => {
      heard = true;
      setSnapshot(event.payload);
    })
      .then((stop) => {
        if (disposed) {
          stop();
        } else {
          unlisten = stop;
        }
      })
      .catch(() => {})
      .finally(() => {
        void getUpdateState()
          .then((state) => {
            if (!disposed && !heard) {
              setSnapshot(state);
            }
          })
          .catch(() => {});
      });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);
  return snapshot;
}

/** The chip's and the panel's view of the newest release. */
export function updateInfoFrom(
  snapshot: UpdateSnapshot | null,
): UpdateCheckResult | null {
  if (!snapshot?.available) {
    return null;
  }
  return {
    currentVersion: snapshot.currentVersion,
    latestVersion: snapshot.available.version,
    updateAvailable: true,
    releaseUrl: snapshot.available.releaseUrl,
    releaseNotes: snapshot.available.notes,
  };
}

/** An activity's identity by content, so a later event carrying the same
 * activity (a check that changed something else) is the same one. */
export function activityKey(activity: UpdateActivity): string {
  return JSON.stringify(activity);
}

/** The full-window update screen for an automatic install, or null. */
export function overlayStateFrom(
  activity: UpdateActivity | undefined,
): UpdateOverlayState | null {
  if (!activity || activity.kind === "idle" || !activity.automatic) {
    return null;
  }
  switch (activity.kind) {
    case "downloading":
      return {
        phase: "downloading",
        version: activity.version ?? undefined,
        percent: activity.percent,
      };
    case "waiting":
      // Ready, held until the dictation ends.
      return { phase: "preparing", version: activity.version };
    case "installing":
      return { phase: "restarting", version: activity.version };
    case "failed":
      return {
        phase: "error",
        version: activity.version ?? undefined,
        message: `${activity.message} You can still install it from General, under Updates.`,
      };
  }
}

/** The Updates panel's status line for an install in progress, or null. */
export function installStatusFrom(activity: UpdateActivity | undefined): string | null {
  switch (activity?.kind) {
    case "downloading":
      return activity.percent === null
        ? "Downloading update..."
        : `Downloading update... ${Math.round(activity.percent)}%`;
    case "waiting":
      return "Ready. Installs when your dictation finishes.";
    case "installing":
      return "Installing... the app will restart.";
    default:
      return null;
  }
}

/**
 * Whether new versions download and install from inside the app, before the
 * engine has answered: only the Windows build has a signed package (an MSI
 * install says otherwise once the engine answers).
 */
/** A beta version (a release candidate such as 0.18.0-rc.1), as the engine
 * tells one apart (`is_release_candidate` in updates.rs). */
export function isBetaVersion(version: string): boolean {
  return /^v?\d+\.\d+\.\d+-rc\.(0|[1-9]\d*)$/.test(version);
}

export function updatesInstallInApp(snapshot?: UpdateSnapshot | null): boolean {
  return snapshot ? snapshot.installInApp : currentPlatform() === "windows";
}
