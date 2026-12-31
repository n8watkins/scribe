import { beforeEach, describe, expect, it } from "vitest";
import { FEED, news, setKeepDays } from "../src/store";
import { Browser, DAY, db, Device, emptyHub, NOW, run } from "./helpers";

let pc: Device;
let phone: Device;

beforeEach(async () => {
  await emptyHub();
  pc = await Device.add("Office PC");
  phone = await Device.add("Phone");
});

const both = async () => {
  for (const device of [pc, phone, pc, phone]) await device.sync();
};
const versions = async () => (await db.prepare("SELECT id, rev, seq FROM entries ORDER BY id").all()).results;
const wire = (id: string, more: object = {}) => ({ id, base: 0, kind: "note", text: "x", made: "2026-12-28T17:00:00Z", ...more });

describe("two devices", () => {
  it("get each other's notes, changes and deletions", async () => {
    pc.write("tx_1", "Buy oat milk.");
    phone.write("tx_2", "Call the plumber.");
    await both();
    expect(pc.texts()).toEqual({ tx_1: "Buy oat milk.", tx_2: "Call the plumber." });
    expect(phone.texts()).toEqual(pc.texts());

    phone.write("tx_1", "Buy oat milk and bread.");
    await both();
    expect(pc.texts().tx_1).toBe("Buy oat milk and bread.");
    pc.remove("tx_1");
    await both();
    expect(phone.texts()).toEqual({ tx_2: "Call the plumber." });
  });

  it("pass everything on that the hub knows of an entry", async () => {
    const sent = wire("tx_1", {
      kind: "dictation",
      text: "Hello",
      summary: "A greeting",
      made: "2026-12-28T17:02:10.123456789+00:00",
      offset: -480,
      started: "2026-12-28T17:02:01Z",
      stopped: "2026-12-28T17:02:09.500Z",
      from: "spoken",
    });
    await pc.post({ after: null, send: [sent] });
    const { changes } = (await (await phone.post({})).json()) as { changes: unknown[] };
    expect(changes).toEqual([
      {
        id: "tx_1",
        rev: 1,
        kind: "dictation",
        text: "Hello",
        summary: "A greeting",
        made: "2026-12-28T17:02:10.123Z",
        offset: -480,
        started: "2026-12-28T17:02:01.000Z",
        stopped: "2026-12-28T17:02:09.500Z",
        from: "spoken",
      },
    ]);
  });

  it("keep both versions when they change the same note, and settle on the same result", async () => {
    pc.write("tx_1", "Dinner at six.");
    await both();
    pc.write("tx_1", "Dinner at seven.");
    phone.write("tx_1", "Dinner at eight.");
    await both();
    expect(pc.texts()).toEqual(phone.texts());
    expect(pc.texts().tx_1).toBe("Dinner at seven.");
    const [copy] = Object.keys(pc.texts()).filter((id) => id !== "tx_1");
    expect(copy).toMatch(/^tx_copy_[0-9a-f]{32}$/);
    expect(pc.texts()[copy!]).toBe("Dinner at eight.");
    expect((await db.prepare("SELECT copy_of FROM entries WHERE id = ?").bind(copy).first())!.copy_of).toBe("tx_1");
  });

  it("make the same change without a second version", async () => {
    pc.write("tx_1", "Dinner at six.");
    await both();
    pc.write("tx_1", "Dinner at seven.");
    phone.write("tx_1", "Dinner at seven.");
    await both();
    expect(pc.texts()).toEqual({ tx_1: "Dinner at seven." });
    expect(phone.texts()).toEqual(pc.texts());
  });

  it("lose neither a summary nor a note when only that changed", async () => {
    pc.write("tx_1", "A long talk.", { kind: "dictation" });
    await both();
    pc.write("tx_1", "A long talk.", { summary: "About the roof." });
    phone.write("tx_1", "A long talk.", { kind: "note" });
    await both();
    for (const device of [pc, phone]) {
      expect([...device.entries]).toEqual([["tx_1", expect.objectContaining({ kind: "note", summary: "About the roof.", text: "A long talk." })]]);
    }
  });

  it("delete for good: a change made elsewhere doesn't bring the words back", async () => {
    pc.write("tx_1", "A secret.");
    await both();
    phone.write("tx_1", "A longer secret.");
    pc.remove("tx_1");
    await both();
    expect(phone.texts()).toEqual({});
    phone.write("tx_1", "Again.");
    await both();
    expect(phone.texts()).toEqual({});
    expect(await versions()).toEqual([]);
  });

  it("remember a deletion of something the hub never had", async () => {
    pc.remove("tx_never");
    await pc.sync();
    phone.write("tx_never", "Late.");
    await phone.sync();
    expect(phone.texts()).toEqual({});
  });
});

