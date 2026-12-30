// @ts-check
/** Answers like the hub, from memory: for looking at the page without a server. Any password signs in. */
import { DEVICES, madeUp } from "./made-up.js";

/** @returns {Api} */
export function fakeHub() {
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
        return ok({ token: "", counts: counts() });
      case "POST sign-out":
        signedIn = false;
        return ok({ signed_out: true });
      case "GET entries": {
        const words = (url.searchParams.get("words") ?? "").toLowerCase().split(/\s+/).filter(Boolean);
        const all = kept()
          .filter(({ kind }) => kind === url.searchParams.get("kind"))
          .filter(({ text, summary }) => words.every((word) => ` ${text} ${summary}`.toLowerCase().split(/[^\p{L}\p{N}]+/u).some((one) => one.startsWith(word))))
          .sort((a, b) => b.made - a.made);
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
