/** Who may come in without the password: browsers that gave it before, and devices with a key. */
import { oneLine } from "./entries";
import { hash, mark, randomKey, same } from "./secrets";
import type { Settings } from "./settings";

const HOUR = 3600 * 1000;
const DAY = 24 * HOUR;
/** Without a visit for this long, or at the latest after this long, the page asks for the password again. */
const UNUSED = 90 * DAY;
const AT_MOST = 365 * DAY;

const COOKIE = "__Host-scribe-hub";

const passwordOf = (settings: Settings) => mark(settings.password, "browser signed in with this password");
/** Only the page itself can read it, and it sends it along with every change. */
const tokenOf = (session: string) => mark(session, "changes from the page");

export interface Session {
  mark: string;
  token: string;
}

/** Gives the cookie to set. */
export async function startSession(db: D1Database, settings: Settings, now: number): Promise<string> {
  const key = randomKey();
  await db.prepare("INSERT INTO sessions (mark, password, made, used) VALUES (?, ?, ?, ?)").bind(await hash(key), await passwordOf(settings), now, now).run();
  return `${COOKIE}=${key}; Path=/; Max-Age=${AT_MOST / 1000}; Secure; HttpOnly; SameSite=Lax`;
}

export const NO_COOKIE = `${COOKIE}=; Path=/; Max-Age=0; Secure; HttpOnly; SameSite=Lax`;

export async function findSession(request: Request, db: D1Database, settings: Settings, now: number): Promise<Session | null> {
  const key = new RegExp(`(?:^|; )${COOKIE}=([A-Za-z0-9_-]{43})(?:;|$)`).exec(request.headers.get("cookie") ?? "")?.[1];
  if (!key) return null;
  const session = await hash(key);
  const row = await db.prepare("SELECT password, made, used FROM sessions WHERE mark = ?").bind(session).first<{ password: string; made: number; used: number }>();
  if (!row || row.used < now - UNUSED || row.made < now - AT_MOST) return null;
  if (!(await same(row.password, await passwordOf(settings)))) return null;
  // Once a day is enough, and costs one written row.
  if (row.used < now - DAY) await db.prepare("UPDATE sessions SET used = ? WHERE mark = ?").bind(now, session).run();
  return { mark: session, token: await tokenOf(key) };
}

export async function endSession(db: D1Database, session: Session, everywhere: boolean): Promise<void> {
  if (everywhere) await db.prepare("DELETE FROM sessions").run();
  else await db.prepare("DELETE FROM sessions WHERE mark = ?").bind(session.mark).run();
}

export async function forgetSessions(db: D1Database, now: number): Promise<void> {
  await db.prepare("DELETE FROM sessions WHERE used < ? OR made < ?").bind(now - UNUSED, now - AT_MOST).run();
}

// ---- Devices ----

export const MOST_DEVICES = 20;
const KEY = /^scribe_hub_[A-Za-z0-9_-]{43}$/;

export interface Device {
  id: string;
  name: string;
  made: number;
  used: number | null;
}

export const deviceName = (text: unknown) => (typeof text === "string" ? oneLine(text, 40) : "");

/** The key is given out this once. Only its mark is kept. */
export async function addDevice(db: D1Database, name: string, now: number): Promise<{ device: Device; key: string } | null> {
  const key = `scribe_hub_${randomKey()}`;
  const id = crypto.randomUUID();
  const { results } = await db
    .prepare(
      `INSERT INTO devices (id, name, mark, made) SELECT ?, ?, ?, ?
       WHERE (SELECT count(*) FROM devices WHERE mark IS NOT NULL) < ? RETURNING id`,
    )
    .bind(id, name, await hash(key), now, MOST_DEVICES)
    .all();
  return results.length > 0 ? { device: { id, name, made: now, used: null }, key } : null;
}

export async function listDevices(db: D1Database): Promise<Device[]> {
  const { results } = await db.prepare("SELECT id, name, made, used FROM devices WHERE mark IS NOT NULL ORDER BY made, id").all<Device>();
  return results;
}

export async function renameDevice(db: D1Database, id: string, name: string): Promise<boolean> {
  const { results } = await db.prepare("UPDATE devices SET name = ? WHERE id = ? AND mark IS NOT NULL RETURNING id").bind(name, id).all();
  return results.length > 0;
}

/** Its key is worth nothing from now on. Its entries stay. */
export async function removeDevice(db: D1Database, id: string): Promise<boolean> {
  const { results } = await db.prepare("UPDATE devices SET mark = NULL WHERE id = ? AND mark IS NOT NULL RETURNING id").bind(id).all();
  return results.length > 0;
}

export async function findDevice(request: Request, db: D1Database, now: number): Promise<Device | null> {
  const key = /^Bearer (\S+)$/.exec(request.headers.get("authorization") ?? "")?.[1];
  if (!key || !KEY.test(key)) return null;
  const device = await db.prepare("SELECT id, name, made, used FROM devices WHERE mark = ?").bind(await hash(key)).first<Device>();
  if (device && (device.used ?? 0) < now - HOUR) await db.prepare("UPDATE devices SET used = ? WHERE id = ?").bind(now, device.id).run();
  return device;
}

export interface Source {
  id: string;
  name: string | null;
}

/** Where entries can come from, to choose from: every device in use, and whatever else has some. */
export async function listSources(db: D1Database, used: Set<string>): Promise<Source[]> {
  const { results } = await db.prepare("SELECT id, name, mark IS NOT NULL AS current FROM devices ORDER BY current DESC, made, id").all<Source & { current: number }>();
  return [
    ...results.filter(({ id, current }) => current || used.has(id)).map(({ id, name }) => ({ id, name })),
    ...["page", "assistant"].filter((id) => used.has(id)).map((id) => ({ id, name: null })),
  ];
}

/** What to call the one who wrote an entry. */
export async function writerNames(db: D1Database): Promise<Map<string, string>> {
  const { results } = await db.prepare("SELECT id, name FROM devices").all<{ id: string; name: string }>();
  return new Map(results.map(({ id, name }) => [id, name]));
}
