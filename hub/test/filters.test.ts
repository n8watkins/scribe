/** The filters of the list: each alone, all together, and page after page in both orders. */
import { beforeEach, describe, expect, it } from "vitest";
import { DEVICES, madeUp } from "../preview/made-up.js";
import type { Version } from "../src/entries";
import { apply, find, setKeepDays, type Position, type Question } from "../src/store";
import { Browser, DAY, db, Device, emptyHub, note, NOW, question } from "./helpers";

beforeEach(emptyHub);

const put = (writer: string, ...entries: Version[]) => apply(db, entries, writer, NOW);
const ids = async (more: Partial<Question>) => (await find(db, question(more), NOW)).entries.map(({ id }) => id);

/** Page after page, as the page and Claude go through a list. */
async function through(more: Partial<Question>, limit: number): Promise<string[]> {
  const all: string[] = [];
  let after: Position | null = null;
  do {
    const found = await find(db, question({ ...more, after, limit }), NOW);
    all.push(...found.entries.map(({ id }) => id));
    after = found.next;
  } while (after);
  return all;
}

describe("the words", () => {
  beforeEach(() =>
    put(
      "page",
      note("tx_1", "Buy oat milk, and bread."),
      note("tx_2", "Oat biscuits with milk"),
      note("tx_3", "The milkman brought oat milkshakes."),
      note("tx_4", "Something else.", { summary: "Oat\nmilk!" }),
      note("tx_5", "Oat", { summary: "milk" }),
    ),
  );

  it("as one phrase stand next to each other, in that order, whole, in the text or the summary", async () => {
    expect(await ids({ words: "oat milk" })).toEqual(["tx_5", "tx_4", "tx_3", "tx_2", "tx_1"]);
    expect(await ids({ words: "OAT  milk", exact: true })).toEqual(["tx_4", "tx_1"]);
    expect(await ids({ words: "milk oat", exact: true })).toEqual([]);
    const { entries } = await find(db, question({ words: "oat milk", exact: true, limit: 2 }), NOW);
    expect(entries[1]!.excerpt).toBe("Buy \u0002oat milk\u0003, and bread.");
  });

  it("that must not be there are looked for one by one, whole, also without other words", async () => {
    expect(await ids({ without: "biscuits bread" })).toEqual(["tx_5", "tx_4", "tx_3"]);
    expect(await ids({ words: "oat", without: "Milk" })).toEqual(["tx_3"]);
    // The start of a word hides nothing: nobody would see what is missing.
    expect(await ids({ without: "milks brea" })).toHaveLength(5);
    expect(await ids({ without: "- !" })).toHaveLength(5);
    expect(await ids({ without: "a b c d e f g h i j k l m bread" })).not.toContain("tx_1");
    expect(await ids({ without: "x ".repeat(100) })).toHaveLength(5);
  });

  it("are never taken for search syntax", async () => {
    for (const words of ['oat" OR "bread', "oat NOT milk", "text:oat", "NEAR(oat milk)"]) {
      expect(await ids({ words, exact: true }), words).toEqual([]);
      await ids({ without: words });
    }
    for (const words of ["oat*", "(oat", "-oat", '"oat']) expect(await ids({ words, exact: true }), words).toHaveLength(5);
    expect(await ids({ words: '"', exact: true })).toEqual([]);
    expect(await ids({ without: "NOT bread" })).toHaveLength(4);
  });

  it("work in scripts without spaces", async () => {
    await put("page", note("tx_a", "明日は東京 trip に行きます"), note("tx_b", "東京の天気"), note("tx_c", "Trip", { summary: "大阪" }));
    expect(await ids({ words: "東京 trip", exact: true })).toEqual(["tx_a"]);
    expect(await ids({ words: "trip 東京", exact: true })).toEqual([]);
    expect(await ids({ words: "trip", without: "大阪" })).toEqual(["tx_a"]);
    expect(await ids({ without: `${"猫 ".repeat(90)}大阪 東京` })).toHaveLength(5);
  });
});

