import { useCallback, useEffect, useState } from "react";
import { ExternalLink } from "lucide-react";
import {
  dismissPlatformPausedNotice,
  openLink,
  openReleasePage,
  platformPausedNoticePending,
} from "../backend";
import {
  onShowPlatformPausedNotice,
  PAUSED_PARAGRAPHS,
  PAUSED_TITLE,
  platformPaused,
  RELEASES_URL,
  SCRIBE_WEBSITE_URL,
} from "../lib/platformPause";
import { InfoDialog } from "./modal";

/** The two links the notice and its short forms offer. */
export function PlatformPausedLinks() {
  return (
    <div className="modal-links">
      <button
        className="ghost-button"
        onClick={() => void openLink(SCRIBE_WEBSITE_URL).catch(() => {})}
        type="button"
      >
        <ExternalLink aria-hidden="true" size={15} />
        Scribe's website
      </button>
      <button
        className="ghost-button"
        onClick={() => void openReleasePage(RELEASES_URL).catch(() => {})}
        type="button"
      >
        <ExternalLink aria-hidden="true" size={15} />
        Releases on GitHub
      </button>
    </div>
  );
}

/**
 * "Scribe for macOS and Linux is paused", inside Scribe's own window, on
 * macOS and Linux: once ever, from the first start until it is closed (no
 * later version shows it again), and again whenever About or General >
 * Updates asks for it. It
 * never opens a window or takes the focus from another app: it is part of
 * the dashboard page and shows when the user opens Scribe. Windows never
 * renders it.
 */
export function PlatformPausedNotice() {
  const paused = platformPaused();
  const [open, setOpen] = useState(false);

  useEffect(() => {
    if (!paused) {
      return;
    }
    let cancelled = false;
    void platformPausedNoticePending()
      .then((pending) => {
        if (!cancelled && pending) {
          setOpen(true);
        }
      })
      .catch(() => {});
    const stop = onShowPlatformPausedNotice(() => setOpen(true));
    return () => {
      cancelled = true;
      stop();
    };
  }, [paused]);

  const close = useCallback(() => {
    setOpen(false);
    void dismissPlatformPausedNotice().catch(() => {});
  }, []);

  if (!paused) {
    return null;
  }

  return (
    <InfoDialog onClose={close} open={open} title={PAUSED_TITLE}>
      {PAUSED_PARAGRAPHS.map((text) => (
        <p className="modal-message" key={text}>
          {text}
        </p>
      ))}
      <PlatformPausedLinks />
    </InfoDialog>
  );
}
