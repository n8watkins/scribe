/**
 * Reads the files in which Scribe's devices share their notes,
 * `notes/<device>/2026-12/2026-12-28.md`. This is the reading half of
 * `crates/scribe-core/src/note_file.rs`, and `docs/NOTE-SYNC.md` describes
 * the format. `test/note-files/` is a copy of the examples that both must
 * read alike.
 *
 * What comes from the repository is untrusted, so reading never fails on one
 * bad note and takes time in proportion to the file.
 */

export interface DeviceNote {
  id: string;
  /** When it was made, as a moment and as the file writes it. */
  madeMs: number;
  made: string;
  /** Minutes from UTC where it was made. */
  offset: number | null;
  rev: number;
  from: "spoken" | "combined" | "assistant" | null;
  savedBy: string | null;
  started: string | null;
  stopped: string | null;
  text: string;
  summary: string | null;
}

export interface DeviceDay {
  /** One for each id: the highest `rev`, and none that was removed here. */
  notes: DeviceNote[];
  removed: string[];
  /** Notes and lines that could not be read. */
  unread: number;
  /** One of those lines said that a note was removed, and nobody can tell which. */
  lostRemoval: boolean;
  /**
   * Every note that could be read, also the older copies and the removed
   * ones. Never to be shown: with it, the same words are known again in the
   * files of an older Scribe.
   */
  every: DeviceNote[];
}

export type Unreadable = "newer" | "broken";

const FORMAT = 1;
const MAX_FILE_BYTES = 10 * 1024 * 1024;
const MAX_TEXT_BYTES = 5 * 1024 * 1024;
const FURTHEST_OFFSET = 14 * 60;

// Unicode's White_Space. JavaScript's own `trim` and `\s` take U+FEFF too and leave U+0085.
const SPACE = "\\t-\\r \\x85\\xa0\\u1680\\u2000-\\u200a\\u2028\\u2029\\u202f\\u205f\\u3000";
const NOT_SPACE = new RegExp(`[^${SPACE}]`);
const IS_SPACE = new RegExp(`[${SPACE}]`);

export function trim(text: string): string {
  let start = 0;
  let end = text.length;
  while (start < end && IS_SPACE.test(text[start]!)) start += 1;
  while (end > start && IS_SPACE.test(text[end - 1]!)) end -= 1;
  return text.slice(start, end);
}

const isBlank = (text: string) => !NOT_SPACE.test(text);

const ODD = /[\x00-\x08\x0b-\x1f\x7f-\x9f]/;

/** Line ends as `\n`, and no other control characters except tabs. */
function plain(text: string): string {
  if (!ODD.test(text)) return text;
  return (
    text
      .replace(/\r\n?|[\x0b\x0c\x85]/g, "\n")
            .replace(/[\x00-\x08\x0e-\x1f\x7f-\x9f]/g, "")
  );
}

/** Words as a file holds them. */
export const words = (text: string): string => trim(plain(text));

/** Takes away the `\` that keeps a line of a text from looking like the format. */
function unguard(line: string): string {
  if (!line.includes("\\<!--")) return line;
  const guarded = /^([ \t]*)\\(\\*<!--)/.exec(line);
  return guarded ? guarded[1]! + line.slice(guarded[1]!.length + 1) : line;
}

/** The JSON in a line `<kind> {...} -->`. */
function commentJson(line: string, kind: string): Record<string, unknown> | null {
  if (!line.startsWith(kind)) return null;
  const rest = line.slice(kind.length);
  if (rest[0] !== " " && rest[0] !== "\t") return null;
  const inside = trim(rest);
  if (!inside.endsWith("-->")) return null;
  try {
    const value: unknown = JSON.parse(inside.slice(0, -3));
    return value !== null && typeof value === "object" && !Array.isArray(value) ? (value as Record<string, unknown>) : null;
  } catch {
    return null;
  }
}

const utf8 = new TextEncoder();
/** At most this many bytes; counted only when it could be more. */
const shorter = (text: string, most: number) => text.length * 3 <= most || utf8.encode(text).length <= most;

