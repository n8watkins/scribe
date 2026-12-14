import { useState } from "react";
import { Download, ExternalLink, RefreshCw } from "lucide-react";
import {
  commandErrorMessage,
  openReleasePage,
  type UpdateCheckResult,
} from "../backend";
import { forPlatform } from "../lib/platform";
import {
  PAUSED_UPDATES_LINE,
  platformPaused,
  showPlatformPausedNotice,
} from "../lib/platformPause";
import { PlatformPausedLinks } from "./PlatformPausedNotice";
import {
  checkForUpdates,
  installStatusFrom,
  installUpdate,
  isBetaVersion,
  updatesInstallInApp,
  useUpdateSnapshot,
  type UpdateActivity,
} from "../lib/updates";
import { BlockedNote, SectionPanel } from "./layout";
import { Toggle } from "./primitives";
import { ReleaseNotesBody } from "./ReleaseNotes";
import "../views/about.css";

const RELEASES_URL = "https://github.com/n8watkins/scribe/releases";
/** General > Updates: whether Scribe is current, the install or download
 * button when it isn't, and the automatic check and install switches. */
export function UpdatesPanel({
  lastUpdateCheck,
  autoUpdateInfo,
  autoCheckEnabled,
  onToggleAutoCheck,
  autoInstallEnabled,
  onToggleAutoInstall,
  betaEnabled,
  onToggleBeta,
}: {
  /** Timestamp (ms) of the last successful background update poll, so the
   * polling is observable here. */
  lastUpdateCheck?: number | null;
  /** Latest auto-detected update from the app's background poll, so an
   * available update always shows here without a manual check. */
  autoUpdateInfo?: UpdateCheckResult | null;
  autoCheckEnabled?: boolean;
  onToggleAutoCheck?: (enabled: boolean) => void;
  autoInstallEnabled?: boolean;
  onToggleAutoInstall?: (enabled: boolean) => void;
  /** "Get beta versions" (`betaUpdates`). */
  betaEnabled?: boolean;
  onToggleBeta?: (enabled: boolean) => void;
}) {
  const [checking, setChecking] = useState(false);
  const [updateResult, setUpdateResult] = useState<UpdateCheckResult | null>(
    null,
  );
  const [updateError, setUpdateError] = useState<string | null>(null);
  // The engine installs; this shows what it is doing.
  const snapshot = useUpdateSnapshot();
  const activity = snapshot?.activity;
  // The engine's state when Install was clicked: the click counts as
  // "installing" until that state moves on.
  const [clickedDuring, setClickedDuring] = useState<
    UpdateActivity | undefined | false
  >(false);
  const requested = clickedDuring !== false && clickedDuring === activity;
  const installing =
    requested ||
    activity?.kind === "downloading" ||
    activity?.kind === "waiting" ||
    activity?.kind === "installing";
  const installStatus = installStatusFrom(activity);
  const installError =
    activity?.kind === "failed" && !activity.automatic ? activity.message : null;

  const handleCheckForUpdate = async () => {
    if (checking) {
      return;
    }
    setChecking(true);
    setUpdateError(null);
    setUpdateResult(null);
    try {
      setUpdateResult(await checkForUpdates(false));
    } catch (cause) {
      setUpdateError(commandErrorMessage(cause));
    } finally {
      setChecking(false);
    }
  };

  const handleInstallUpdate = async () => {
    if (installing) {
      return;
    }
    setClickedDuring(activity);
    setUpdateError(null);
    try {
      // Returns at once: the engine downloads, checks and installs, and its
      // state says how far it got.
      await installUpdate();
    } catch (cause) {
      setUpdateError(commandErrorMessage(cause));
      setClickedDuring(false);
    }
  };

  // Prefer a manual check result if the user just ran one, otherwise fall back
  // to the app's background-poll result so an available update always shows here
  // (even after dismissing the topbar chip).
  // A beta version found while "Get beta versions" was on is not offered
  // once it is off: it goes at once, not at the next check (which then
  // reads the stable feed alone).
  const found = updateResult ?? autoUpdateInfo ?? null;
  const effectiveUpdate =
    found?.updateAvailable &&
    betaEnabled !== true &&
    isBetaVersion(found.latestVersion)
      ? null
      : found;
  const inAppInstall = updatesInstallInApp(snapshot);
  const msiInstall = snapshot?.manualReason === "msi";
  // Only the engine knows whether this copy may take beta versions; until
  // it answers, the switch stays hidden.
  const betaOffered = snapshot?.betaChannel === true;

  const updateStatus =
    updateError ??
    installStatus ??
    installError ??
    (effectiveUpdate
      ? effectiveUpdate.updateAvailable
        ? `You're on an old version. v${effectiveUpdate.latestVersion} is available.`
        : "You're on the latest version."
      : "Scribe checks GitHub for new versions.");

  // macOS and Linux: Scribe is paused there. The engine still checks, but
  // offers a version only when the feed lists a release for this system
  // (`UpdateOs` in updates.rs), so this card shows until one does; then the
  // usual card below offers the download.
  if (platformPaused() && !effectiveUpdate?.updateAvailable) {
    return (
      <SectionPanel
        icon={<RefreshCw aria-hidden="true" size={16} />}
        title="Updates"
      >
        <div className="about-block updates-block">
          <strong className="updates-status">{PAUSED_UPDATES_LINE}</strong>
          <small className="about-autoinstall-hint">
            This version keeps working as it is. Scribe continues on Windows,
            and the macOS and Linux versions may come back later. If they
            do, Scribe will tell you here.
          </small>
          <div className="about-block-actions">
            <button
              className="secondary-button about-update-button"
              onClick={showPlatformPausedNotice}
              type="button"
            >
              Read the notice
            </button>
          </div>
          <PlatformPausedLinks />
        </div>
      </SectionPanel>
    );
  }

  return (
    <SectionPanel
      icon={<RefreshCw aria-hidden="true" size={16} />}
      title="Updates"
    >
          <div className="about-block updates-block">
            <strong className="updates-status">{updateStatus}</strong>
            {effectiveUpdate?.updateAvailable && effectiveUpdate.releaseNotes ? (
              <ReleaseNotesBody
                className="update-notes about-update-notes"
                markdown={effectiveUpdate.releaseNotes}
              />
            ) : null}
            <small className="about-update-poll">
              {autoCheckEnabled === false
                ? "Automatic checks are off"
                : "Checks automatically"}
              {lastUpdateCheck
                ? ` · last checked ${new Date(lastUpdateCheck).toLocaleTimeString()}`
                : ""}
            </small>
            <div className="about-block-actions">
              {effectiveUpdate?.updateAvailable ? (
                inAppInstall ? (
                  <button
                    className="primary-button about-update-button"
                    disabled={installing}
                    onClick={() => void handleInstallUpdate()}
                    type="button"
                  >
                    <Download aria-hidden="true" size={15} />
                    {installing
                      ? "Installing..."
                      : `Install v${effectiveUpdate.latestVersion}`}
                  </button>
                ) : (
                  <button
                    className="primary-button about-update-button"
                    onClick={() => void openReleasePage(effectiveUpdate.releaseUrl)}
                    type="button"
                  >
                    <Download aria-hidden="true" size={15} />
                    {`Download v${effectiveUpdate.latestVersion}`}
                  </button>
                )
              ) : null}
              <button
                className="secondary-button about-update-button"
                disabled={checking}
                onClick={() => void handleCheckForUpdate()}
                type="button"
              >
                {checking ? "Checking..." : "Check for updates"}
              </button>
              <button
                className="ghost-button about-update-button"
                onClick={() => void openReleasePage(RELEASES_URL)}
                type="button"
              >
                <ExternalLink aria-hidden="true" size={15} />
                View releases
              </button>
            </div>
            <div className="about-autocheck">
              <span>Automatically check for updates</span>
              <Toggle
                checked={autoCheckEnabled ?? true}
                label="Automatically check for updates"
                onChange={(enabled) => onToggleAutoCheck?.(enabled)}
              />
            </div>
            {inAppInstall ? (
              <>
                <div className="about-autocheck about-autoinstall">
                  <span>Install updates automatically</span>
                  <Toggle
                    checked={autoInstallEnabled ?? true}
                    disabled={autoCheckEnabled === false}
                    label="Install updates automatically"
                    onChange={(enabled) => onToggleAutoInstall?.(enabled)}
                  />
                </div>
                {autoCheckEnabled === false ? (
                  <BlockedNote
                    blocked={{
                      reason:
                        "Off because Automatically check for updates is off.",
                    }}
                  />
                ) : (
                  <small className="about-autoinstall-hint">
                    Installs new versions on launch, with a Scribe screen and
                    no Windows installer popups.
                  </small>
                )}
                {betaOffered ? (
                  <>
                    <div className="about-autocheck">
                      <span>Get beta versions</span>
                      <Toggle
                        checked={betaEnabled ?? false}
                        label="Get beta versions"
                        onChange={(enabled) => onToggleBeta?.(enabled)}
                      />
                    </div>
                    <small className="about-autoinstall-hint">
                      {betaEnabled
                        ? "You get the next version early, before it is final. Turn this off to go back to regular releases: Scribe keeps this version until a regular release is newer."
                        : "Try the next version early, before it is final. Beta versions update like regular ones, and the final release replaces them."}
                    </small>
                  </>
                ) : null}
              </>
            ) : (
              <small className="about-autoinstall-hint">
                {forPlatform({
                  windows: msiInstall
                    ? "This copy was installed with the MSI package, so Scribe doesn't install updates itself. Download the new MSI from the release and run it."
                    : "",
                  macos:
                    "The macOS build doesn't install updates itself. Download the new version and drag it into Applications to replace this one.",
                  linux:
                    "The Linux build doesn't install updates itself. Download the new .deb or AppImage and install it over this one.",
                })}
              </small>
            )}
          </div>

    </SectionPanel>
  );
}
