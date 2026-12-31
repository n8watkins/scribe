/** Notes and transcriptions in D1. The rules are those of `docs/HUB.md`, sections 3 to 5. */
import { countWords, type Change, type Entry, type Kind, type Version } from "./entries";
import { hash } from "./secrets";

export type Result =
  | { id: string; result: "saved"; rev: number }
  | { id: string; result: "settled"; rev: number; entry: Entry; copy: Entry | null }
  | { id: string; result: "removed" }
  | { id: string; result: "aged" };

/** Too many others wrote at the same moment. Nothing is lost: the sender tries again. */
export class Busy extends Error {}

const DAY = 24 * 3600 * 1000;
const OLDER_KEPT = 20;
const ROUNDS = 6;

const COLUMNS =
  "id, rev, kind, text, summary, made, offset_minutes, started, stopped, origin, saved_by, copy_of, writer, word_count";

interface Row {
  id: string;
  rev: number;
  kind: Kind;
  text: string;
  summary: string;
  made: number;
  offset_minutes: number | null;
  started: number | null;
  stopped: number | null;
  origin: string | null;
  saved_by: string | null;
  copy_of: string | null;
  writer: string;
  word_count: number;
}

const toEntry = (row: Row): Entry => ({
  id: row.id,
  rev: row.rev,
  kind: row.kind,
  text: row.text,
  summary: row.summary,
  made: row.made,
  offset: row.offset_minutes,
  started: row.started,
  stopped: row.stopped,
  origin: row.origin,
  savedBy: row.saved_by,
  copyOf: row.copy_of,
  writer: row.writer,
  wordCount: row.word_count,
});

export interface State {
  hub: string;
  seq: number;
  keepDays: number;
}

const STATE = "SELECT hub, seq, keep_days AS keepDays FROM state";

export async function readState(db: D1Database): Promise<State> {
  const state = await db.prepare(STATE).first<State>();
  if (!state) throw new Error("no state");
  return state;
}

/** Transcriptions made before this moment are past the age limit. */
export const cutoff = (keepDays: number, now: number) => (keepDays > 0 ? now - keepDays * DAY : 0);

// ---- Changing ----

interface Known {
  id: string;
  rev: number;
  kind: Kind;
  summary: string;
  made: number;
  mark: string;
  older: string;
}

interface Plan {
  /** Each takes the number that its `seq` place in the batch gives it. */
  writes: ((seq: string) => D1PreparedStatement)[];
  /** Whether the first write must have found the entry as it was read. */
  sure: boolean;
  result: { id: string; result: "saved"; rev: number } | { id: string; result: "removed" | "aged" } | { id: string; result: "settled"; copy: string | null };
}

export interface Applied {
  results: Result[];
  /** The numbers these changes got, if nobody else's are among them. */
  own: { after: number; upTo: number } | null;
}

/**
 * Stores changes. Every entry is decided on what the database held a moment
 * before, and written only if that is still so; if not, it is decided anew.
 * No id may be in `changes` twice.
 */