describe("repeating", () => {
  it("changes nothing, however often", async () => {
    pc.write("tx_1", "One.");
    pc.write("tx_2", "Two.");
    pc.remove("tx_3");
    const request = pc.next();
    const first = (await (await pc.post(request)).json()) as { results: unknown; after: string };
    const before = [await versions(), first.after];
    for (let i = 0; i < 3; i += 1) {
      const answer = (await (await pc.post(request)).json()) as { results: unknown; after: string };
      expect(answer.results).toEqual(first.results);
      expect([await versions(), answer.after]).toEqual(before);
    }
  });

  it("makes one other version, not two", async () => {
    pc.write("tx_1", "Start.");
    await both();
    pc.write("tx_1", "From the PC.");
    await pc.sync();
    phone.write("tx_1", "From the phone.");
    const request = phone.next();
    await phone.post(request);
    await phone.post(request);
    await both();
    expect(Object.values(pc.texts()).sort()).toEqual(["From the PC.", "From the phone."]);
  });

  it("knows a change whose answer got lost, though others went on from it", async () => {
    pc.write("tx_1", "Start.");
    await both();
    pc.write("tx_1", "Better.");
    // The hub has it, the PC crashes before it hears so.
    await pc.post(pc.next());
    await phone.sync();
    phone.write("tx_1", "Better still.");
    await phone.sync();
    await both();
    expect(pc.texts()).toEqual({ tx_1: "Better still." });
    expect(phone.texts()).toEqual(pc.texts());
  });

  it("doesn't bring an other version back that was deleted", async () => {
    pc.write("tx_1", "Start.");
    await both();
    pc.write("tx_1", "From the PC.");
    await pc.sync();
    phone.write("tx_1", "From the phone.");
    const request = phone.next();
    await both();
    pc.remove(Object.keys(pc.texts()).find((id) => id.startsWith("tx_copy_"))!);
    await pc.sync();
    const answer = (await (await phone.post(request)).json()) as { results: { copy: unknown }[] };
    expect(answer.results[0]!.copy).toBeNull();
    await both();
    expect(phone.texts()).toEqual({ tx_1: "From the PC." });
  });
});

describe("a device that was away", () => {
  it("catches up after a year, deletions included", async () => {
    for (let i = 0; i < 60; i += 1) pc.write(`tx_${i}`, `Old ${i}`, { made: NOW - 400 * DAY + i });
    await both();
    phone.write("tx_5", "Changed on the way.");
    phone.write("tx_own", "Made on the way.");

    for (let i = 0; i < 30; i += 2) pc.remove(`tx_${i}`);
    for (let i = 60; i < 700; i += 1) pc.write(`tx_${i}`, `Newer ${i}`);
    await pc.sync();

    await phone.sync();
    await pc.sync();
    expect(phone.texts()).toEqual(pc.texts());
    expect(Object.keys(pc.texts())).toHaveLength(60 - 15 + 640 + 1);
    expect(pc.texts().tx_5).toBe("Changed on the way.");
    expect(pc.texts().tx_own).toBe("Made on the way.");
    expect(pc.texts().tx_4).toBeUndefined();
  });

  it("isn't told of a deletion by the hub's age limit", async () => {
    pc.write("tx_1", "A transcription.", { kind: "dictation", made: Date.now() - 20 * DAY });
    await both();
    await setKeepDays(db, 7);
    await both();
    expect(phone.texts()).toEqual({ tx_1: "A transcription." });
    pc.write("tx_1", "A corrected transcription.");
    await pc.sync();
    expect(pc.texts()).toEqual({ tx_1: "A corrected transcription." });
    expect(pc.next().send).toEqual([]);
  });

  it("starts over when the database is another one, and nothing is lost by it", async () => {
    pc.write("tx_1", "On the PC.");
    phone.write("tx_2", "On the phone.");
    await both();
    await emptyHub();
    // The keys are new with it; what the devices hold is not.
    const move = async (old: Device, name: string) => Object.assign(await Device.add(name), { entries: old.entries, after: old.after });
    [pc, phone] = [await move(pc, "Office PC"), await move(phone, "Phone")];
    pc.write("tx_1", "On the PC, changed.");
    await both();
    expect(pc.texts()).toEqual({ tx_1: "On the PC, changed.", tx_2: "On the phone." });
    expect(phone.texts()).toEqual(pc.texts());
  });

  it("starts over when the database went back in time", async () => {
    pc.write("tx_1", "Kept.");
    await pc.sync();
    const { seq } = (await db.prepare("SELECT seq FROM state").first<{ seq: number }>())!;
    pc.write("tx_2", "Lost by going back.");
    await both();
    await db.batch([db.prepare("DELETE FROM entries WHERE id = 'tx_2'"), db.prepare("UPDATE state SET seq = ?").bind(seq)]);
    await both();
    expect((await versions()).map(({ id }) => id)).toEqual(["tx_1", "tx_2"]);
    expect(phone.texts()).toEqual(pc.texts());
  });
});

