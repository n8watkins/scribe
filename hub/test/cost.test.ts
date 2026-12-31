/** The numbers in section 7 of `docs/HUB.md`: what one request takes from the free plan's daily amounts. */
import { beforeEach, expect, it } from "vitest";
import { madeUp } from "../preview/made-up.js";
import { apply, find, get, news, overview, type Question } from "../src/store";
import { db, emptyHub, note, NOW, question } from "./helpers";

const MANY = 2000;
let cost = { queries: 0, read: 0, written: 0 };

/** The database, with a count of what it is asked. */
const inner = Symbol("statement");
const add = (answer: D1Result) => {
  cost.read += answer.meta.rows_read;
  cost.written += answer.meta.rows_written;
  return answer;
};
/** A batch counts as one query against the limit for a request. */
const once = <T>(answer: T): T => {
  cost.queries += 1;
  return answer;
};
function watch(statement: D1PreparedStatement): any {
  return {
    [inner]: statement,
    bind: (...values: unknown[]) => watch(statement.bind(...values)),
    all: async () => once(add(await statement.all())),
    run: async () => once(add(await statement.run())),
    first: async () => once(add(await statement.all())).results[0] ?? null,
  };
}
const watched = {
  prepare: (sql: string) => watch(db.prepare(sql)),
  batch: async (statements: any[]) => once((await db.batch(statements.map((one) => one[inner]))).map(add)),
} as unknown as D1Database;

const costOf = async (work: () => Promise<unknown>) => {
  cost = { queries: 0, read: 0, written: 0 };
  await work();
  return cost;
};

const ask = (more: Partial<Question>) => question({ kinds: ["note"], limit: 30, characters: 300, ...more });

beforeEach(async () => {
  await emptyHub();
  const all = madeUp(NOW, MANY).map(({ id, kind, text, made }) => note(id, text, { kind, made }));
  for (let at = 0; at < MANY; at += 50) await apply(db, all.slice(at, at + 50), "page", NOW);
});

it("is what docs/HUB.md says", async () => {
  const fifty = Array.from({ length: 50 }, (_, at) => note(`tx_new_${at}`, `a few words ${at} to look for later`));
  const adding = await costOf(() => apply(watched, fifty, "page", NOW));
  expect(adding.written).toBe(50 * 5 + 1);
  expect(adding.queries).toBeLessThan(5);

  const page = await costOf(() => news(watched, null, null));
  expect(page.read).toBeLessThan(5 * 201);
  let end = await news(db, null, null);
  while (end.more) end = await news(db, end.after, null);
  const nothingNew = await costOf(() => news(watched, end.after, null));
  expect(nothingNew.read).toBeLessThan(10);

  const list = await costOf(() => find(watched, ask({}), NOW));
  expect(list.read).toBeLessThan(2 * 31 + 5);
  const older = await costOf(() => find(watched, ask({ kinds: ["dictation"], after: { made: NOW - 90 * 24 * 3600 * 1000, id: "tx_x" } }), NOW));
  expect(older.read).toBeLessThan(2 * 31 + 5);

  const common = await costOf(() => find(watched, ask({ kinds: ["dictation"], words: "the" }), NOW));
  expect(common.read).toBeLessThan(3 * MANY);
  expect(common.queries).toBeLessThan(5);

  // Filters that let most entries through cost no more than the list. One that
  // lets hardly any through has to look at all of them.
  for (const more of [{ order: "oldest" }, { length: "short" }, { without: "lighthouse" }] as const) {
    expect((await costOf(() => find(watched, ask({ kinds: ["note", "dictation"], ...more }), NOW))).read, JSON.stringify(more)).toBeLessThan(200);
  }
  const both = ["note", "dictation"] as Question["kinds"];
  expect((await costOf(() => find(watched, ask({ kinds: both, sources: ["nobody"], length: "long" }), NOW))).read).toBeLessThan(1.1 * MANY);
  expect((await costOf(() => find(watched, ask({ kinds: both, without: "the" }), NOW))).read).toBeLessThan(3.1 * MANY);
  const worst = ask({ kinds: both, words: "the", without: "a", sources: ["nobody"], length: "long", order: "oldest" });
  expect((await costOf(() => find(watched, worst, NOW))).read).toBeLessThan(5 * MANY);
  expect((await costOf(() => overview(watched, NOW))).read).toBeLessThan(1.1 * MANY);

  // An hour of talking is one entry like any other.
  const hour = Array.from({ length: 10_000 }, (_, at) => `word${at % 3000}`).join(" ");
  expect((await costOf(() => apply(watched, [note("tx_hour", hour, { kind: "dictation" })], "page", NOW))).written).toBe(5 + 1);

  const one = await costOf(() => get(watched, "tx_first_3", NOW));
  expect(one.read).toBeLessThan(5);
});