export async function apply(db: D1Database, changes: Change[], writer: string, now: number): Promise<Applied> {
  const marks = new Map<string, string>();
  for (const change of changes) if (!("removed" in change)) marks.set(change.id, await hash(change.text));

  const done = new Map<string, Plan["result"]>();
  let own: Applied["own"] = null;
  let open = changes;
  for (let round = 0; open.length > 0; round += 1) {
    if (round === ROUNDS) throw new Busy("busy");
    const ids = JSON.stringify(open.map(({ id }) => id));
    const [state, known, removed] = await db.batch([
      db.prepare(STATE),
      db.prepare("SELECT id, rev, kind, summary, made, mark, older FROM entries WHERE id IN (SELECT value FROM json_each(?))").bind(ids),
      db.prepare("SELECT id FROM removed WHERE id IN (SELECT value FROM json_each(?))").bind(ids),
    ]);
    const { keepDays } = state!.results[0] as State;
    const oldest = cutoff(keepDays, now);
    const byId = new Map((known!.results as Known[]).map((row) => [row.id, row]));
    const gone = new Set((removed!.results as { id: string }[]).map(({ id }) => id));

    const plans: { change: Change; plan: Plan }[] = [];
    for (const change of open) {
      const plan =
        "removed" in change
          ? remove(db, change.id, gone.has(change.id))
          : gone.has(change.id)
            ? nothing({ id: change.id, result: "removed" })
            : await decide(db, change, marks.get(change.id)!, byId.get(change.id) ?? null, writer, oldest);
      plans.push({ change, plan });
    }

    const writes = plans.flatMap(({ plan }) => plan.writes);
    const again: Change[] = [];
    if (writes.length > 0) {
      const [numbers, ...written] = await db.batch([
        db.prepare("UPDATE state SET seq = seq + ? RETURNING seq").bind(writes.length),
        ...writes.map((write, at) => write(`((SELECT seq FROM state) - ${writes.length - 1 - at})`)),
      ]);
      const upTo = (numbers!.results[0] as { seq: number }).seq;
      own = round === 0 ? { after: upTo - writes.length, upTo } : null;
      let at = 0;
      for (const { change, plan } of plans) {
        const first = written[at];
        at += plan.writes.length;
        if (plan.sure && first!.results.length === 0) again.push(change);
        else done.set(change.id, plan.result);
      }
    } else {
      for (const { change, plan } of plans) done.set(change.id, plan.result);
    }
    open = again;
  }
  return { results: await withEntries(db, changes, done), own };
}

const nothing = (result: Plan["result"]): Plan => ({ writes: [], sure: false, result });

function remove(db: D1Database, id: string, already: boolean): Plan {
  if (already) return nothing({ id, result: "removed" });
  return {
    writes: [
      () => db.prepare("DELETE FROM entries WHERE id = ?").bind(id),
      (seq) => db.prepare(`INSERT INTO removed (id, seq) VALUES (?, ${seq}) ON CONFLICT (id) DO NOTHING`).bind(id),
    ],
    sure: false,
    result: { id, result: "removed" },
  };
}

async function decide(db: D1Database, sent: Version, mark: string, has: Known | null, writer: string, oldest: number): Promise<Plan> {
  const { id } = sent;
  const tooOld = (kind: Kind, made: number) => kind === "dictation" && made < oldest;

  if (!has) {
    if (tooOld(sent.kind, sent.made)) return nothing({ id, result: "aged" });
    const rev = sent.base + 1;
    return { writes: [insert(db, sent, rev, mark, null, writer)], sure: true, result: { id, result: "saved", rev } };
  }

  if (has.mark === mark && has.kind === sent.kind && has.summary === sent.summary) {
    return nothing(tooOld(has.kind, has.made) ? { id, result: "aged" } : { id, result: "saved", rev: has.rev });
  }

  const older = JSON.parse(has.older) as string[];
  if (sent.base > has.rev || (sent.base === has.rev && !sent.again)) {
    if (tooOld(sent.kind, has.made)) return nothing({ id, result: "aged" });
    const rev = sent.base + 1;
    const marks = has.mark === mark ? older : [has.mark, ...older.filter((one) => one !== mark)].slice(0, OLDER_KEPT);
    const write = (seq: string) =>
      db
        .prepare(
          `UPDATE entries SET seq = ${seq}, rev = ?, kind = ?, text = ?, summary = ?, writer = ?, word_count = ?, mark = ?, older = ?
           WHERE id = ? AND rev = ? RETURNING id`,
        )
        .bind(rev, sent.kind, sent.text, sent.summary, writer, countWords(sent.text), mark, JSON.stringify(marks), id, has.rev);
    return { writes: [write], sure: true, result: { id, result: "saved", rev } };
  }

  // Changed elsewhere since the sender last looked.
  if (has.mark === mark || older.includes(mark)) {
    // No new words. What only one side knows is kept: a note stays one, and a summary too.
    const kind = has.kind === "note" || sent.kind === "note" ? "note" : "dictation";
    if (tooOld(kind, has.made)) return nothing({ id, result: "aged" });
    const summary = has.summary || sent.summary;
    if (kind === has.kind && summary === has.summary) return nothing({ id, result: "settled", copy: null });
    const write = (seq: string) =>
      db
        .prepare(`UPDATE entries SET seq = ${seq}, rev = rev + 1, kind = ?, summary = ?, writer = ? WHERE id = ? AND rev = ? RETURNING id`)
        .bind(kind, summary, writer, id, has.rev);
    return { writes: [write], sure: true, result: { id, result: "settled", copy: null } };
  }

  // The sender didn't write these words, it only still has them.
  if (sent.again && sent.base < has.rev) return nothing({ id, result: "settled", copy: null });

  // Other words. They become an entry of their own, always with the same id,
  // so that sending them again changes nothing. A copy that was deleted stays so.
  const copy = `tx_copy_${(await hash(`${id}\n${mark}`)).slice(0, 32)}`;
  if (tooOld(sent.kind, has.made)) return nothing({ id, result: "settled", copy: null });
  return {
    writes: [insert(db, { ...sent, id: copy }, 1, mark, id, writer)],
    sure: false,
    result: { id, result: "settled", copy },
  };
}

