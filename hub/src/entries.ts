/** What an entry is, and how one from outside is checked. `docs/HUB.md`, section 2. */
import { z } from "zod";

export type Kind = "note" | "dictation";

export const LIMITS = {
  /** In bytes of UTF-8. A whole row in D1 may have 2 MB. */
  text: 500_000,
  summary: 50_000,
  /** Entries in one request, and its size. */
  batch: 50,
  body: 2 * 1024 * 1024,
};

/** One version of an entry, as somebody sends it. */
export interface Version {
  id: string;
  /** The `rev` the sender last had from the hub, 0 for none. */
  base: number;
  /** Not changed by the sender, only sent once more because the hub asked to start over. */
  again: boolean;
  kind: Kind;
  text: string;
  summary: string;
  made: number;
  offset: number | null;
  started: number | null;
  stopped: number | null;
  origin: string | null;
  savedBy: string | null;
}

export type Change = Version | { id: string; removed: true };

/** An entry as the database has it. */
export interface Entry extends Omit<Version, "base" | "again"> {
  rev: number;
  copyOf: string | null;
  writer: string;
  wordCount: number;
}

export type Refusal = "too_long" | "empty" | "not_valid";

const ID = /^tx_[A-Za-z0-9_-]{1,125}$/;
export const isId = (value: unknown): value is string => typeof value === "string" && ID.test(value);

/** A day that the calendar has, as YYYY-MM-DD. */
export const isDay = (text: string) => /^\d{4}-\d\d-\d\d$/.test(text) && new Date(`${text}T00:00:00Z`).toJSON()?.slice(0, 10) === text;

const FIRST = Date.UTC(2000, 0, 1);
const LAST = Date.UTC(2100, 0, 1);
const time = z
  .string()
  .max(40)
  .regex(/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d+)?(Z|[+-]\d\d:\d\d)$/)
  .transform((text) => Date.parse(text))
  .refine((ms) => ms >= FIRST && ms < LAST);

const removal = z.strictObject({ id: z.string().regex(ID), removed: z.literal(true) });
const version = z.strictObject({
  id: z.string().regex(ID),
  base: z.number().int().min(0).max(1e9),
  again: z.boolean().optional(),
  kind: z.enum(["note", "dictation"]),
  text: z.string(),
  summary: z.string().nullish(),
  made: time,
  offset: z.number().int().min(-14 * 60).max(14 * 60).nullish(),
  started: time.nullish(),
  stopped: time.nullish(),
  from: z.enum(["spoken", "combined", "assistant", "typed"]).nullish(),
  saved_by: z.string().max(200).nullish(),
});

/** Checks one entry of a batch. What is wrong with it concerns nobody else in the batch. */
export function readChange(value: unknown): Change | { refused: Refusal } {
  const gone = removal.safeParse(value);
  if (gone.success) return gone.data;
  const read = version.safeParse(value);
  if (!read.success) return { refused: "not_valid" };
  const { data } = read;
  const text = tidy(data.text);
  const summary = tidy(data.summary ?? "");
  // Never taken for a deletion: only `removed` is one.
  if (!text) return { refused: "empty" };
  if (bytes(text) > LIMITS.text || bytes(summary) > LIMITS.summary) return { refused: "too_long" };
  return {
    id: data.id,
    base: data.base,
    again: data.again ?? false,
    kind: data.kind,
    text,
    summary,
    made: data.made,
    offset: data.offset ?? null,
    started: data.started ?? null,
    stopped: data.stopped ?? null,
    origin: data.from ?? null,
    savedBy: oneLine(data.saved_by ?? "", 100) || null,
  };
}

/** The same words are the same bytes, wherever they come from. */
export function tidy(text: string): string {
  return text
    .toWellFormed()
    .replace(/\r\n?/g, "\n")
    .replace(/[^\P{Cc}\t\n]/gu, "")
    .trim();
}

/** For names: no line breaks, and no signs that turn the writing around. */
export function oneLine(text: string, most: number): string {
  const line = text.toWellFormed().replace(/[\p{Cf}\p{Zl}\p{Zp}]/gu, "").replace(/[\p{Cc}\s]+/gu, " ").trim();
  return [...line].slice(0, most).join("").trim();
}

export const bytes = (text: string) => new TextEncoder().encode(text).length;
export const countWords = (text: string) => text.match(/\S+/g)?.length ?? 0;

const iso = (ms: number) => new Date(ms).toISOString();

/** An entry as devices get it. What isn't known is left out. */
export function toWire(entry: Entry) {
  return {
    id: entry.id,
    rev: entry.rev,
    kind: entry.kind,
    text: entry.text,
    ...(entry.summary && { summary: entry.summary }),
    made: iso(entry.made),
    ...(entry.offset !== null && { offset: entry.offset }),
    ...(entry.started !== null && { started: iso(entry.started) }),
    ...(entry.stopped !== null && { stopped: iso(entry.stopped) }),
    ...(entry.origin && { from: entry.origin }),
    ...(entry.savedBy && { saved_by: entry.savedBy }),
    ...(entry.copyOf && { copy_of: entry.copyOf }),
  };
}
