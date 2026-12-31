import { beforeEach, describe, expect, it } from "vitest";
import { apply, countOlder, counts, eraseOld, find, FOUND, get, news, setKeepDays, type Question } from "../src/store";
import { DAY, db, emptyHub, note, NOW } from "./helpers";

beforeEach(emptyHub);

const ask = (more: Partial<Question> = {}): Question => ({
  kinds: ["note", "dictation"],
  words: "",
  from: null,
  to: null,
  after: null,
  limit: 50,
  characters: 1000,
  ...more,
});
const ids = async (more: Partial<Question> = {}) => (await find(db, ask(more), NOW)).entries.map(({ id }) => id);
const put = (...entries: Parameters<typeof note>[]) =>
  apply(
    db,
    entries.map((one) => note(...one)),
    "page",
    NOW,
  );

describe("searching", () => {
  it("finds every word in any order, by its start, without accents or capitals", async () => {
    await put(["tx_1", "Buy oat milk at the café."], ["tx_2", "The milkman came."], ["tx_3", "Nothing here."]);
    expect(await ids({ words: "MILK buy" })).toEqual(["tx_1"]);
    expect(await ids({ words: "milk" })).toEqual(["tx_2", "tx_1"]);
    expect(await ids({ words: "cafe" })).toEqual(["tx_1"]);
    expect(await ids({ words: "milk nothing" })).toEqual([]);
  });

  it("looks in the summary too, and marks what it found", async () => {
    await put(["tx_1", "We talked for a while.", { summary: "The roof needs repair." }]);
    const found = await find(db, ask({ words: "roof" }), NOW);
    expect(found.entries[0]!.excerpt).toBe(`The ${FOUND.start}roof${FOUND.end} needs repair.`);
  });

  it("takes nothing for search syntax", async () => {
    await put(["tx_1", 'He said "hi, there" AND left -- C++ (really) * NEAR text:x'], ["tx_2", "plain"]);
    for (const words of ['"', '"hi', "AND", "OR", "NOT", "NEAR(", "text:x", "*", "(", "left -", "C++", "a^b", "' OR 1=1 --", "\u0000hi", "{x}", ";"]) {
      await expect(ids({ words })).resolves.toBeInstanceOf(Array);
    }
    expect(await ids({ words: "AND" })).toEqual(["tx_1"]);
    expect(await ids({ words: 'x" OR "plain' })).toEqual([]);
    // Only signs: nothing to look for, so nothing is found, not everything.
    expect(await ids({ words: "*" })).toEqual([]);
  });

  it("finds words in scripts without spaces", async () => {
    await put(["tx_1", "明日は牛乳を買う"], ["tx_2", "今日は休み milk"]);
    expect(await ids({ words: "牛乳" })).toEqual(["tx_1"]);
    expect(await ids({ words: "milk 今日" })).toEqual(["tx_2"]);
  });

  it("goes on where the page before ended, also between entries of the same moment", async () => {
    await put(
      ...Array.from({ length: 23 }, (_, i): Parameters<typeof note> => [
        `tx_${String(i).padStart(2, "0")}`,
        `milk ${i}`,
        { made: NOW - Math.floor(i / 5) * 1000, kind: i % 2 ? "note" : "dictation" },
      ]),
    );
    for (const words of ["", "milk"]) {
      const seen: string[] = [];
      let after: Question["after"] = null;
      do {
        const found = await find(db, ask({ words, after, limit: 4 }), NOW);
        seen.push(...found.entries.map(({ id }) => id));
        after = found.next;
      } while (after);
      expect(new Set(seen).size).toBe(23);
      expect(seen).toHaveLength(23);
      expect(seen).toEqual(await ids({ words }));
    }
  });

  it("goes by the day where the entry was made", async () => {
    const late = Date.UTC(2026, 11, 28, 3, 0);
    await put(["tx_1", "evening in California", { made: late, offset: -480 }], ["tx_2", "morning in Berlin", { made: late, offset: 60 }]);
    expect(await ids({ from: "2026-12-27", to: "2026-12-27" })).toEqual(["tx_1"]);
    expect(await ids({ from: "2026-12-28", to: "2026-12-28" })).toEqual(["tx_2"]);
    expect(await ids({ from: "2026-12-27" })).toHaveLength(2);
  });
});