/** Only if the id is new, and was never deleted. */
function insert(db: D1Database, sent: Version, rev: number, mark: string, copyOf: string | null, writer: string) {
  return (seq: string) =>
    db
      .prepare(
        `INSERT INTO entries (seq, id, rev, kind, text, summary, made, offset_minutes, started, stopped, origin, saved_by, copy_of, writer, word_count, mark, older)
         SELECT ${seq}, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, '[]'
         WHERE NOT EXISTS (SELECT 1 FROM removed WHERE id = ?1)
         ON CONFLICT DO NOTHING RETURNING id`,
      )
      .bind(
        sent.id, rev, sent.kind, sent.text, sent.summary, sent.made, sent.offset, sent.started, sent.stopped,
        sent.origin, sent.savedBy, copyOf, writer, countWords(sent.text), mark,
      );
}

/** Adds the hub's own version wherever the sender doesn't have it. */
async function withEntries(db: D1Database, changes: Change[], done: Map<string, Plan["result"]>): Promise<Result[]> {
  const wanted = [...done.values()].flatMap((one) => (one.result === "settled" ? [one.id, ...(one.copy ? [one.copy] : [])] : []));
  const entries = new Map<string, Entry>();
  if (wanted.length > 0) {
    const { results } = await db
      .prepare(`SELECT ${COLUMNS} FROM entries WHERE id IN (SELECT value FROM json_each(?))`)
      .bind(JSON.stringify(wanted))
      .all<Row>();
    for (const row of results) entries.set(row.id, toEntry(row));
  }
  return changes.map(({ id }) => {
    const one = done.get(id)!;
    if (one.result !== "settled") return one;
    const entry = entries.get(id);
    // Deleted in this very moment.
    if (!entry) return { id, result: "removed" };
    return { id, result: "settled", rev: entry.rev, entry, copy: (one.copy && entries.get(one.copy)) || null };
  });
}

// ---- What is new, for devices ----

export const FEED = { entries: 200, characters: 400_000 };

export interface News {
  startOver: boolean;
  changes: (Entry | { id: string; removed: true })[];
  after: string;
  more: boolean;
}

