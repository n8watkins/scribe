// @ts-check
/** Answers like the hub, from memory: for looking at the page without a server. Any password signs in. */
import { DEVICES, madeUp } from "./made-up.js";

/** What the made-up microphone "heard", in this order. */
const HEARD = [
  "These words are made up, because this preview doesn't use your microphone. On your own page, what you say shows up here.",
  "Talk as long as you like, a few seconds or most of an hour. The words keep coming while you talk.",
  "Press Stop and it is saved by itself. Press Note first, and it goes to your notes instead.",
];

/** A microphone that only looks like one. @param {Parameters<typeof openMicrophone>[0]} to @returns {Promise<OpenMicrophone>} */
export async function fakeMicrophone({ onLevel, onPiece }) {
  await new Promise((resolve) => setTimeout(resolve, 250));
  let at = 0;
  // The real one sends a piece at a pause, at most every 28 seconds.
  const pieces = setInterval(() => onPiece(new Blob(["made up"], { type: "audio/wav" })), 2500);
  // Something like talking: words with short pauses.
  const timer = setInterval(() => onLevel((Math.sin((at += 1) / 9) > -0.5 ? 0.25 : 0.03) + Math.abs(Math.sin(at * 1.7) * Math.sin(at / 4)) * 0.6), 66);
  return {
    stop: async () => {
      clearInterval(timer);
      clearInterval(pieces);
      onPiece(new Blob(["made up"], { type: "audio/wav" }));
    },
    cancel: () => {
      clearInterval(timer);
      clearInterval(pieces);
    },
  };
}

/** Sounds that aren't there: only how long they are. @returns {Sounds} */
export function fakeSounds() {
  const seconds = new Map([["tx_long_1", 2467], ["tx_first_0", 7], ["tx_first_5", 11], ["tx_first_8", 4]]);
  return {
    add: async (id) => void seconds.set(id, (seconds.get(id) ?? 0) + 4),
    find: async (id) => (seconds.has(id) ? { seconds: seconds.get(id) ?? 0, open: async () => null } : null),
    mark: async () => undefined,
    piece: async () => null,
    drop: async (id) => void seconds.delete(id),
    // Nothing was cut off here.
    list: async () => [],
    heard: async () => undefined,
    saved: async () => undefined,
    leave: async () => undefined,
    free: async () => undefined,
    room: async () => null,
  };
}

const LONG = [
  "Okay, thinking out loud on the walk home about the workshop space, because I keep going around in circles when I try to write it down.",
  "So the first question is whether we even need a second room. Most evenings we are eight people, and eight people fit. It only gets tight on the Saturdays, and that is twice a month. Paying for a room all month to use it twice makes no sense, unless we rent it out on the other days, and then somebody has to look after that.",
  "What I actually want is storage. The tables could stay up if the boxes weren't everywhere. If the landlord lets us use the cellar, that solves most of it. I should ask Lena what they pay for theirs, and whether it is dry.",
  "The other thing is the light. Everybody who comes in the winter says the same, it is too dark at the back. Two lamps on a rail, warm ones, that is a weekend of work and not a new room.",
  "Then money. If we do the cellar and the lamps first, we can still take the room in the spring, and by then we know whether the Saturdays stay full. I like that more than deciding everything now.",
  "Oh, and the sign. Jonas offered to paint it, and I never answered. I need to answer him today, not next week.",
  "So, in short: ask about the cellar, buy the lamps, answer Jonas, and leave the second room until the spring. That feels right. I'll listen to this again tomorrow and see if it still does.",
].join("\n\n");

