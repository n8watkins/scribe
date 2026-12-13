import { currentPlatform, type Platform } from "./platform";

/**
 * Scribe for macOS and Linux is paused (the owner's decision, 2026-12-13):
 * Scribe goes on as a Windows app, and this app on macOS and Linux keeps
 * working as it is, with no updates for now. The backend agrees
 * (`app/src-tauri/src/platform_pause.rs`): it never checks the update feed
 * there and remembers when the notice was closed.
 */

/** Scribe's page on the website. */
export const SCRIBE_WEBSITE_URL = "https://n8builds.dev/builds/scribe";

/** Every release, the last macOS and Linux one among them. */
export const RELEASES_URL = "https://github.com/n8watkins/scribe/releases";

/** Whether Scribe on `platform` is paused: macOS and Linux, never Windows. */
export function platformPaused(platform: Platform = currentPlatform()): boolean {
  return platform !== "windows";
}

/** The notice's title. */
export const PAUSED_TITLE = "Scribe for macOS and Linux is paused";

/** The notice's text, one paragraph each. */
export const PAUSED_PARAGRAPHS = [
  "Scribe is focusing on Windows for now, so the macOS and Linux versions are paused.",
  "This version keeps working as it is. Your dictations, history and settings stay on this computer.",
  "There will be no updates for macOS or Linux for now, so Scribe no longer checks for them.",
  "Scribe continues on Windows, and the macOS and Linux versions may come back later. The website and the releases page will say when.",
];

/** The one line General > Updates and About show in place of updates. */
export const PAUSED_UPDATES_LINE = "Updates are paused on macOS and Linux.";

const SHOW_EVENT = "scribe:show-platform-paused";

/** Opens the notice again (from About or General > Updates). */
export function showPlatformPausedNotice(): void {
  window.dispatchEvent(new Event(SHOW_EVENT));
}

/** Calls `open` whenever something asks for the notice; returns the unsubscribe. */
export function onShowPlatformPausedNotice(open: () => void): () => void {
  window.addEventListener(SHOW_EVENT, open);
  return () => window.removeEventListener(SHOW_EVENT, open);
}