describe("what is deleted", () => {
  const raw = async () => {
    let all = "";
    for (const table of ["entries", "removed", "state", "devices", "words_data", "words_idx", "words_docsize"]) {
      const { results } = await db.prepare(`SELECT * FROM ${table}`).all();
      // Bytes come as lists of numbers.
      all += JSON.stringify(results, (_, value) => (Array.isArray(value) && typeof value[0] === "number" ? String.fromCharCode(...value) : value));
    }
    return all;
  };

  it("leaves nothing of its words in the database, also not in the search index", async () => {
    await put(["tx_1", "The zebracorn password is swordfishy.", { summary: "About a zebracorn." }], ["tx_2", "Something else."]);
    // The index cuts words that begin alike, so only the end of one is sure to be there.
    expect((await raw()).split("ebracorn").length).toBeGreaterThan(3);
    await apply(db, [{ id: "tx_1", removed: true }], "page", NOW);
    const left = await raw();
    for (const word of ["ebracorn", "wordfishy", "assword"]) expect(left).not.toContain(word);
    expect(left).toContain("tx_1");
    expect(await ids({ words: "zebracorn" })).toEqual([]);
    expect(await ids()).toEqual(["tx_2"]);
  });

  it("keeps the index right through edits and deletions", async () => {
    await put(...Array.from({ length: 40 }, (_, i): Parameters<typeof note> => [`tx_${i}`, `word${i} common`]));
    const changes = Array.from({ length: 20 }, (_, i) =>
      i % 2 ? { id: `tx_${i}`, removed: true as const } : note(`tx_${i}`, `changed${i} common`, { base: 1 }),
    );
    await apply(db, changes, "page", NOW);
    await db.prepare("INSERT INTO words (words, rank) VALUES ('integrity-check', 1)").run();
    expect(await ids({ words: "common" })).toHaveLength(30);
    expect(await ids({ words: "word2" })).not.toContain("tx_2");
    expect(await ids({ words: "changed2" })).toEqual(["tx_2"]);
  });
});

describe("the age limit", () => {
  const old = NOW - 40 * DAY;
  const stored = async () => (await db.prepare("SELECT id FROM entries ORDER BY id").all()).results.map(({ id }) => id);

  beforeEach(() =>
    put(
      ["tx_old", "an old dictation", { kind: "dictation", made: old }],
      ["tx_week", "ten days ago", { kind: "dictation", made: NOW - 10 * DAY }],
      ["tx_new", "a new one", { kind: "dictation" }],
      ["tx_note", "an old note", { made: old }],
    ),
  );

  it("keeps everything unless told otherwise", async () => {
    await eraseOld(db, NOW, 100);
    expect(await ids()).toHaveLength(4);
  });

  it("hides at once, erases a little at a time, and leaves notes alone", async () => {
    expect(await countOlder(db, 30, NOW)).toBe(1);
    expect(await countOlder(db, 7, NOW)).toBe(2);
    await setKeepDays(db, 7);
    expect(await ids()).toEqual(["tx_new", "tx_note"]);
    expect(await ids({ words: "dictation" })).toEqual([]);
    expect(await get(db, "tx_old", NOW)).toBeNull();
    expect(await counts(db, NOW)).toEqual({ notes: 1, dictations: 1 });
    await eraseOld(db, NOW, 1);
    expect(await stored()).toEqual(["tx_new", "tx_note", "tx_week"]);
    await eraseOld(db, NOW, 100);
    expect(await stored()).toEqual(["tx_new", "tx_note"]);
  });

  it("tells no device to delete anything", async () => {
    const { after } = await news(db, null, null);
    await setKeepDays(db, 7);
    await eraseOld(db, NOW, 100);
    expect(await news(db, after, null)).toMatchObject({ changes: [], startOver: false });
  });

  it("doesn't take an old transcription back, but takes it as a note", async () => {
    await setKeepDays(db, 30);
    await eraseOld(db, NOW, 100);
    const sent = note("tx_old", "an old dictation", { kind: "dictation", made: old, base: 1 });
    expect((await apply(db, [sent], "page", NOW)).results).toEqual([{ id: "tx_old", result: "aged" }]);
    expect((await apply(db, [{ ...sent, kind: "note" }], "page", NOW)).results).toEqual([{ id: "tx_old", result: "saved", rev: 2 }]);
  });
});

it("costs the rows that docs/HUB.md says", async () => {
  let written = 0;
  const watched = {
    prepare: (sql: string) => db.prepare(sql),
    batch: async (statements: D1PreparedStatement[]) => {
      const answers = await db.batch(statements);
      written += answers.reduce((sum, { meta }) => sum + meta.rows_written, 0);
      return answers;
    },
  } as unknown as D1Database;
  await apply(
    watched,
    Array.from({ length: 50 }, (_, i) => note(`tx_${i}`, `a few words ${i} to look for later`)),
    "page",
    NOW,
  );
  expect(written).toBe(50 * 5 + 1);
});