describe("batches", () => {
  it("bring a long history over in parts, and survive a stop at any point", async () => {
    for (let i = 0; i < 230; i += 1) pc.write(`tx_${i}`, `Entry ${i}`);
    let requests = 0;
    while (pc.next().send.length > 0) {
      const response = await pc.post(pc.next());
      requests += 1;
      // Every other answer gets lost.
      if (requests % 2 === 0) pc.take(await response.json());
      expect(requests).toBeLessThan(20);
    }
    await phone.sync();
    expect(phone.texts()).toEqual(pc.texts());
    expect(phone.entries.size).toBe(230);
  });

  it("that arrive cut off are not stored at all", async () => {
    const body = JSON.stringify({ after: null, send: [wire("tx_1"), wire("tx_2")] });
    expect((await pc.post(body.slice(0, -20))).status).toBe(400);
    expect(await versions()).toEqual([]);
  });

  it("aren't held up by one bad entry", async () => {
    const send = [
      wire("tx_1", { text: "Good." }),
      wire("tx_2", { text: "  \n " }),
      wire("tx_3", { text: "x".repeat(500_001) }),
      wire("tx_4", { text: "é".repeat(250_001) }),
      wire("tx_5", { computer: "MY-PC" }),
      wire("tx_6", { made: "yesterday" }),
      wire("tx_7", { kind: "song" }),
      wire("../x"),
      null,
      { id: "tx_8", removed: "yes" },
      wire("tx_9", { text: "Also good." }),
    ];
    const { results } = (await (await pc.post({ send })).json()) as { results: { id: string | null; result: string; why?: string }[] };
    expect(results.map(({ id, result, why }) => [id, why ?? result])).toEqual([
      ["tx_1", "saved"],
      ["tx_2", "empty"],
      ["tx_3", "too_long"],
      ["tx_4", "too_long"],
      ["tx_5", "not_valid"],
      ["tx_6", "not_valid"],
      ["tx_7", "not_valid"],
      [null, "not_valid"],
      [null, "not_valid"],
      ["tx_8", "not_valid"],
      ["tx_9", "saved"],
    ]);
    expect((await versions()).map(({ id }) => id)).toEqual(["tx_1", "tx_9"]);
  });

  it("can't empty or delete an entry by leaving something out", async () => {
    pc.write("tx_1", "Still here.");
    await pc.sync();
    for (const send of [[], [{ id: "tx_1" }], [{ id: "tx_1", removed: false }], [wire("tx_1", { base: 1, text: "" })]]) {
      expect((await pc.post({ after: pc.after, send })).status).toBe(200);
    }
    await phone.sync();
    expect(phone.texts()).toEqual({ tx_1: "Still here." });
  });

  it("are refused whole when they are too big or name an entry twice", async () => {
    expect((await pc.post({ send: Array.from({ length: 51 }, (_, i) => wire(`tx_${i}`)) })).status).toBe(413);
    expect((await pc.post({ send: [wire("tx_1"), wire("tx_1")] })).status).toBe(400);
    expect((await pc.post({ send: "tx_1" })).status).toBe(400);
    expect((await pc.post({ after: 7 })).status).toBe(400);
    expect((await pc.post("[]")).status).toBe(400);
    expect((await pc.post(JSON.stringify({ send: [], fill: "x".repeat(2 * 1024 * 1024) }))).status).toBe(413);
    expect((await pc.post({}, { "content-type": "text/plain" })).status).toBe(415);
    expect(await versions()).toEqual([]);
  });

  it("tidy words the same way everywhere", async () => {
    pc.write("tx_1", "  One\r\ntwo\u0000\u0002 \ud800three\t.\n\n");
    await both();
    expect(phone.texts()).toEqual({ tx_1: "One\ntwo \ufffdthree\t." });
  });
});

