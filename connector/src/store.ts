/**
 * Where the notes come from. The tools know only this, so notes can come
 * from a database, a repository or a list in memory without the sign-in or
 * the tools changing.
 */

export type Kind = "note" | "dictation";

export interface Entry {
  /** The same for as long as the entry exists. */
  id: string;
  /** Changes when the words change. */
  rev: number;
  kind: Kind;
  /** When it was made. */
  madeMs: number;
  /** The day (`2026-12-28`) and the time (`15:51`) where it was made. */
  day: string;
  time: string;
  text: string;
  summary: string | null;
  /** The kind of device, such as `pc` or `phone`, when it is known. */
  device: string | null;
  /** The assistant that saved it, if one did. */
  savedBy: string | null;
}

/** A place between two entries. They are in order of time, and of `id` within one moment. */
export interface Position {
  madeMs: number;
  id: string;
}

export interface Question {
  /** In lower case. Every one must be in the text or the summary, in any order. */
  words: string[];
  /** The first and the last day, both included. */
  from: string | null;
  to: string | null;
  kinds: readonly Kind[];
  newestFirst: boolean;
  /** Only entries behind this place, in the order asked for. */
  after: Position | null;
  limit: number;
}

export interface Found {
  entries: Entry[];
  /**
   * Where to go on, or `null` when there is nothing more. A store may stop
   * before `limit`, even with no entry at all, when it has worked long enough.
   */
  next: Position | null;
}

export interface About {
  /** One sentence on where the notes are. */
  source: string;
  notes: number;
  dictations: number;
  newestDay: string | null;
  /** What the person should know or repair, in plain words. */
  problems: string[];
}

export interface NoteStore {
  /** Never returns a note that was removed. */
  find(question: Question): Promise<Found>;
  about(): Promise<About>;
}

/** Something the person can repair or wait out. Its message is shown to them, so it never holds a secret or a note. */
export class StoreTrouble extends Error {
  constructor(
    readonly code: "busy" | "failed",
    message: string,
  ) {
    super(message);
    this.name = "StoreTrouble";
  }
}

export function comparePositions(a: Position, b: Position): number {
  return a.madeMs - b.madeMs || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0);
}
