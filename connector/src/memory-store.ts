/**
 * Notes in memory, all of them invented. It stands in until it is decided
 * where the real ones are kept, and the tests use it.
 */
import { comparePositions, type About, type Entry, type Found, type NoteStore, type Question } from "./store";

export class MemoryStore implements NoteStore {
  constructor(
    private readonly entries: readonly Entry[],
    private readonly removed: ReadonlySet<string> = new Set(),
  ) {}

  async find(question: Question): Promise<Found> {
    const way = question.newestFirst ? -1 : 1;
    const matching = this.kept()
      .filter(
        (entry) =>
          question.kinds.includes(entry.kind) &&
          (!question.from || entry.day >= question.from) &&
          (!question.to || entry.day <= question.to) &&
          (!question.after || comparePositions(entry, question.after) * way > 0) &&
          question.words.every((word) => `${entry.text}\n${entry.summary ?? ""}`.toLowerCase().includes(word)),
      )
      .sort((a, b) => comparePositions(a, b) * way);
    const entries = matching.slice(0, question.limit);
    const last = entries.at(-1);
    return { entries, next: last && matching.length > entries.length ? { madeMs: last.madeMs, id: last.id } : null };
  }

  async about(): Promise<About> {
    const kept = this.kept();
    return {
      source: "Invented example notes. This connector isn't finished and can't reach your own notes yet.",
      notes: kept.filter(({ kind }) => kind === "note").length,
      dictations: kept.filter(({ kind }) => kind === "dictation").length,
      newestDay: kept.map(({ day }) => day).sort().at(-1) ?? null,
      problems: [],
    };
  }

  private kept(): Entry[] {
    return this.entries.filter(({ id }) => !this.removed.has(id));
  }
}

function example(id: string, kind: Entry["kind"], day: string, time: string, text: string, more: Partial<Entry> = {}): Entry {
  const madeMs = Date.parse(`${day}T${time}:00Z`);
  return { id, rev: 1, kind, madeMs, day, time, text, summary: null, device: "pc", savedBy: null, ...more };
}

export const EXAMPLES: readonly Entry[] = [
  example("tx_example_1", "note", "2026-12-01", "09:15", "Plant the tulip bulbs before the first frost.", { device: "phone" }),
  example("tx_example_2", "note", "2026-12-03", "18:40", "Idea for the reading club: one short story a week.", {
    summary: "Reading club, weekly short stories.",
  }),
  example("tx_example_3", "dictation", "2026-12-03", "18:55", "Hi Robin, the reading club meets on Thursday at seven."),
];
