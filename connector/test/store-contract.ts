import { describe, expect, it } from "vitest";
import type { Entry, NoteStore, Position, Question } from "../src/store";
import { entry } from "./helpers";

const HELD: Entry[] = [
  entry("tx_a", "2026-11-30", "23:50", "Call the plumber about the sink."),
  // Two of one moment, and one that was made at a later moment on an earlier day, in another time zone.
  entry("tx_b", "2026-12-01", "09:00", "Buy oat milk and bread.", { summary: "Groceries" }),
  entry("tx_c", "2026-12-01", "09:00", "Milk the idea of a cheese club."),
  entry("tx_d", "2026-12-01", "22:00", "Water the ferns.", { madeMs: Date.parse("2026-12-02T03:00:00Z") }),
  entry("tx_e", "2026-12-02", "01:00", "Dear Kim, thanks for the milk.", { kind: "dictation", device: "phone" }),
  entry("tx_gone", "2026-12-01", "10:00", "Milk that was removed."),
];

/** What the tools rely on. Every store has to pass it, wherever it keeps the notes. */
export function storeContract(name: string, open: (entries: Entry[], removed: string[]) => Promise<NoteStore>) {
  describe(`the store: ${name}`, () => {
    const ask = async (more: Partial<Question> = {}) => {
      const store = await open(HELD, ["tx_gone"]);
      const question: Question = { words: [], from: null, to: null, kinds: ["note", "dictation"], newestFirst: true, after: null, limit: 50, ...more };
      const ids: string[] = [];
      let after: Position | null = question.after;
      let pages = 0;
      do {
        const found = await store.find({ ...question, after });
        expect(found.entries.length).toBeLessThanOrEqual(question.limit);
        ids.push(...found.entries.map(({ id }) => id));
        after = found.next;
        pages += 1;
        expect(pages).toBeLessThan(50);
      } while (after);
      return ids;
    };

    it("gives everything once, in order, and nothing that was removed", async () => {
      expect(await ask()).toEqual(["tx_d", "tx_e", "tx_c", "tx_b", "tx_a"]);
      expect(await ask({ newestFirst: false })).toEqual(["tx_a", "tx_b", "tx_c", "tx_e", "tx_d"]);
    });
    it("gives the same in small pages, also between two of one moment", async () => {
      for (const limit of [1, 2, 3]) {
        expect(await ask({ limit })).toEqual(["tx_d", "tx_e", "tx_c", "tx_b", "tx_a"]);
        expect(await ask({ limit, newestFirst: false })).toEqual(["tx_a", "tx_b", "tx_c", "tx_e", "tx_d"]);
      }
    });
    it("goes by the day where the note was made", async () => {
      expect(await ask({ from: "2026-12-01", to: "2026-12-01" })).toEqual(["tx_d", "tx_c", "tx_b"]);
      expect(await ask({ from: "2026-12-02" })).toEqual(["tx_e"]);
      expect(await ask({ to: "2026-11-30" })).toEqual(["tx_a"]);
    });
    it("needs every word, in the text or the summary", async () => {
      expect(await ask({ words: ["milk"] })).toEqual(["tx_e", "tx_c", "tx_b"]);
      expect(await ask({ words: ["bread", "milk"] })).toEqual(["tx_b"]);
      expect(await ask({ words: ["groceries"] })).toEqual(["tx_b"]);
      expect(await ask({ words: ["removed"] })).toEqual([]);
      expect(await ask({ words: ["%"] })).toEqual([]);
    });
    it("gives only the kinds asked for", async () => {
      expect(await ask({ kinds: ["note"] })).toEqual(["tx_d", "tx_c", "tx_b", "tx_a"]);
      expect(await ask({ kinds: ["dictation"] })).toEqual(["tx_e"]);
    });
    it("gives an entry back as it is", async () => {
      const store = await open(HELD, ["tx_gone"]);
      const { entries } = await store.find({ words: ["bread"], from: null, to: null, kinds: ["note"], newestFirst: true, after: null, limit: 1 });
      expect(entries).toEqual([HELD[1]]);
    });
    it("counts without what was removed", async () => {
      const store = await open(HELD, ["tx_gone", "tx_d"]);
      expect(await store.about()).toMatchObject({ notes: 3, dictations: 1, newestDay: "2026-12-02", problems: [] });
    });
  });
}
