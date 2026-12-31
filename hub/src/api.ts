/** What the page asks for, once somebody has signed in. `page/app.js` is the other side of it. */
import type { OAuthHelpers } from "@cloudflare/workers-oauth-provider";
import {
  addDevice,
  deviceName,
  endSession,
  findSession,
  forgetSessions,
  listDevices,
  listSources,
  MOST_DEVICES,
  NO_COOKIE,
  removeDevice,
  renameDevice,
  startSession,
  writerNames,
  type Session,
} from "./access";
import { json, problem, readJson } from "./body";
import { isDay, isId, LIMITS, readChange, type Entry, type Kind } from "./entries";
import { hear } from "./hear";
import { OWNER } from "./oauth";
import { same } from "./secrets";
import type { Env, Settings } from "./settings";
import { checkPassword, whyNot } from "./signin";
import { apply, countOlder, counts, eraseOld, find, get, KEEP, overview, readState, setKeepDays, type Position, type Question } from "./store";

const PAGE_OF = 30;
const EXCERPT = 300;
/** Of what is typed to search with, in characters. */
const MOST_WORDS = 200;
/** Erased at once when the age limit changes. The timer does the rest. */
const ERASE_NOW = 2000;
/** More than any of the small forms can send. */
const SMALL = 4096;

export interface Asked {
  request: Request;
  url: URL;
  env: Env;
  settings: Settings;
  oauth: OAuthHelpers;
  now: number;
}

export async function pageApi(asked: Asked): Promise<Response> {
  const { request, url, env, settings, now } = asked;
  const changes = request.method !== "GET";
  // Another website must not be able to act for the owner. This is the first
  // of three locks: the others are the kind of body and the token.
  if (changes && request.headers.get("origin") !== url.origin) return problem(403, "other_website");

  const [area = "", id, ...more] = url.pathname.slice("/api/".length).split("/");
  if (more.length > 0) return problem(404, "not_found");
  const wanted = `${request.method} ${area}${id === undefined ? "" : "/:id"}`;
  if (wanted === "POST sign-in") return signIn(asked);

  const session = await findSession(request, env.DB, settings, now);
  if (!session) return problem(401, "sign_in");
  if (changes && !(await same(request.headers.get("x-hub-token") ?? "", session.token))) return problem(403, "bad_token");

  switch (wanted) {
    case "GET start":
      return start(asked, session);
    case "POST sign-out":
      return signOut(asked, session);
    case "GET entries":
      return listEntries(asked);
    case "GET entries/:id":
      return oneEntry(asked, id!);
    case "PUT entries/:id":
      return writeEntry(asked, id!);
    case "DELETE entries/:id":
      return deleteEntry(asked, id!);
    case "POST hear":
      return hear(request, env, now);
    case "GET settings":
      return readAll(asked);
    case "PUT keep":
      return keep(asked);
    case "POST devices":
      return newDevice(asked);
    case "PUT devices/:id":
      return rename(asked, id!);
    case "DELETE devices/:id":
      return (await removeDevice(env.DB, id!)) ? json({ removed: true }) : problem(404, "not_found");
    case "DELETE assistants/:id":
      await asked.oauth.revokeGrant(id!, OWNER);
      return json({ removed: true });
    default:
      return problem(404, "not_found");
  }
}

async function start({ env, now }: Asked, session: Session): Promise<Response> {
  const { counts, sources } = await overview(env.DB, now);
  return json({ token: session.token, counts, sources: await listSources(env.DB, sources), can_hear: env.AI !== undefined });
}

async function signIn({ request, env, settings, now }: Asked): Promise<Response> {
  const read = await readJson(request, SMALL);
  if ("refusal" in read) return read.refusal;
  const { password } = read.value;
  const checked = await checkPassword(request, env, settings, typeof password === "string" ? password : "");
  if (!checked.ok) {
    const { waitSeconds } = checked;
    return waitSeconds === null
      ? problem(401, "wrong_password", { words: whyNot(null) })
      : json({ error: "wait", words: whyNot(waitSeconds) }, 429, { "retry-after": String(waitSeconds) });
  }
  await forgetSessions(env.DB, now);
  return json({ signed_in: true }, 200, { "set-cookie": await startSession(env.DB, settings, now) });
}

