import type { ToastNotice } from "../types";

/**
 * The toast stack after `notice` arrives, at most `max` long. A newer notice
 * with the same action replaces the older one (the action works on the
 * latest thing, "Transcribe anyway" on the last recording, so two buttons
 * would do the same). A notice with an action is never pushed out by plain
 * ones: the oldest plain notice goes first.
 */
export function stackToasts(
  prev: ToastNotice[],
  notice: ToastNotice,
  max: number,
): ToastNotice[] {
  const next = [
    ...prev.filter(
      (existing) =>
        !notice.action || existing.action?.label !== notice.action.label,
    ),
    notice,
  ];
  while (next.length > max) {
    const plain = next.findIndex((existing) => !existing.action);
    next.splice(plain === -1 ? 0 : plain, 1);
  }
  return next;
}

/**
 * Where "Transcribe anyway" put the text, said the way a dictation's text is
 * kept: a note goes to Notes, a dictation to History when History is on, and
 * otherwise only to the last transcript (Paste last, Copy last), as any
 * dictation with History off.
 */
export function transcribedAnywayMessage(
  text: string,
  isNote: boolean,
  historyEnabled: boolean,
): string {
  if (isNote) {
    return `Saved to Notes: “${text}”`;
  }
  if (historyEnabled) {
    return `Saved to History: “${text}”`;
  }
  return `History is off, so it is not saved there. Paste last has it: “${text}”`;
}