/** A moment as RFC 3339 writes it, in milliseconds. */
function moment(value: unknown): number | null {
  if (typeof value !== "string") return null;
  const parts = /^(\d{4})-(\d\d)-(\d\d)[Tt ](\d\d):(\d\d):(\d\d)(\.\d+)?([Zz]|[+-]\d\d:\d\d)$/.exec(value);
  if (!parts) return null;
  const [, year, month, day, hour, minute, second, fraction, zone] = parts;
  if (!isDate(Number(year), Number(month), Number(day))) return null;
  if (Number(hour) > 23 || Number(minute) > 59 || Number(second) > 60) return null;
  let offset = 0;
  if (zone !== "Z" && zone !== "z") {
    const [hours, minutes] = [Number(zone!.slice(1, 3)), Number(zone!.slice(4))];
    if (hours > 23 || minutes > 59) return null;
    offset = (zone![0] === "-" ? -1 : 1) * (hours * 60 + minutes);
  }
  const at = new Date(0);
  at.setUTCFullYear(Number(year), Number(month) - 1, Number(day));
  at.setUTCHours(Number(hour), Number(minute) - offset, Number(second), Math.floor(Number(`0${fraction ?? ""}`) * 1000));
  return at.getTime();
}

export function isDate(year: number, month: number, day: number): boolean {
  if (year < 1 || month < 1 || month > 12 || day < 1) return false;
  const leap = (year % 4 === 0 && year % 100 !== 0) || year % 400 === 0;
  return day <= [31, leap ? 29 : 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][month - 1]!;
}

const validId = (id: unknown): id is string => typeof id === "string" && /^tx_[A-Za-z0-9_-]{1,125}$/.test(id);

/** The note's day and time of day where it was made. */
export function localTime(note: Pick<DeviceNote, "madeMs" | "offset">): { day: string; ms: number } {
  const local = new Date(note.madeMs + (note.offset ?? 0) * 60_000);
  const day = `${String(local.getUTCFullYear()).padStart(4, "0")}-${pad(local.getUTCMonth() + 1)}-${pad(local.getUTCDate())}`;
  return { day, ms: ((local.getTime() % 86_400_000) + 86_400_000) % 86_400_000 };
}

export const pad = (number: number) => String(number).padStart(2, "0");

function readNoteLine(line: string): DeviceNote | null {
  const json = commentJson(line, "<!-- note");
  if (!json || !validId(json.id)) return null;
  const madeMs = moment(json.made);
  const { rev, offset, from } = json;
  if (madeMs === null || typeof rev !== "number" || !Number.isInteger(rev) || rev < 1 || rev > 0xffff_ffff) return null;
  const whole = typeof offset === "number" && Number.isInteger(offset) && Math.abs(offset) <= FURTHEST_OFFSET;
  const note: DeviceNote = {
    id: json.id,
    madeMs,
    made: json.made as string,
    offset: whole ? offset : null,
    rev,
    from: from === "spoken" || from === "combined" || from === "assistant" ? from : null,
    savedBy: null,
    started: moment(json.started) === null ? null : (json.started as string),
    stopped: moment(json.stopped) === null ? null : (json.stopped as string),
    text: "",
    summary: null,
  };
  if (typeof json.saved_by === "string") {
    if (json.saved_by && shorter(json.saved_by, 256)) note.savedBy = json.saved_by;
  }
  // Its day must have a four-digit year, in UTC and where it was made.
  for (const at of [madeMs, madeMs + (note.offset ?? 0) * 60_000]) {
    const year = new Date(at).getUTCFullYear();
    if (year < 1 || year > 9999) return null;
  }
  return note;
}

function readText(under: string): string {
  const end = under.indexOf("\n");
  const text = end >= 0 && /^\*\*\d/.test(under.slice(0, Math.min(end, 3))) ? under.slice(end + 1) : under;
  return text.includes("\\<!--") ? text.split("\n").map(unguard).join("\n") : text;
}

const readSummary = (under: string): string =>
  under
    .split("\n")
    .map((line) => unguard(line.startsWith("> ") ? line.slice(2) : line.startsWith(">") ? line.slice(1) : line))
    .join("\n");

/** Without a blank line after it, a text at the end of a file was cut off. */
function endsWithBlankLine(text: string): boolean {
  if (!text.endsWith("\n")) return false;
  const line = text.slice(0, -1);
  return isBlank(line.slice(line.lastIndexOf("\n") + 1));
}