async function signOut({ request, env }: Asked, session: Session): Promise<Response> {
  const read = await readJson(request, SMALL);
  if ("refusal" in read) return read.refusal;
  await endSession(env.DB, session, read.value.everywhere === true);
  return json({ signed_out: true }, 200, { "set-cookie": NO_COOKIE });
}

// ---- Entries ----

function present(entry: Entry, names: Map<string, string>) {
  return {
    id: entry.id,
    rev: entry.rev,
    kind: entry.kind,
    text: entry.text,
    summary: entry.summary,
    made: entry.made,
    offset: entry.offset,
    words: entry.wordCount,
    saved_by: entry.savedBy,
    // Nothing for the page itself: everybody can see that.
    device: names.get(entry.writer) ?? null,
    copy_of: entry.copyOf,
    // When the recording began and ended, if it was one.
    started: entry.started,
    stopped: entry.stopped,
  };
}

async function listEntries({ url, env, now }: Asked): Promise<Response> {
  const question = readQuestion(url.searchParams);
  if (!question) return problem(400, "bad_request");
  const [found, names] = await Promise.all([find(env.DB, question, now), writerNames(env.DB)]);
  return json({
    entries: found.entries.map((entry) => ({
      ...present(entry, names),
      summary: entry.summary !== "",
      cut: entry.characters > EXCERPT,
      excerpt: entry.excerpt,
    })),
    next: found.next && `${found.next.made}.${found.next.id}`,
  });
}

const KINDS = new Map<string, Kind[]>([
  ["note", ["note"]],
  ["dictation", ["dictation"]],
  ["all", ["note", "dictation"]],
]);
/** A device's id is a UUID. One that no device has finds nothing. */
const SOURCE = /^(page|assistant|[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12})$/;

/** What the list is asked for, or nothing if any part of it makes no sense. An empty field is one that wasn't filled in. */
function readQuestion(query: URLSearchParams): Question | null {
  const field = (name: string) => query.get(name) || null;
  const kinds = KINDS.get(field("kind") ?? "");
  const words = field("words") ?? "";
  const exact = field("exact");
  const without = field("without") ?? "";
  const [from, to, source, length] = [field("from"), field("to"), field("source"), field("length")];
  const order = field("order") ?? "newest";
  const after = field("after");
  const position = after === null ? null : readPosition(after);

  if (!kinds || (after !== null && !position) || (exact !== null && exact !== "1")) return null;
  // Cut short, these would find or hide something else.
  if (without.length > MOST_WORDS || (exact && words.length > MOST_WORDS)) return null;
  if ((from && !isDay(from)) || (to && !isDay(to)) || (source && !SOURCE.test(source))) return null;
  if (length !== null && length !== "short" && length !== "long") return null;
  if (order !== "newest" && order !== "oldest") return null;
  return {
    kinds,
    words: words.slice(0, MOST_WORDS),
    exact: exact !== null,
    without,
    from,
    to,
    sources: source ? [source] : null,
    length,
    order,
    after: position,
    limit: PAGE_OF,
    characters: EXCERPT,
  };
}

function readPosition(text: string): Position | null {
  const [, made, id] = /^(\d{1,15})\.(.+)$/.exec(text) ?? [];
  return made && isId(id) ? { made: Number(made), id } : null;
}

async function oneEntry({ env, now }: Asked, id: string): Promise<Response> {
  const entry = await get(env.DB, id, now);
  return entry ? json(present(entry, await writerNames(env.DB))) : problem(404, "not_found");
}

/**
 * A new note, other words, or a transcription that becomes a note. The page
 * makes the id of a new note itself, so sending it twice makes one note. What
 * was recorded says when: it may be sent long after, and belongs where it began.
 */