describe("the other filters", () => {
  it("count words: short is under 50, long is 200 or more", async () => {
    await put("page", ...[49, 50, 199, 200].map((count) => note(`tx_${count}`, "word ".repeat(count))));
    expect(await ids({ length: "short" })).toEqual(["tx_49"]);
    expect(await ids({ length: "long" })).toEqual(["tx_200"]);
  });

  it("know where an entry comes from, as the page says it", async () => {
    await put("pc", note("tx_pc", "One."), note("tx_changed", "Two."));
    await put("page", note("tx_page", "Three."), note("tx_changed", "Two!", { base: 1 }));
    await put("assistant", note("tx_claude", "Four.", { savedBy: "Claude" }));
    // Saved by an assistant on the PC, and changed by hand since.
    await put("pc", note("tx_claude_pc", "Five.", { savedBy: "Claude" }));
    await put("page", note("tx_claude_pc", "Five!", { base: 1 }));
    expect(await ids({ sources: ["pc"] })).toEqual(["tx_pc"]);
    expect(await ids({ sources: ["page"] })).toEqual(["tx_page", "tx_changed"]);
    expect(await ids({ sources: ["assistant"] })).toEqual(["tx_claude_pc", "tx_claude"]);
    expect(await ids({ sources: ["pc", "page"] })).toEqual(["tx_pc", "tx_page", "tx_changed"]);
    expect(await ids({ sources: ["nobody"] })).toEqual([]);
  });

  it("take days by the clock where the entry was made, both ends included", async () => {
    const at = (time: string, offset: number) => ({ made: Date.parse(time), offset });
    await put("page", note("tx_before", "a", at("2026-12-01T07:59:59Z", -480)), note("tx_first", "b", at("2026-12-01T08:00:00Z", -480)));
    await put("page", note("tx_last", "c", at("2026-12-03T10:59:59Z", 780)), note("tx_after", "d", at("2026-12-03T11:00:00Z", 780)));
    expect(await ids({ from: "2026-12-01", to: "2026-12-03", order: "oldest" })).toEqual(["tx_first", "tx_last"]);
  });
});