/** One note for each id: the highest `rev`, of equal ones the first, and none that was removed. */
export function settle<T extends { id: string; rev: number }>(notes: T[], removed: ReadonlySet<string>): T[] {
  const kept = new Map<string, T>();
  for (const note of notes) {
    if (removed.has(note.id)) continue;
    const other = kept.get(note.id);
    if (!other || other.rev < note.rev) kept.set(note.id, note);
  }
  return [...kept.values()];
}

/** Reads a day's file. A note that can't be read is counted, and the others are kept. */
export function parseDeviceDay(text: string): DeviceDay | Unreadable {
  const start = trimStart(text.startsWith("\ufeff") ? text.slice(1) : text);
  const lineEnd = /[\n\r]/.exec(start)?.index ?? start.length;
  const header = commentJson(start.slice(0, lineEnd), "<!-- scribe-notes");
  if (!header || typeof header.format !== "number") return "broken";
  if (header.format > FORMAT) return "newer";
  if (header.format !== FORMAT || !shorter(text, MAX_FILE_BYTES)) return "broken";
  const body = plain(start.slice(lineEnd));

  const notes: DeviceNote[] = [];
  const removed: string[] = [];
  let unread = 0;
  let lostRemoval = false;
  let open: { note: DeviceNote | null; whole: boolean } | null = null;
  const close = () => {
    if (!open) return;
    const note = open.note;
    if (note) {
      note.text = trim(note.text);
      note.summary = note.summary === null ? null : trim(note.summary) || null;
    }
    const fits = (words: string) => shorter(words, MAX_TEXT_BYTES);
    if (note && open.whole && note.text && fits(note.text) && fits(note.summary ?? "")) notes.push(note);
    else unread += 1;
    open = null;
  };

  const marks = [...findMarks(body)];
  const before = body.slice(0, marks[0]?.start ?? body.length);
  // Words that belong to no note, so a line above them was damaged. The date
  // is the only thing expected before the first note.
  if (before.split("\n").some((line) => !isBlank(line) && !line.startsWith("#"))) unread += 1;

  marks.forEach((mark, at) => {
    const next = marks[at + 1];
    const line = trim(body.slice(mark.start, mark.under));
    const under = body.slice(mark.under, next?.start ?? body.length);
    const whole = next !== undefined || endsWithBlankLine(under);
    if (mark.kind === "note") {
      close();
      const note = readNoteLine(line);
      if (note) note.text = readText(under);
      open = { note, whole };
    } else if (mark.kind === "summary") {
      if (!open) {
        unread += 1;
        return;
      }
      open.whole &&= whole;
      // A second one is odd, but its words are kept too.
      if (open.note) open.note.summary = (open.note.summary ? `${open.note.summary}\n\n` : "") + trim(readSummary(under));
    } else {
      close();
      const json = commentJson(line, "<!-- removed");
      if (json && validId(json.id)) removed.push(json.id);
      else {
        unread += 1;
        lostRemoval = true;
      }
      if (!isBlank(under)) unread += 1;
    }
  });
  close();

  const gone = new Set(removed);
  return { notes: settle(notes, gone), removed: [...gone], unread, lostRemoval, every: notes };
}

function trimStart(text: string): string {
  let start = 0;
  while (start < text.length && IS_SPACE.test(text[start]!)) start += 1;
  return text.slice(start);
}

function* findMarks(body: string): Generator<{ kind: "note" | "summary" | "removed"; start: number; under: number }> {
  let from = 0;
  for (;;) {
    const at = body.indexOf("<!-- ", from);
    if (at < 0) return;
    from = at + 5;
    if (at > 0 && body[at - 1] !== "\n") continue;
    const kind = (["note", "summary", "removed"] as const).find((kind) => body.startsWith(kind, from));
    if (!kind) continue;
    const end = body.indexOf("\n", from);
    const under = end < 0 ? body.length : end + 1;
    yield { kind, start: at, under };
    from = under;
  }
}

/** `pc-k3v7x2qa`: any kind of device, so that a later one is read too. */
export const validFolder = (folder: string) => /^[a-z]+-[a-z0-9]{8}$/.test(folder);

/** The day in a path `2026-12/2026-12-28.md`, if it is exactly that and a real date. */
export function dayOfFile(month: string, file: string): string | null {
  const parts = /^((\d{4})-(\d\d))-(\d\d)\.md$/.exec(file);
  if (!parts || parts[1] !== month || !isDate(Number(parts[2]), Number(parts[3]), Number(parts[4]))) return null;
  return file.slice(0, 10);
}
