/** `POST /sync/v1`: a device sends what changed there and gets what changed elsewhere. `docs/HUB.md`, section 3. */
import { findDevice } from "./access";
import { json, problem, readJson } from "./body";
import { isId, LIMITS, readChange, toWire, type Change, type Entry } from "./entries";
import { apply, news, type Result } from "./store";

type Wired = { id: string | null; result: string; [more: string]: unknown };

export async function sync(request: Request, db: D1Database, now: number): Promise<Response> {
  if (request.method !== "POST") return json({ error: "method" }, 405, { allow: "POST" });
  // Before anything of the body is read.
  const device = await findDevice(request, db, now);
  if (!device) return json({ error: "unknown_key" }, 401, { "www-authenticate": "Bearer" });

  const read = await readJson(request, LIMITS.body);
  if ("refusal" in read) return read.refusal;
  const { send = [], after = null } = read.value;
  if (!Array.isArray(send) || (after !== null && typeof after !== "string")) return problem(400, "bad_request");
  if (send.length > LIMITS.batch) return problem(413, "too_many");

  const changes: Change[] = [];
  const answers: (Wired | string)[] = [];
  for (const one of send as unknown[]) {
    const change = readChange(one);
    if ("refused" in change) {
      const id = (one as { id?: unknown } | null)?.id;
      answers.push({ id: isId(id) ? id : null, result: "refused", why: change.refused });
    } else {
      changes.push(change);
      answers.push(change.id);
    }
  }
  if (new Set(changes.map(({ id }) => id)).size < changes.length) return problem(400, "same_id_twice");

  const { results, own } = await apply(db, changes, device.id, now);
  const byId = new Map(results.map((result) => [result.id, wired(result)]));
  const fresh = await news(db, after, own);
  return json({
    device: device.name,
    results: answers.map((one) => (typeof one === "string" ? byId.get(one)! : one)),
    start_over: fresh.startOver,
    changes: fresh.changes.map((change) => ("removed" in change ? change : toWire(change as Entry))),
    after: fresh.after,
    more: fresh.more,
  });
}

function wired(result: Result): Wired {
  if (result.result !== "settled") return result;
  return { ...result, entry: toWire(result.entry), copy: result.copy && toWire(result.copy) };
}