describe("page after page", () => {
  it("misses nothing and repeats nothing, in both orders, also when many were made in the same moment", async () => {
    const made = NOW - DAY;
    const all = Array.from({ length: 23 }, (_, at) => note(`tx_${at + 10}`, "Same.", { made: made + Math.floor(at / 9), kind: at % 3 === 0 ? "note" : "dictation" }));
    await put("page", ...all);
    const rising = all.map(({ id }) => id);
    const said = all.filter(({ kind }) => kind === "dictation").map(({ id }) => id);
    for (const limit of [1, 4, 22, 23]) {
      expect(await through({}, limit), `newest, ${limit}`).toEqual([...rising].reverse());
      expect(await through({ order: "oldest" }, limit), `oldest, ${limit}`).toEqual(rising);
      expect(await through({ order: "oldest", words: "same", kinds: ["dictation"] }, limit)).toEqual(said);
    }
  });

  it("agrees with a plain look at every entry, whatever is combined", async () => {
    const all = madeUp(NOW, 400).map(({ device, ...one }, at) =>
      note(one.id, at % 9 === 0 ? `${one.text} ${"More words. ".repeat(100)}` : one.text, {
        ...one,
        offset: at % 2 ? -480 : 330,
        savedBy: at % 11 === 0 ? "Claude" : null,
        origin: String(device),
      }),
    );
    for (const device of DEVICES.keys()) {
      const own = all.filter(({ origin }) => origin === String(device));
      for (let at = 0; at < own.length; at += 50) await put(DEVICES[device]!, ...own.slice(at, at + 50));
    }
    await setKeepDays(db, 30);

    const tokens = (text: string) => ` ${text.toLowerCase().split(/[^\p{L}\p{N}]+/u).filter(Boolean).join(" ")} `;
    const plain = all.map((one) => ({
      ...one,
      fields: [tokens(one.text), tokens(one.summary)],
      day: new Date(one.made + one.offset! * 60_000).toISOString().slice(0, 10),
      count: one.text.match(/\S+/g)!.length,
      source: one.savedBy ? "assistant" : DEVICES[Number(one.origin)]!,
    }));
    const expected = (asked: Question) =>
      plain
        .filter((one) => {
          const has = (part: string) => one.fields.some((field) => field.includes(part));
          return (
            asked.kinds.includes(one.kind) &&
            (one.kind === "note" || one.made >= NOW - 30 * DAY) &&
            (asked.exact ? has(tokens(asked.words)) : asked.words.split(" ").every((word) => has(` ${word}`))) &&
            !(asked.without && asked.without.split(" ").some((word) => has(` ${word} `))) &&
            (!asked.sources || asked.sources.includes(one.source)) &&
            (!asked.from || one.day >= asked.from) &&
            (!asked.to || one.day <= asked.to) &&
            (asked.length !== "short" || one.count < 50) &&
            (asked.length !== "long" || one.count >= 200)
          );
        })
        .sort((a, b) => (asked.order === "newest" ? b.made - a.made : a.made - b.made))
        .map(({ id }) => id);

    const pick = <T>(from: readonly T[], at: number) => from[at % from.length]!;
    let found = 0;
    for (let at = 0; at < 240; at += 1) {
      // Lists of lengths without a common divisor, so that everything meets everything.
      const asked = question({
        kinds: pick<Question["kinds"]>([["note"], ["dictation"], ["note", "dictation"]], at),
        words: pick(["the", "th", "about the", "the paint samples", "ask"], at),
        exact: pick([false, true, false, false, false, true, false], at),
        without: pick(["", "maya", "", "lunch jonas", "", "", "drawings friday", "", "", "", ""], at),
        sources: pick([null, null, [DEVICES[0]!], null, null, [DEVICES[1]!], null, null, ["assistant"], null, null, null, null], at),
        length: pick([null, null, null, null, "short", null, null, null, null, null, null, "long", null, null, null, null, null] as const, at),
        order: pick(["newest", "newest", "oldest", "oldest"] as const, at),
        from: pick([null, null, null, "2026-11-20"], Math.floor(at / 4)),
        to: pick([null, null, "2026-12-20", null, null], Math.floor(at / 3)),
      });
      const right = expected(asked);
      expect(await through(asked, 50), JSON.stringify(asked)).toEqual(right);
      if (right.length > 0) found += 1;
    }
    expect(found).toBeGreaterThan(100);
  });
});

