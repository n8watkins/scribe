/**
 * Which files belong to which day, and what a day holds once all of them are
 * put together.
 *
 * Two rules decide everything here:
 *
 * 1. A note that was removed on any device is never given out. So a day is
 *    only put together when every file that could hold a `removed` line for
 *    it was read whole. If one can't be read, the day is left out and named.
 * 2. No note shows twice. Once a PC shares its notes, it writes all of them
 *    into its own folder, and the older files at the top stay. An older entry
 *    with the same words as a note of the day before, that day or the day
 *    after is that note: the two files can count the day in different time zones.
 */
import { parseBackupDay } from "./day-file";
import type { File, Listing } from "./github";
import { dayOfFile, localTime, pad, parseDeviceDay, settle, validFolder, words, type DeviceDay, type DeviceNote } from "./note-file";

export type Kind = "note" | "dictation";

export interface Entry {
  kind: Kind;
  day: string;
  /** Since midnight, where it was made. It also keeps entries of one minute in their file's order. */
  ms: number;
  /** Tells entries of the same moment apart, and an edited note from what it was. */
  tag: string;
  text: string;
  summary: string | null;
  /** `pc` or `phone`; not known from the older files. */
  device: string | null;
  from: DeviceNote["from"];
  savedBy: string | null;
}

export interface DayFiles {
  day: string;
  backup: File | null;
  dictations: File | null;
  devices: { folder: string; file: File }[];
}

/** Every day that has a file, by its date. Whatever isn't one of Scribe's files is not looked at. */
export function daysOf(listing: Listing): Map<string, DayFiles> {
  const days = new Map<string, DayFiles>();
  const each = (months: Listing["top"], put: (day: DayFiles, file: File) => void) => {
    for (const month of months) {
      for (const { name, type, oid, size } of month.object?.entries ?? []) {
        const day = type === "blob" && oid ? dayOfFile(month.name, name) : null;
        if (!day) continue;
        let files = days.get(day);
        if (!files) days.set(day, (files = { day, backup: null, dictations: null, devices: [] }));
        put(files, { oid: oid!, size: size ?? 0 });
      }
    }
  };
  each(listing.top, (day, file) => (day.backup = file));
  each(listing.transcripts, (day, file) => (day.dictations = file));
  for (const folder of listing.notes) {
    if (!validFolder(folder.name)) continue;
    each(folder.object?.entries ?? [], (day, file) => day.devices.push({ folder: folder.name, file }));
  }
  return days;
}

function neighbors(day: string): string[] {
  const at = new Date(`${day}T00:00:00Z`).getTime();
  return [at - 86_400_000, at + 86_400_000].map((ms) => {
    const date = new Date(ms);
    return `${String(date.getUTCFullYear()).padStart(4, "0")}-${pad(date.getUTCMonth() + 1)}-${pad(date.getUTCDate())}`;
  });
}

/** The files without which a day can't be put together: `own` hold its entries, `beside` only help to know them. */
export function filesFor(day: DayFiles, days: Map<string, DayFiles>, kinds: ReadonlySet<Kind>): { own: File[]; beside: File[] } {
  const own: File[] = [];
  const beside: File[] = [];
  if (kinds.has("note")) {
    own.push(...day.devices.map(({ file }) => file));
    if (day.backup) {
      own.push(day.backup);
      for (const other of neighbors(day.day)) beside.push(...(days.get(other)?.devices ?? []).map(({ file }) => file));
    }
  }
  if (kinds.has("dictation") && day.dictations) own.push(day.dictations);
  return { own, beside };
}

export type NotRead = "newer" | "broken" | "cut off";

/** What a day holds, or why it can't be told. */
export function putTogether(
  day: DayFiles,
  days: Map<string, DayFiles>,
  kinds: ReadonlySet<Kind>,
  texts: ReadonlyMap<string, string | null>,
): Entry[] | NotRead {
  const entries: Entry[] = [];

  if (kinds.has("note")) {
    const here = readDevices(day, texts);
    if (typeof here === "string") return here;
    const removed = new Set(here.flatMap(({ file }) => file.removed));
    const notes = settle(
      here.flatMap(({ folder, file }) =>
        file.notes.filter((note) => localTime(note).day === day.day).map((note) => ({ id: note.id, rev: note.rev, folder, note })),
      ),
      removed,
    );
    for (const { folder, note } of notes) {
      entries.push({
        kind: "note",
        day: day.day,
        ms: localTime(note).ms,
        tag: hash(`${note.id}:${note.rev}`),
        text: note.text,
        summary: note.summary,
        device: folder.slice(0, folder.indexOf("-")),
        from: note.from,
        savedBy: note.savedBy,
      });
    }

    if (day.backup) {
      const text = texts.get(day.backup.oid);
      if (typeof text !== "string") return "cut off";
      const known = new Set(here.flatMap(({ file }) => file.every.flatMap(wordsInBackup)));
      for (const other of neighbors(day.day)) {
        const files = days.get(other);
        const beside = files ? readDevices(files, texts) : [];
        if (typeof beside === "string") return beside;
        for (const { file } of beside) for (const note of file.every) for (const text of wordsInBackup(note)) known.add(text);
      }
      push(entries, "note", day.day, text, known);
    }
  }

  if (kinds.has("dictation") && day.dictations) {
    const text = texts.get(day.dictations.oid);
    if (typeof text !== "string") return "cut off";
    push(entries, "dictation", day.day, text, new Set());
  }
  return entries;
}

function readDevices(day: DayFiles, texts: ReadonlyMap<string, string | null>): { folder: string; file: DeviceDay }[] | NotRead {
  const read: { folder: string; file: DeviceDay }[] = [];
  for (const { folder, file } of [...day.devices].sort((a, b) => (a.folder < b.folder ? -1 : 1))) {
    const text = texts.get(file.oid);
    if (typeof text !== "string") return "cut off";
    const parsed = parseDeviceDay(text);
    if (typeof parsed === "string") return parsed;
    if (parsed.lostRemoval) return "broken";
    read.push({ folder, file: parsed });
  }
  return read;
}

function push(entries: Entry[], kind: Kind, day: string, text: string, known: ReadonlySet<string>): void {
  parseBackupDay(text, kind).forEach((entry, at) => {
    if (known.has(words(entry.text))) return;
    entries.push({
      kind,
      day,
      ms: entry.minutes * 60_000 + Math.min(at, 59_999),
      tag: hash(`${kind}:${entry.text}`),
      text: entry.text,
      summary: entry.summary,
      device: null,
      from: null,
      savedBy: null,
    });
  });
}

/** A note's words as they come back from an older file, where a quote can look like a summary and a time like another entry. */
function wordsInBackup(note: DeviceNote): string[] {
  if (!note.text.includes("\n>") && !note.text.includes("**")) return [note.text];
  return parseBackupDay(`**1:00 AM**\n\n${note.text}\n`, "note").map((entry) => words(entry.text));
}

/** A short name for a text (FNV-1a). It protects nothing, it only tells texts apart. */
export function hash(text: string): string {
  let value = 0x811c9dc5;
  for (let at = 0; at < text.length; at += 1) value = Math.imul(value ^ text.charCodeAt(at), 0x01000193);
  return (value >>> 0).toString(16).padStart(8, "0");
}
