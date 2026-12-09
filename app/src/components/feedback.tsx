import { AlertCircle, CheckCircle2, Info, RefreshCw, X } from "lucide-react";
import type { ToastNotice } from "../types";

/**
 * One notice. A notice with an action ("Transcribe anyway") also has a
 * dismiss button and stays until one of them is used (or Escape is pressed
 * inside it); using the action dismisses it.
 */
export function Toast({
  notice,
  onDismiss,
}: {
  notice: ToastNotice;
  onDismiss?: () => void;
}) {
  return (
    <div
      className={`toast-notice ${notice.tone}`}
      role={notice.tone === "error" ? "alert" : "status"}
      onKeyDown={(event) => {
        if (notice.action && event.key === "Escape") {
          onDismiss?.();
        }
      }}
    >
      {notice.tone === "error" ? (
        <AlertCircle aria-hidden="true" size={16} />
      ) : (
        <CheckCircle2 aria-hidden="true" size={16} />
      )}
      <span>{notice.message}</span>
      {notice.action ? (
        <>
          <button
            type="button"
            className="toast-action"
            onClick={() => {
              notice.action?.run();
              onDismiss?.();
            }}
          >
            {notice.action.label}
          </button>
          <button
            type="button"
            className="toast-dismiss"
            aria-label="Dismiss"
            title="Dismiss"
            onClick={() => onDismiss?.()}
          >
            <X aria-hidden="true" size={14} />
          </button>
        </>
      ) : null}
    </div>
  );
}

export function LoadingPanel() {
  return (
    <article className="panel-card loading-panel">
      <RefreshCw aria-hidden="true" size={18} />
      <span>Loading dashboard data from Scribe commands...</span>
    </article>
  );
}

export function ErrorPanel({
  message,
  onRetry,
}: {
  message: string | null;
  onRetry: () => Promise<void>;
}) {
  return (
    <article className="panel-card error-panel">
      <AlertCircle aria-hidden="true" size={18} />
      <div>
        <strong>Could not load backend data</strong>
        <p>{message ?? "The Tauri command layer did not return data."}</p>
      </div>
      <button className="secondary-button" onClick={() => void onRetry()} type="button">
        <RefreshCw aria-hidden="true" size={15} />
        Retry
      </button>
    </article>
  );
}

export function InlineError({
  message,
  onRetry,
}: {
  message: string;
  onRetry: () => Promise<void>;
}) {
  return (
    <div className="inline-error">
      <AlertCircle aria-hidden="true" size={16} />
      <span>{message}</span>
      <button className="compact-action" onClick={() => void onRetry()} type="button">
        Refresh
      </button>
    </div>
  );
}

export function EmptyState({ message }: { message: string }) {
  return (
    <div className="empty-state">
      <Info aria-hidden="true" size={16} />
      <span>{message}</span>
    </div>
  );
}