async function writeEntry({ request, env, now }: Asked, id: string): Promise<Response> {
  const read = await readJson(request, LIMITS.body);
  if ("refusal" in read) return read.refusal;
  const { base, kind, text, offset } = read.value;
  const has = await get(env.DB, id, now);
  const recorded = readRecorded(read.value);
  if (recorded === "bad") return problem(400, "not_valid");
  const change = readChange({
    id,
    base,
    kind,
    text,
    // The page shows it but can't change it.
    summary: has?.summary ?? null,
    // A phone's clock can be ahead.
    made: iso(has?.made ?? Math.min(recorded?.started ?? now, now)),
    offset,
    ...(recorded && { started: iso(recorded.started), stopped: iso(recorded.stopped) }),
    from: recorded ? "spoken" : "typed",
  });
  if ("refused" in change) return problem(change.refused === "too_long" ? 413 : 400, change.refused);
  const { results } = await apply(env.DB, [change], "page", now);
  const result = results[0]!;
  const names = await writerNames(env.DB);
  if (result.result === "settled") return json({ entry: present(result.entry, names), copy: result.copy && present(result.copy, names) });
  const entry = result.result === "saved" ? await get(env.DB, id, now) : null;
  return entry ? json({ entry: present(entry, names), copy: null }) : problem(410, result.result === "aged" ? "aged" : "deleted");
}

const iso = (ms: number) => new Date(ms).toISOString();
/** The latest time that a date can hold. */
const LAST = 8.64e15;

function readRecorded({ started, stopped }: Record<string, unknown>): { started: number; stopped: number } | null | "bad" {
  if (started === undefined && stopped === undefined) return null;
  if (!Number.isInteger(started) || !Number.isInteger(stopped)) return "bad";
  const [from, to] = [started as number, stopped as number];
  return from >= 0 && from <= to && to <= LAST ? { started: from, stopped: to } : "bad";
}

async function deleteEntry({ env, now }: Asked, id: string): Promise<Response> {
  if (!isId(id)) return problem(404, "not_found");
  await apply(env.DB, [{ id, removed: true }], "page", now);
  return json({ deleted: true });
}

// ---- Settings ----

async function readAll({ url, env, oauth, now }: Asked): Promise<Response> {
  const [state, devices, assistants, amounts] = await Promise.all([
    readState(env.DB),
    listDevices(env.DB),
    listAssistants(oauth),
    counts(env.DB, now),
  ]);
  return json({ keep_days: state.keepDays, devices, assistants, counts: amounts, address: url.origin, connector: `${url.origin}/mcp` });
}

async function listAssistants(oauth: OAuthHelpers) {
  const { items } = await oauth.listUserGrants(OWNER, { limit: 50 });
  return items.map((grant) => {
    const about = grant.metadata as { app?: unknown; mayAdd?: unknown } | null;
    // The library counts in seconds.
    return { id: grant.id, name: String(about?.app ?? "Assistant"), may_add: about?.mayAdd === true, made: grant.createdAt * 1000 };
  });
}

/** Without `sure`, only says how many transcriptions would go. */
async function keep({ request, env, now }: Asked): Promise<Response> {
  const read = await readJson(request, SMALL);
  if ("refusal" in read) return read.refusal;
  const { days, sure } = read.value;
  if (typeof days !== "number" || !KEEP.includes(days)) return problem(400, "bad_request");
  const older = days === 0 ? 0 : await countOlder(env.DB, days, now);
  if (older > 0 && sure !== true) return json({ keep_days: null, would_erase: older });
  await setKeepDays(env.DB, days);
  await eraseOld(env.DB, now, ERASE_NOW);
  return json({ keep_days: days, would_erase: 0 });
}

async function newDevice({ request, env, now }: Asked): Promise<Response> {
  const read = await readJson(request, SMALL);
  if ("refusal" in read) return read.refusal;
  const name = deviceName(read.value.name);
  if (!name) return problem(400, "name");
  const added = await addDevice(env.DB, name, now);
  return added ? json(added, 201) : problem(409, "too_many", { most: MOST_DEVICES });
}

async function rename({ request, env }: Asked, id: string): Promise<Response> {
  const read = await readJson(request, SMALL);
  if ("refusal" in read) return read.refusal;
  const name = deviceName(read.value.name);
  if (!name) return problem(400, "name");
  return (await renameDevice(env.DB, id, name)) ? json({ name }) : problem(404, "not_found");
}
