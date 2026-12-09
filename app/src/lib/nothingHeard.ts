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
