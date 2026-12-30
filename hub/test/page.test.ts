/** What the page asks for, and who gets it. The page itself is checked by `check-page.mjs`, in a browser. */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MOST_DEVICES } from "../src/access";
import { apply } from "../src/store";
import { Browser, call, DAY, db, emptyHub, note, ORIGIN, OTHER_PASSWORD, PASSWORD, playInternet, run, signedIn } from "./helpers";

let page: Browser;

beforeEach(async () => {
  await emptyHub();
  page = await new Browser().signIn();
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const put = (id: string, text: string, base = 0, kind = "note") => page.ask("PUT", `entries/${id}`, { base, kind, text, offset: -480 });

describe("signing in", () => {
  it("gives a cookie that scripts and other websites can't use", async () => {
    const response = await new Browser().ask("POST", "sign-in", { password: ` ${PASSWORD}\n` });
    const cookie = response.headers.get("set-cookie")!;
    expect(cookie).toMatch(/^__Host-scribe-hub=[A-Za-z0-9_-]{43}; Path=\/; Max-Age=\d+; Secure; HttpOnly; SameSite=Lax$/);
    expect(await response.text()).not.toContain(cookie.slice(18, 40));
    const stored = JSON.stringify((await db.prepare("SELECT * FROM sessions").all()).results);
    expect(stored).not.toContain(cookie.slice(18, 40));
  });

  it("refuses a wrong password, in words", async () => {
    const response = await new Browser().ask("POST", "sign-in", { password: OTHER_PASSWORD });
    expect(response.status).toBe(401);
    expect(await response.json()).toEqual({ error: "wrong_password", words: "That isn't the hub's password." });
    expect((await new Browser().ask("POST", "sign-in", { password: 7 })).status).toBe(401);
  });

  it("opens nothing without it", async () => {
    const stranger = new Browser();
    for (const [method, path] of [
      ["GET", "start"],
      ["GET", "entries?kind=note"],
      ["GET", "entries/tx_1"],
      ["PUT", "entries/tx_1"],
      ["DELETE", "entries/tx_1"],
      ["GET", "settings"],
      ["PUT", "keep"],
      ["POST", "devices"],
      ["DELETE", "devices/x"],
      ["DELETE", "assistants/x"],
      ["POST", "sign-out"],
      ["GET", "nothing"],
    ] as const) {
      const response = await stranger.ask(method, path);
      expect(response.status, `${method} ${path}`).toBe(401);
      expect(await response.json()).toEqual({ error: "sign_in" });
    }
  });

  it("ends when the password changes, after a long time, and when the user says so", async () => {
    const changed = new Browser(run({ HUB_PASSWORD: OTHER_PASSWORD }));
    changed.cookie = page.cookie;
    expect((await changed.ask("GET", "start")).status).toBe(401);

    const other = await new Browser().signIn();
    expect((await page.ask("POST", "sign-out")).headers.get("set-cookie")).toContain("Max-Age=0");
    expect((await page.ask("GET", "start")).status).toBe(401);
    expect((await other.ask("GET", "start")).status).toBe(200);

    const third = await new Browser().signIn();
    const kept = third.cookie;
    await other.ask("POST", "sign-out", { everywhere: true });
    third.cookie = kept;
    expect((await third.ask("GET", "start")).status).toBe(401);

    const late = await new Browser().signIn();
    vi.useFakeTimers({ toFake: ["Date"], now: Date.now() + 89 * DAY });
    expect((await late.ask("GET", "start")).status).toBe(200);
    vi.setSystemTime(Date.now() + 91 * DAY);
    expect((await late.ask("GET", "start")).status).toBe(401);
  });

  it("asks again after a year, however often it was used", async () => {
    vi.useFakeTimers({ toFake: ["Date"], now: Date.now() });
    for (let i = 0; i < 6; i += 1) {
      vi.setSystemTime(Date.now() + 60 * DAY);
      expect((await page.ask("GET", "start")).status).toBe(200);
    }
    vi.setSystemTime(Date.now() + 10 * DAY);
    expect((await page.ask("GET", "start")).status).toBe(401);
  });
});

describe("another website", () => {
  it("can't change anything, even with the cookie", async () => {
    await put("tx_1", "Mine.");
    const body = { base: 1, kind: "note", text: "Theirs.", offset: 0 };
    expect((await page.ask("PUT", "entries/tx_1", body, { origin: "https://evil.example" })).status).toBe(403);
    expect((await page.ask("PUT", "entries/tx_1", body, { origin: "null" })).status).toBe(403);
    expect((await page.ask("DELETE", "entries/tx_1", {}, { "x-hub-token": "" })).status).toBe(403);
    expect((await page.ask("DELETE", "entries/tx_1", {}, { "x-hub-token": "x".repeat(43) })).status).toBe(403);
    expect((await page.ask("PUT", "entries/tx_1", body, { "content-type": "text/plain" })).status).toBe(415);
    expect((await new Browser().ask("POST", "sign-in", { password: PASSWORD }, { origin: "https://evil.example" })).status).toBe(403);
    // Another browser's token is worth nothing here.
    const other = await new Browser().signIn();
    expect((await page.ask("DELETE", "entries/tx_1", {}, { "x-hub-token": other.token })).status).toBe(403);
    expect((await page.json("GET", "entries/tx_1")).text).toBe("Mine.");
  });

  it("can't read or frame an answer, and no cache keeps one", async () => {
    const { headers } = await page.ask("GET", "start");
    expect(headers.get("access-control-allow-origin")).toBeNull();
    expect(headers.get("cache-control")).toBe("no-store");
    expect(headers.get("content-security-policy")).toBe("default-src 'none'; frame-ancestors 'none'");
    expect(headers.get("x-content-type-options")).toBe("nosniff");
    expect(headers.get("content-type")).toContain("application/json");
  });
});

describe("entries", () => {
  it("are listed newest first, in pages, each kind by itself", async () => {
    await apply(db, Array.from({ length: 45 }, (_, i) => note(`tx_${i}`, `Note ${i} ${"long ".repeat(100)}`, { made: Date.now() - i * 1000 })), "page", Date.now());
    await apply(db, [note("tx_said", "Said.", { kind: "dictation" })], "page", Date.now());
    const first = await page.json("GET", "entries?kind=note");
    expect(first.entries).toHaveLength(30);
    expect(first.entries[0]).toMatchObject({ id: "tx_0", rev: 1, kind: "note", cut: true, excerpt: null, summary: false, words: 102 });
    expect(first.entries[0].text).toHaveLength(300);
    const second = await page.json("GET", `entries?kind=note&after=${encodeURIComponent(first.next)}`);
    expect(second.entries).toHaveLength(15);
    expect(second.next).toBeNull();
    expect((await page.json("GET", "entries?kind=dictation")).entries.map(({ id }: { id: string }) => id)).toEqual(["tx_said"]);
    expect((await page.json("GET", "start")).counts).toEqual({ notes: 45, dictations: 1 });
    for (const bad of ["entries", "entries?kind=all", "entries?kind=note&after=x", "entries?kind=note&after=1.%20"]) {
      expect((await page.ask("GET", bad)).status, bad).toBe(400);
    }
  });

  it("are found by words", async () => {
    await put("tx_1", "Buy oat milk.");
    await put("tx_2", "Call the plumber.");
    const { entries } = await page.json("GET", "entries?kind=note&words=milk%20buy");
    expect(entries).toHaveLength(1);
    expect(entries[0].excerpt).toBe("\u0002Buy\u0003 oat \u0002milk\u0003.");
  });

  it("can be written, changed and deleted", async () => {
    const made = await (await put("tx_1", "First.\r\n")).json();
    expect(made).toMatchObject({ copy: null, entry: { id: "tx_1", rev: 1, text: "First.", offset: -480, kind: "note" } });
    expect(await (await put("tx_1", "Second.", 1)).json()).toMatchObject({ copy: null, entry: { rev: 2, text: "Second." } });
    expect((await page.ask("DELETE", "entries/tx_1")).status).toBe(200);
    expect((await page.ask("GET", "entries/tx_1")).status).toBe(404);
    expect((await put("tx_1", "Third.", 2)).status).toBe(410);
    // A second press on Delete is no error.
    expect((await page.ask("DELETE", "entries/tx_1")).status).toBe(200);
  });

  it("make one note when they are sent twice", async () => {
    await put("tx_1", "Once.");
    expect(await (await put("tx_1", "Once.")).json()).toMatchObject({ copy: null, entry: { rev: 1 } });
    expect((await page.json("GET", "start")).counts.notes).toBe(1);
  });

  it("keep both versions when a device changed the note meanwhile", async () => {
    await put("tx_1", "Start.");
    await apply(db, [note("tx_1", "From the PC.", { base: 1 })], "page", Date.now());
    const { entry, copy } = (await (await put("tx_1", "From the phone.", 1)).json()) as any;
    expect(entry.text).toBe("From the PC.");
    expect(copy).toMatchObject({ text: "From the phone.", copy_of: "tx_1" });
  });

  it("keep their summary, day and origin when the page changes the words", async () => {
    const made = Date.now() - 5 * DAY;
    await apply(db, [note("tx_1", "Said.", { kind: "dictation", summary: "Short.", made, offset: 60 })], "page", Date.now());
    const { entry } = (await (await put("tx_1", "Said.", 1, "note")).json()) as any;
    expect(entry).toMatchObject({ kind: "note", summary: "Short.", made, offset: 60, rev: 2 });
  });

  it("must be something, and not too much", async () => {
    expect((await put("tx_1", "  \n")).status).toBe(400);
    expect((await put("tx_1", "x".repeat(500_001))).status).toBe(413);
    expect((await put("tx_1", "x", -1)).status).toBe(400);
    expect((await put("tx_1", "x", 0, "song")).status).toBe(400);
    expect((await put("a%20b", "x")).status).toBe(400);
    expect((await page.json("GET", "start")).counts.notes).toBe(0);
  });

  it("come back to the letter, whatever is in them", async () => {
    const nasty = `<script>alert(1)</script> "quotes" 'and' & </textarea> \u202e ${"${x}"} {{y}} %00 \\u0000`;
    await put("tx_1", nasty);
    const response = await page.ask("GET", "entries/tx_1");
    expect(response.headers.get("content-type")).toContain("application/json");
    expect(((await response.json()) as { text: string }).text).toBe(nasty);
  });
});

describe("settings", () => {
  it("ask before transcriptions are erased, and do as told", async () => {
    await apply(db, [note("tx_old", "Old.", { kind: "dictation", made: Date.now() - 20 * DAY }), note("tx_note", "Old too.", { made: Date.now() - 20 * DAY })], "page", Date.now());
    expect(await page.json("PUT", "keep", { days: 30 })).toEqual({ keep_days: 30, would_erase: 0 });
    expect(await page.json("PUT", "keep", { days: 7 })).toEqual({ keep_days: null, would_erase: 1 });
    expect((await page.json("GET", "settings")).keep_days).toBe(30);
    expect(await page.json("PUT", "keep", { days: 7, sure: true })).toEqual({ keep_days: 7, would_erase: 0 });
    expect((await db.prepare("SELECT id FROM entries").all()).results).toEqual([{ id: "tx_note" }]);
    for (const days of [1, -7, "7", null]) expect((await page.ask("PUT", "keep", { days })).status).toBe(400);
  });

  it("name, rename and take away devices, and show a key only once", async () => {
    const { device, key } = await page.json("POST", "devices", { name: "  Office\nPC  " });
    expect(device.name).toBe("Office PC");
    expect(key).toMatch(/^scribe_hub_[A-Za-z0-9_-]{43}$/);
    expect((await page.ask("PUT", `devices/${device.id}`, { name: "Desk" })).status).toBe(200);
    const settings = await page.json("GET", "settings");
    expect(settings.devices).toEqual([{ id: device.id, name: "Desk", made: device.made, used: null }]);
    expect(JSON.stringify(settings)).not.toContain(key.slice(11));
    expect((await page.ask("DELETE", `devices/${device.id}`)).status).toBe(200);
    expect((await page.ask("DELETE", `devices/${device.id}`)).status).toBe(404);
    expect((await page.ask("PUT", `devices/${device.id}`, { name: "Again" })).status).toBe(404);
    for (const name of ["", "  ", 7, null]) expect((await page.ask("POST", "devices", { name })).status).toBe(400);
  });

  it("allow only so many devices", async () => {
    for (let i = 0; i < MOST_DEVICES; i += 1) expect((await page.ask("POST", "devices", { name: `PC ${i}` })).status).toBe(201);
    expect((await page.ask("POST", "devices", { name: "One more" })).status).toBe(409);
  });

  it("show the assistants, and disconnect one at once", async () => {
    playInternet();
    const { access_token } = await signedIn(page.app);
    const { assistants, connector } = await page.json("GET", "settings");
    expect(connector).toBe(`${ORIGIN}/mcp`);
    expect(assistants).toEqual([{ id: expect.any(String), name: "Claude", may_add: true, made: expect.any(Number) }]);
    expect(Math.abs(assistants[0].made - Date.now())).toBeLessThan(60_000);
    expect((await call(page.app, access_token, "list_recent")).isError).toBe(false);
    await page.ask("DELETE", `assistants/${assistants[0].id}`);
    expect((await page.json("GET", "settings")).assistants).toEqual([]);
    expect((await page.app("/mcp", { method: "POST", body: "{}", headers: { authorization: `Bearer ${access_token}`, "content-type": "application/json" } })).status).toBe(401);
  });
});

it("has nothing at addresses that nobody made", async () => {
  for (const path of ["nothing", "entries/a/b", "", "devices/x/y"]) expect((await page.ask("GET", path)).status, path).toBe(404);
});