/** Everything that changed after `cursor`, oldest change first. */
export async function news(db: D1Database, cursor: string | null, own: Applied["own"], limit = FEED): Promise<News> {
  const state = await readState(db);
  const [, hub, number] = /^([0-9a-f]{32})\.(\d{1,15})$/.exec(cursor ?? "") ?? [];
  const known = hub === state.hub && Number(number) <= state.seq;
  const after = known ? Number(number) : 0;
  const skip = own ?? { after: 0, upTo: 0 };

  const [now, changed, removed] = await db.batch([
    db.prepare(STATE),
    db
      .prepare(
        `SELECT * FROM (
           SELECT seq, ${COLUMNS}, sum(length(text) + length(summary)) OVER (ORDER BY seq) - length(text) - length(summary) AS before
           FROM (SELECT * FROM entries WHERE seq > ?1 AND NOT (seq > ?2 AND seq <= ?3) ORDER BY seq LIMIT ?4)
         ) WHERE before < ?5 ORDER BY seq`,
      )
      .bind(after, skip.after, skip.upTo, limit.entries + 1, limit.characters),
    db.prepare("SELECT id, seq FROM removed WHERE seq > ?1 AND NOT (seq > ?2 AND seq <= ?3) ORDER BY seq LIMIT ?4").bind(after, skip.after, skip.upTo, limit.entries + 1),
  ]);
  const rows = changed!.results as (Row & { seq: number })[];
  const ids = removed!.results as { id: string; seq: number }[];
  const all = [
    ...rows.map((row) => ({ seq: row.seq, change: toEntry(row) as News["changes"][number] })),
    ...ids.map(({ id, seq }) => ({ seq, change: { id, removed: true as const } })),
  ].sort((a, b) => a.seq - b.seq);

  // Whether a list was cut short can't be told from its length alone, because
  // of the second limit. So the cursor goes only as far as what is sent,
  // unless nothing was cut for sure.
  const size = rows.reduce((sum, row) => sum + row.text.length + row.summary.length, 0);
  const full = rows.length > limit.entries || ids.length > limit.entries || size >= limit.characters;
  const last = (now!.results[0] as State).seq;
  const base = { startOver: cursor !== null && !known };
  if (!full) return { ...base, changes: all.map(({ change }) => change), after: `${state.hub}.${last}`, more: false };

  // Past the end of the shorter list, nothing is known of the other one.
  const ends = [
    ...(rows.length > 0 && (rows.length > limit.entries || size >= limit.characters) ? [rows.at(-1)!.seq] : []),
    ...(ids.length > limit.entries ? [ids.at(-1)!.seq] : []),
  ];
  const end = Math.min(...ends);
  return { ...base, changes: all.filter(({ seq }) => seq <= end).map(({ change }) => change), after: `${state.hub}.${end}`, more: end < last };
}

// ---- Reading ----

export interface Position {
  made: number;
  id: string;
}

export interface Question {
  kinds: Kind[];
  words: string;
  /** The words as one phrase: whole words, next to each other, in this order. */
  exact: boolean;
  /** An entry with any of these whole words is left out. */
  without: string;
  /** Where entries come from: ids of devices, `page` or `assistant`. */
  sources: string[] | null;
  length: Length | null;
  order: Order;
  /** Days as YYYY-MM-DD, both included, by the clock of the place where the entry was made. */
  from: string | null;
  to: string | null;
  after: Position | null;
  limit: number;
  /** How much of each text is wanted. */
  characters: number;
}

export type Length = "short" | "long";
export type Order = "newest" | "oldest";
/** In words. */
const SHORT_BELOW = 50;
const LONG_FROM = 200;

/** The same as the page says beside an entry: the assistant that saved it, or else who wrote its newest version. */
const SOURCE = "iif(e.saved_by IS NULL, e.writer, 'assistant')";

export interface Found {
  /** With the first `characters` of each text. */
  entries: (Entry & { characters: number; excerpt: string | null })[];
  next: Position | null;
}

/** Around each found word in an excerpt. Neither can be in an entry's text. */
export const FOUND = { start: "\u0002", end: "\u0003" };

/** Scripts without spaces between words: the index has whole sentences of them as one word. */
const NO_SPACES = /[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Thai}\p{Script=Lao}\p{Script=Khmer}\p{Script=Myanmar}]/u;

/**
 * What to look for: `match` in the index, and `parts` letter by letter in the
 * text. Nothing the user typed is taken for search syntax.
 */
interface Wanted {
  match: string | null;
  parts: string[];
}

/** Every word, in any order. The start of a word is enough. */
function readWords(text: string): Wanted {
  const words = tidyWords(text).slice(0, 12);
  const match = words.filter((word) => !NO_SPACES.test(word)).map((word) => `${quoted(word)}*`);
  return { match: match.length > 0 ? match.join(" AND ") : null, parts: words.filter((word) => NO_SPACES.test(word)) };
}

