/**
 * Reads the backup's older files, `2026-06/2026-06-12.md` for notes and
 * `transcripts/2026-06/2026-06-12.md` for dictations: a time in bold, then
 * the words. The same reading as `crates/scribe-core/src/day_file.rs`.
 */
import { trim } from "./note-file";

export interface BackupEntry {
  /** Minutes since midnight. */
  minutes: number;
  text: string;
  summary: string | null;
}

/** `**3:51 PM**`, the whole line, in minutes since midnight. */
function timeLine(line: string): number | null {
  if (!line.startsWith("**")) return null;
  const parts = /^\*\*(\d{1,2}):(\d\d) (AM|PM)\*\*$/.exec(line);
  if (!parts) return null;
  const [hour, minute] = [Number(parts[1]), Number(parts[2])];
  if (hour < 1 || hour > 12 || minute > 59) return null;
  return (hour % 12) * 60 + minute + (parts[3] === "PM" ? 720 : 0);
}

export function parseBackupDay(text: string, kind: "note" | "dictation"): BackupEntry[] {
  const entries: { minutes: number; body: string[] }[] = [];
  for (const raw of text.split("\n")) {
    const line = raw.endsWith("\r") ? raw.slice(0, -1) : raw;
    const minutes = timeLine(line);
    if (minutes !== null) entries.push({ minutes, body: [] });
    else entries.at(-1)?.body.push(line);
  }
  return entries.flatMap(({ minutes, body }) => {
    const whole = trim(body.join("\n"));
    if (!whole) return [];
    return [{ minutes, ...(kind === "note" ? splitSummary(whole) : { text: whole, summary: null }) }];
  });
}

/** Only quoted lines at the end with a blank one before them are a summary. */
function splitSummary(body: string): { text: string; summary: string | null } {
  const lines = body.split("\n");
  let first = lines.length;
  while (first > 1 && lines[first - 1]!.startsWith(">")) first -= 1;
  if (first === lines.length || first < 2 || lines[first - 1] !== "") return { text: body, summary: null };
  return {
    text: trim(lines.slice(0, first).join("\n")),
    summary: lines.slice(first).map((line) => line.replace(/^> ?/, "")).join("\n"),
  };
}