describe("the cursor", () => {
  it("doesn't send a device its own changes, only everybody else's", async () => {
    phone.write("tx_2", "From the phone.");
    await phone.sync();
    pc.write("tx_1", "From the PC.");
    const answer = (await (await pc.post(pc.next())).json()) as { changes: { id: string }[]; after: string };
    expect(answer.changes.map(({ id }) => id)).toEqual(["tx_2"]);
    expect(((await (await pc.post({ after: answer.after })).json()) as { changes: unknown[] }).changes).toEqual([]);
  });

  it("passes nothing by, wherever the answers are cut", async () => {
    for (let i = 0; i < 40; i += 1) pc.write(`tx_${i}`, `Entry ${i}`);
    for (let i = 0; i < 12; i += 1) pc.remove(`tx_gone_${i}`);
    await pc.sync();
    for (const limit of [
      { entries: 3, characters: 1e6 },
      { entries: 200, characters: 20 },
      { entries: 7, characters: 60 },
    ]) {
      const seen: string[] = [];
      let after: string | null = null;
      for (let more = true; more; ) {
        const part: Awaited<ReturnType<typeof news>> = await news(db, after, null, limit);
        seen.push(...part.changes.map(({ id }) => id));
        ({ after, more } = part);
        expect(seen.length).toBeLessThan(200);
      }
      expect(seen).toHaveLength(52);
      expect(new Set(seen).size).toBe(52);
    }
  });

  it("starts over for one it doesn't know, and only then", async () => {
    pc.write("tx_1", "One.");
    await pc.sync();
    const startOver = async (after: unknown) => ((await (await pc.post({ after })).json()) as { start_over: boolean }).start_over;
    expect(await startOver(null)).toBe(false);
    expect(await startOver(pc.after)).toBe(false);
    expect(await startOver("nonsense")).toBe(true);
    expect(await startOver(`${"0".repeat(32)}.1`)).toBe(true);
    expect(await startOver(pc.after!.replace(/\d+$/, "999"))).toBe(true);
  });

  it("sends a few long notes at a time", async () => {
    for (let i = 0; i < 6; i += 1) pc.write(`tx_${i}`, `${i} `.repeat(75_000));
    await pc.sync();
    const answer = (await (await phone.post({})).json()) as { changes: unknown[]; more: boolean };
    expect(answer.changes).toHaveLength(Math.ceil(FEED.characters / 149_999));
    expect(answer.more).toBe(true);
    await phone.sync();
    expect(phone.entries.size).toBe(6);
  });
});

it("holds when many devices write the same entries at the same moment", async () => {
  const devices = [pc, phone];
  for (const name of ["A", "B", "C"]) devices.push(await Device.add(name));
  for (const [at, device] of devices.entries()) {
    device.write("tx_same", `Version of ${at}`);
    device.write(`tx_own_${at}`, `Own of ${at}`);
  }
  await Promise.all(devices.map((device) => device.sync()));
  for (let i = 0; i < 2; i += 1) for (const device of devices) await device.sync();
  const all = devices.map((device) => device.texts());
  for (const texts of all) expect(texts).toEqual(all[0]);
  expect(
    Object.values(all[0]!)
      .filter((text) => text.startsWith("Version of"))
      .sort(),
  ).toEqual(devices.map((_, at) => `Version of ${at}`));
  expect(Object.keys(all[0]!)).toHaveLength(10);
});

describe("a key", () => {
  it("is needed, and only a whole one works", async () => {
    const send = async (authorization?: string) =>
      (
        await run()("/sync/v1", {
          method: "POST",
          body: "{}",
          headers: { "content-type": "application/json", ...(authorization && { authorization }) },
        })
      ).status;
    expect(await send()).toBe(401);
    expect(await send("Bearer x")).toBe(401);
    expect(await send(`Bearer ${pc.key.slice(0, 20)}${pc.key[20] === "A" ? "B" : "A"}${pc.key.slice(21)}`)).toBe(401);
    expect(await send(pc.key)).toBe(401);
    expect(await send(`Bearer ${pc.key}`)).toBe(200);
    expect((await run()("/sync/v1", { headers: { authorization: `Bearer ${pc.key}` } })).status).toBe(405);
  });

  it("stops at once when it is taken away, and the entries stay", async () => {
    pc.write("tx_1", "One.");
    await pc.sync();
    const browser = await new Browser().signIn();
    const { devices } = await browser.json("GET", "settings");
    expect(devices.map(({ name }: { name: string }) => name)).toEqual(["Office PC", "Phone"]);
    await browser.ask("DELETE", `devices/${devices[0].id}`);
    expect((await pc.post({})).status).toBe(401);
    expect((await phone.post({})).status).toBe(200);
    // Its name stays with what it made.
    expect((await browser.json("GET", "entries/tx_1")).device).toBe("Office PC");
  });

  it("isn't in the database", async () => {
    const tables = [await db.prepare("SELECT * FROM devices").all(), await db.prepare("SELECT * FROM sessions").all()];
    const all = JSON.stringify(tables.map(({ results }) => results));
    for (const device of [pc, phone]) expect(all).not.toContain(device.key.slice(11, 30));
    expect(all).toContain("Office PC");
  });

  it("opens the sync, and nothing else", async () => {
    const headers = { authorization: `Bearer ${pc.key}` };
    expect((await run()("/api/settings", { headers })).status).toBe(401);
    expect((await run()("/mcp", { method: "POST", body: "{}", headers })).status).toBe(401);
  });
});