function readPhrase(text: string): Wanted {
  const phrase = tidyWords(text).join(" ");
  if (!phrase) return { match: null, parts: [] };
  return NO_SPACES.test(phrase) ? { match: null, parts: [phrase] } : { match: quoted(phrase), parts: [] };
}

/** Whole words only: nobody sees what was left out, so it has to be what was asked for. */
function readUnwanted(text: string): Wanted {
  const words = tidyWords(text);
  const match = words.filter((word) => !NO_SPACES.test(word)).map(quoted);
  return { match: match.length > 0 ? match.join(" OR ") : null, parts: words.filter((word) => NO_SPACES.test(word)) };
}

const quoted = (words: string) => `"${words.replaceAll('"', '""')}"`;
const tidyWords = (text: string) =>
  text
    .replace(/\p{Cc}/gu, " ")
    .split(/\s+/)
    .filter((word) => /[\p{L}\p{N}]/u.test(word));

export async function find(db: D1Database, question: Question, now: number): Promise<Found> {
  const { match, parts } = question.exact ? readPhrase(question.words) : readWords(question.words);
  if (question.words.trim() && !match && parts.length === 0) return { entries: [], next: null };
  const oldest = cutoff((await readState(db)).keepDays, now);

  const conditions: string[] = [];
  const values: (string | number)[] = [];
  const where = (sql: string, ...more: (string | number)[]) => {
    conditions.push(sql);
    values.push(...more);
  };
  const [past, order] = question.order === "newest" ? ["<", "DESC"] : [">", "ASC"];
  if (question.after) where(`(e.made, e.id) ${past} (?, ?)`, question.after.made, question.after.id);
  // The clock decides the day; the plain time first, because it has an index.
  const local = "e.made + coalesce(e.offset_minutes, 0) * 60000";
  if (question.from) {
    const start = Date.parse(`${question.from}T00:00:00Z`);
    where(`e.made >= ? AND ${local} >= ?`, start - DAY, start);
  }
  if (question.to) {
    const end = Date.parse(`${question.to}T00:00:00Z`) + DAY;
    where(`e.made < ? AND ${local} < ?`, end + DAY, end);
  }
  for (const part of parts) where("(instr(e.text, ?) OR instr(e.summary, ?))", part, part);
  const unwanted = readUnwanted(question.without);
  if (unwanted.match) where("e.n NOT IN (SELECT rowid FROM words WHERE words MATCH ?)", unwanted.match);
  if (unwanted.parts.length > 0) where("NOT EXISTS (SELECT 1 FROM json_each(?) WHERE instr(e.text, value) OR instr(e.summary, value))", JSON.stringify(unwanted.parts));
  if (question.sources) where(`${SOURCE} IN (SELECT value FROM json_each(?))`, JSON.stringify(question.sources));
  if (question.length === "short") where("e.word_count < ?", SHORT_BELOW);
  if (question.length === "long") where("e.word_count >= ?", LONG_FROM);

  const columns = COLUMNS.split(", ").map((name) => (name === "text" ? "substr(e.text, 1, ?) AS text" : `e.${name}`));
  // One list for each kind, because each kind has its own order in the index.
  const lists = question.kinds.map((kind) => ({
    sql: `SELECT * FROM (
      SELECT e.n, length(e.text) AS characters, ${columns.join(", ")}
      FROM ${match ? "words JOIN entries e ON e.n = words.rowid" : "entries e"}
      WHERE ${[...(match ? ["words MATCH ?"] : []), "e.kind = ?", ...(kind === "dictation" ? ["e.made >= ?"] : []), ...conditions].join(" AND ")}
      ORDER BY e.made ${order}, e.id ${order} LIMIT ?)`,
    values: [question.characters, ...(match ? [match] : []), kind, ...(kind === "dictation" ? [oldest] : []), ...values, question.limit + 1],
  }));
  const { results } = await db
    .prepare(`${lists.map(({ sql }) => sql).join(" UNION ALL ")} ORDER BY made ${order}, id ${order} LIMIT ?`)
    .bind(...lists.flatMap((list) => list.values), question.limit + 1)
    .all<Row & { n: number; characters: number }>();

  const rows = results.slice(0, question.limit);
  const excerpts = match && rows.length > 0 ? await excerptsOf(db, match, rows.map(({ n }) => n)) : new Map<number, string>();
  const last = rows.at(-1);
  return {
    entries: rows.map((row) => ({ ...toEntry(row), characters: row.characters, excerpt: excerpts.get(row.n) ?? null })),
    next: results.length > question.limit && last ? { made: last.made, id: last.id } : null,
  };
}