describe("what the page asks", () => {
  let page: Browser;
  beforeEach(async () => {
    page = await new Browser().signIn();
  });
  const list = async (query: Record<string, string>) => {
    const { entries, next } = await page.json("GET", `entries?${new URLSearchParams(query)}`);
    return { ids: entries.map(({ id }: { id: string }) => id) as string[], next };
  };

  it("reaches every filter", async () => {
    const at = (day: string) => Date.parse(`${day}T12:00:00Z`);
    await put(
      "page",
      note("tx_note", "Red boat on the lake.", { made: at("2026-12-21") }),
      note("tx_said", "The boat is red.", { made: at("2026-12-22"), kind: "dictation" }),
      note("tx_claude", "A blue boat.", { made: at("2026-12-23"), savedBy: "Claude" }),
      note("tx_long", "Red boat. ".repeat(100), { made: at("2026-12-24") }),
    );
    expect((await list({ kind: "all" })).ids).toEqual(["tx_long", "tx_claude", "tx_said", "tx_note"]);
    expect((await list({ kind: "all", order: "oldest" })).ids).toEqual(["tx_note", "tx_said", "tx_claude", "tx_long"]);
    expect((await list({ kind: "all", words: "red boat", exact: "1" })).ids).toEqual(["tx_long", "tx_note"]);
    expect((await list({ kind: "all", without: "red" })).ids).toEqual(["tx_claude"]);
    expect((await list({ kind: "all", from: "2026-12-22", to: "2026-12-23" })).ids).toEqual(["tx_claude", "tx_said"]);
    expect((await list({ kind: "all", source: "assistant" })).ids).toEqual(["tx_claude"]);
    expect((await list({ kind: "all", source: "page", length: "short", words: "boat", without: "lake" })).ids).toEqual(["tx_said"]);
    expect((await list({ kind: "all", length: "long" })).ids).toEqual(["tx_long"]);
    // What wasn't filled in filters nothing.
    expect((await list({ kind: "all", words: "", exact: "", without: "", from: "", to: "", source: "", length: "", order: "", after: "" })).ids).toHaveLength(4);
    expect((await list({ kind: "all", from: "2026-12-23", to: "2026-12-22" })).ids).toEqual([]);
  });

  it("goes on after a page in both orders, with both kinds", async () => {
    const all = Array.from({ length: 40 }, (_, at) => note(`tx_${at + 10}`, "One of many.", { made: NOW - 40_000 + at * 1000, kind: at % 2 ? "note" : "dictation" }));
    await put("page", ...all);
    const rising = all.map(({ id }) => id);
    for (const [order, right] of [["oldest", rising], ["newest", [...rising].reverse()]] as const) {
      const first = await list({ kind: "all", order });
      const second = await list({ kind: "all", order, after: first.next });
      expect([first.ids.length, second.next]).toEqual([30, null]);
      expect([...first.ids, ...second.ids]).toEqual(right);
    }
  });

  it("is refused when it makes no sense", async () => {
    const long = "word ".repeat(41);
    const bad = { kind: "notes", exact: "yes", from: "2026-02-30", to: "tomorrow", source: "Phone", length: "medium", order: "random", after: "1.x", without: long };
    for (const [name, value] of Object.entries(bad)) {
      const response = await page.ask("GET", `entries?${new URLSearchParams({ kind: "all", [name]: value })}`);
      expect(response.status, name).toBe(400);
      expect(await response.json()).toEqual({ error: "bad_request" });
    }
    // Cut short, a phrase would be another phrase. Single words only find more.
    expect((await page.ask("GET", `entries?${new URLSearchParams({ kind: "all", words: long, exact: "1" })}`)).status).toBe(400);
    expect((await page.ask("GET", `entries?${new URLSearchParams({ kind: "all", words: long })}`)).status).toBe(200);
  });

  it("can choose from the devices, and from whatever else has entries", async () => {
    expect((await page.json("GET", "start")).sources).toEqual([]);
    const desk = await Device.add("Desk");
    const phone = await Device.add("Phone");
    await Device.add("Never used");
    const { devices } = await page.json("GET", "settings");
    const id = (name: string) => devices.find((one: { name: string }) => one.name === name).id;
    desk.write("tx_1", "One.");
    phone.write("tx_2", "Two.", { kind: "dictation", made: Date.now() - 20 * DAY });
    await desk.sync();
    await phone.sync();
    const named = (...names: string[]) => names.map((name) => ({ id: id(name), name }));
    expect((await page.json("GET", "start")).sources).toEqual(named("Desk", "Phone", "Never used"));
    expect((await list({ kind: "all", source: id("Phone") })).ids).toEqual(["tx_2"]);
    expect((await list({ kind: "all", source: crypto.randomUUID() })).ids).toEqual([]);

    for (const name of ["Phone", "Never used"]) await page.ask("DELETE", `devices/${id(name)}`);
    await page.ask("PUT", "entries/tx_3", { base: 0, kind: "note", text: "Three.", offset: 0 });
    await apply(db, [note("tx_4", "Four.", { savedBy: "Claude" })], "assistant", Date.now());
    const start = await page.json("GET", "start");
    expect(start.sources).toEqual([...named("Desk", "Phone"), { id: "page", name: null }, { id: "assistant", name: null }]);
    expect(start.counts).toEqual({ notes: 3, dictations: 1 });
    // Past the age limit, nothing of the phone is left to see.
    await page.ask("PUT", "keep", { days: 7, sure: true });
    expect((await page.json("GET", "start")).sources).toEqual([...named("Desk"), { id: "page", name: null }, { id: "assistant", name: null }]);
  });
});