/** @returns {Api} */
export function fakeHub() {
  let heard = 0;
  const now = Date.now();
  const offset = -new Date(now).getTimezoneOffset();
  /** @type {Map<string, Entry>} */
  const entries = new Map(
    madeUp(now).map(({ id, kind, text, summary, made, device }) => [
      id,
      { id, rev: 1, kind, text, summary, made, offset, words: text.split(/\s+/).length, saved_by: null, device: DEVICES[device] ?? null, copy_of: null },
    ]),
  );
  const fromClaude = "Packing list for the lake\n\nTent, both sleeping bags, the small stove, a lighter, matches in case the lighter gets wet, rain jackets, the blue rope.";
  entries.set("tx_ai_1", { id: "tx_ai_1", rev: 1, kind: "note", text: fromClaude, summary: "", made: now - 95 * 60_000, offset, words: 26, saved_by: "Claude", device: null, copy_of: null });
  const otherVersion = "Garden: the beans need the net this weekend. The left bed gets no sun after four, so lettuce there.";
  entries.set("tx_copy_1", { id: "tx_copy_1", rev: 1, kind: "note", text: otherVersion, summary: "", made: now - 1609 * 60_000, offset, words: 19, saved_by: null, device: "Phone", copy_of: "tx_first_7" });

  entries.set("tx_long_1", { id: "tx_long_1", rev: 1, kind: "dictation", text: LONG, summary: "The workshop needs storage and light more than a second room. Ask about the cellar, buy two lamps, answer Jonas about the sign, and decide on the room in the spring.", made: now - 26.5 * 3_600_000, offset, words: LONG.split(/\s+/).length, saved_by: null, device: "Phone", copy_of: null });

  let signedIn = true;
  let keepDays = 0;
  let devices = DEVICES.map((name, at) => ({ id: `d${at}`, name, made: now - (90 - at * 30) * 86_400_000, used: /** @type {number | null} */ (now - at * 3 * 3_600_000) }));
  let assistants = [{ id: "a1", name: "Claude", may_add: true, made: now - 12 * 86_400_000 }];

  const oldest = () => (keepDays ? Date.now() - keepDays * 86_400_000 : 0);
  const kept = () => [...entries.values()].filter(({ kind, made }) => kind === "note" || made >= oldest());
  const counts = () => ({ notes: kept().filter(({ kind }) => kind === "note").length, dictations: kept().filter(({ kind }) => kind === "dictation").length });

  /** @param {Entry} entry @param {string[]} words */
  function toRow(entry, words) {
    let excerpt = null;
    if (words.length > 0) {
      const found = new RegExp(`(?<![\\p{L}\\p{N}])(${words.map((word) => word.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).join("|")})[\\p{L}\\p{N}]*`, "giu");
      const start = Math.max(0, entry.text.search(found) - 60);
      excerpt = `${start ? "\u2026" : ""}${entry.text.slice(start, start + 260)}`.replace(found, "\u0002$&\u0003");
    }
    return { ...entry, text: entry.text.slice(0, 300), summary: entry.summary !== "", cut: entry.text.length > 300, excerpt };
  }

  return async (method, path, body = {}) => {
    await new Promise((resolve) => setTimeout(resolve, 60));
    const sent = /** @type {any} */ (body);
    const url = new URL(path, "https://hub.example/");
    const [area = "", part = ""] = url.pathname.slice(1).split("/");
    const id = decodeURIComponent(part);
    const wanted = `${method} ${area}${id && "/:id"}`;
    const ok = (/** @type {any} */ data, status = 200) => ({ status, data });

    if (wanted === "POST sign-in") {
      signedIn = true;
      return ok({ signed_in: true });
    }
    if (!signedIn) return ok({ error: "sign_in" }, 401);
    switch (wanted) {
      case "GET start":
        return ok({
          token: "",
          counts: counts(),
          can_hear: true,
          sources: [...DEVICES.map((name, at) => ({ id: `d${at}`, name })), { id: "page", name: null }, { id: "assistant", name: null }],
        });
      case "POST hear":
        await new Promise((resolve) => setTimeout(resolve, 700));
        // Said into the search field.
        if (document.querySelector(".search-talk")) return ok({ text: "Workshop." });
        return ok({ text: HEARD[heard++ % HEARD.length] });
      case "POST sign-out":
        signedIn = false;
        return ok({ signed_out: true });
      case "GET entries": {
        const asked = (/** @type {string} */ name) => url.searchParams.get(name) ?? "";
        const split = (/** @type {string} */ text) => text.toLowerCase().split(/[^\p{L}\p{N}]+/u).filter(Boolean);
        const phrase = asked("exact") ? split(asked("words")).join(" ") : "";
        const words = phrase ? [asked("words").trim().toLowerCase()] : split(asked("words"));
        const day = (/** @type {Entry} */ one) => new Date(one.made + (one.offset ?? 0) * 60_000).toISOString().slice(0, 10);
        const placeOf = (/** @type {Entry} */ one) => (one.saved_by ? "assistant" : one.device ? `d${DEVICES.indexOf(one.device)}` : "page");
        const all = kept()
          .filter(({ kind }) => asked("kind") === "all" || kind === asked("kind"))
          .filter(({ text, summary }) => {
            const has = split(`${text} ${summary}`);
            if (phrase && !` ${has.join(" ")}`.includes(` ${phrase}`)) return false;
            return (phrase !== "" || words.every((word) => has.some((one) => one.startsWith(word)))) && !split(asked("without")).some((word) => has.includes(word));
          })
          .filter((one) => (!asked("from") || day(one) >= asked("from")) && (!asked("to") || day(one) <= asked("to")))
          .filter((one) => !asked("source") || placeOf(one) === asked("source"))
          .filter((one) => !asked("length") || (asked("length") === "short" ? one.words < 50 : one.words >= 200))
          .sort((a, b) => (asked("order") === "oldest" ? a.made - b.made : b.made - a.made));
        const start = Number(url.searchParams.get("after") ?? 0);
        return ok({ entries: all.slice(start, start + 30).map((entry) => toRow(entry, words)), next: all.length > start + 30 ? String(start + 30) : null });
      }
      case "GET entries/:id": {
        const entry = entries.get(id);
        return entry ? ok(entry) : ok({ error: "not_found" }, 404);
      }
      case "PUT entries/:id": {
        const has = entries.get(id);
        const text = sent.text.trim();
        const entry = {
          ...(has ?? { id, summary: "", made: Date.now(), offset: sent.offset, saved_by: null, device: null, copy_of: null }),
          rev: (has?.rev ?? 0) + 1,
          kind: sent.kind,
          text,
          words: text.split(/\s+/).length,
        };
        entries.set(id, entry);
        return ok({ entry, copy: null });
      }
      case "DELETE entries/:id":
        entries.delete(id);
        return ok({ deleted: true });
      case "GET settings":
        return ok({ keep_days: keepDays, devices, assistants, counts: counts(), address: "https://scribe-hub.example.workers.dev", connector: "https://scribe-hub.example.workers.dev/mcp" });
      case "PUT keep": {
        const older = [...entries.values()].filter(({ kind, made }) => kind === "dictation" && sent.days > 0 && made < Date.now() - sent.days * 86_400_000);
        if (older.length > 0 && !sent.sure) return ok({ keep_days: null, would_erase: older.length });
        keepDays = sent.days;
        for (const entry of older) entries.delete(entry.id);
        return ok({ keep_days: keepDays, would_erase: 0 });
      }
      case "POST devices": {
        if (!sent.name.trim()) return ok({ error: "name" }, 400);
        const device = { id: `d${Date.now()}`, name: sent.name.trim(), made: Date.now(), used: null };
        devices = [...devices, device];
        return ok({ device, key: `scribe_hub_${"made-up-key-".repeat(4).slice(0, 43)}` }, 201);
      }
      case "PUT devices/:id":
        if (!sent.name.trim()) return ok({ error: "name" }, 400);
        devices = devices.map((device) => (device.id === id ? { ...device, name: sent.name.trim() } : device));
        return ok({ name: sent.name.trim() });
      case "DELETE devices/:id":
        devices = devices.filter((device) => device.id !== id);
        return ok({ removed: true });
      case "DELETE assistants/:id":
        assistants = assistants.filter((one) => one.id !== id);
        return ok({ removed: true });
      default:
        return ok({ error: "not_found" }, 404);
    }
  };
}