async function excerptsOf(db: D1Database, match: string, rows: number[]): Promise<Map<number, string>> {
  const { results } = await db
    .prepare("SELECT rowid AS n, snippet(words, -1, ?, ?, '\u2026', 36) AS excerpt FROM words WHERE words MATCH ? AND rowid IN (SELECT value FROM json_each(?))")
    .bind(FOUND.start, FOUND.end, match, JSON.stringify(rows))
    .all<{ n: number; excerpt: string }>();
  return new Map(results.map(({ n, excerpt }) => [n, excerpt]));
}

export async function get(db: D1Database, id: string, now: number): Promise<Entry | null> {
  const { keepDays } = await readState(db);
  const row = await db
    .prepare(`SELECT ${COLUMNS} FROM entries WHERE id = ? AND (kind = 'note' OR made >= ?)`)
    .bind(id, cutoff(keepDays, now))
    .first<Row>();
  return row && toEntry(row);
}

// ---- The age limit ----

export const KEEP = [0, 30, 7];

/** How many transcriptions a limit would erase. */
export async function countOlder(db: D1Database, keepDays: number, now: number): Promise<number> {
  const row = await db.prepare("SELECT count(*) AS count FROM entries WHERE kind = 'dictation' AND made < ?").bind(cutoff(keepDays, now)).first<{ count: number }>();
  return row?.count ?? 0;
}

export async function setKeepDays(db: D1Database, keepDays: number): Promise<void> {
  await db.prepare("UPDATE state SET keep_days = ?").bind(keepDays).run();
}

/** Erases transcriptions past the age limit. No device hears of it: they keep their own. */
export async function eraseOld(db: D1Database, now: number, most: number): Promise<void> {
  const { keepDays } = await readState(db);
  if (keepDays === 0) return;
  await db
    .prepare("DELETE FROM entries WHERE n IN (SELECT n FROM entries WHERE kind = 'dictation' AND made < ? ORDER BY made LIMIT ?)")
    .bind(cutoff(keepDays, now), most)
    .run();
}

export async function counts(db: D1Database, now: number): Promise<{ notes: number; dictations: number }> {
  const { keepDays } = await readState(db);
  const row = await db
    .prepare("SELECT (SELECT count(*) FROM entries WHERE kind = 'note') AS notes, (SELECT count(*) FROM entries WHERE kind = 'dictation' AND made >= ?) AS dictations")
    .bind(cutoff(keepDays, now))
    .first<{ notes: number; dictations: number }>();
  return row ?? { notes: 0, dictations: 0 };
}

/** The counts, and where entries come from, in one pass over the table. */
export async function overview(db: D1Database, now: number): Promise<{ counts: { notes: number; dictations: number }; sources: Set<string> }> {
  const { keepDays } = await readState(db);
  const row = await db
    .prepare(
      `SELECT count(*) FILTER (WHERE e.kind = 'note') AS notes, count(*) FILTER (WHERE e.kind = 'dictation') AS dictations, json_group_array(DISTINCT ${SOURCE}) AS sources
       FROM entries e WHERE e.kind = 'note' OR e.made >= ?`,
    )
    .bind(cutoff(keepDays, now))
    .first<{ notes: number; dictations: number; sources: string }>();
  const { notes, dictations, sources } = row!;
  return { counts: { notes, dictations }, sources: new Set(JSON.parse(sources) as string[]) };
}
