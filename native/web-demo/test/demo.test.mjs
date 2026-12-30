// The web demo in headless Chromium, as a visitor uses it: the window on
// Home, the scripted dictation (the pill shows, the live words grow, the
// transcript lands in History), every scene, the themes, real clicks on the
// sidebar and the title bar's Start, and at phone width no sideways scroll.
// Also checks that the demo is built on the native shell's own Slint.
//
// Run after ./build-web-demo.sh: `npm test` (DEMO_PORT picks the port, 3790
// by default; DEMO_PICTURES names a folder for pictures of each step;
// DEMO_POSTERS a folder for the pack's two posters).
import { after, before, describe, test } from "node:test";
import assert from "node:assert/strict";
import { mkdirSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright";
import { serve } from "./serve.mjs";

const DEMO = fileURLToPath(new URL("..", import.meta.url));
const NATIVE = fileURLToPath(new URL("../..", import.meta.url));
const PORT = Number(process.env.DEMO_PORT ?? 3790);
const PICTURES = process.env.DEMO_PICTURES;
const POSTERS = process.env.DEMO_POSTERS;
const MODULE = "./pkg/scribe_web_demo.js";

/** Every `name` in a Cargo.lock, with its versions. */
function lockVersions(path) {
  const versions = new Map();
  const text = readFileSync(path, "utf8");
  for (const m of text.matchAll(/\[\[package\]\]\nname = "([^"]+)"\nversion = "([^"]+)"/g)) {
    if (!versions.has(m[1])) versions.set(m[1], new Set());
    versions.get(m[1]).add(m[2]);
  }
  return versions;
}

describe("the demo's crates", () => {
  test("Slint is the version the native shell's lockfile pins", () => {
    const app = lockVersions(`${NATIVE}Cargo.lock`).get("slint");
    assert.equal(app?.size, 1, "native/Cargo.lock has one Slint");
    const [version] = app;
    const toml = readFileSync(`${DEMO}Cargo.toml`, "utf8");
    const m = toml.match(/^slint = \{ version = "=([^"]+)"/m);
    assert.ok(m, "the demo pins slint with =");
    assert.equal(m[1], version);
    assert.equal(toml.match(/^slint-build = "=([^"]+)"/m)?.[1], version, "slint-build is pinned to the same version");
  });

  test("every crate the demo shares with the native shell is at the shell's version", () => {
    const app = lockVersions(`${NATIVE}Cargo.lock`);
    const demo = lockVersions(`${DEMO}Cargo.lock`);
    assert.ok(demo.has("slint") && demo.has("i-slint-core"), "the demo's lock has Slint");
    const differ = [];
    for (const [name, versions] of demo) {
      if (!app.has(name)) continue; // the demo's own: FemtoVG, glow, ...
      for (const v of versions) {
        if (!app.get(name).has(v)) differ.push(`${name} ${v} (the shell has ${[...app.get(name)].join(", ")})`);
      }
    }
    assert.deepEqual(differ, [], "native/web-demo/Cargo.lock differs from native/Cargo.lock");
  });

  test("the demo compiles the shell's own Slint and pages, never a copy", () => {
    const slint = readFileSync(`${DEMO}ui/demo.slint`, "utf8");
    assert.match(slint, /^export \* from "\.\.\/\.\.\/ui\/shell\.slint";$/m);
    const lib = readFileSync(`${DEMO}src/lib.rs`, "utf8");
    assert.match(lib, /#\[path = "\.\.\/\.\.\/src\/pages"\]/);
    for (const page of ["home", "history", "words", "models", "hotkeys", "appearance", "dictation_page", "general"]) {
      assert.match(lib, new RegExp(`pub mod ${page};`), `the ${page} page is the shell's module`);
    }
  });
});

describe("the demo's build", () => {
  // The fixture engines' test wording stays in the app's build only
  // (`native/src/demo_text.rs`, and no info or warning logs in the demo).
  test("the wasm holds none of the fixtures' test wording", () => {
    const wasm = readFileSync(`${DEMO}www/pkg/scribe_web_demo_bg.wasm`);
    const found = [
      "invented",
      "Appturnity",
      "example.com",
      String.raw`C:\Users\you\AppData`,
      "Fixture ",
      "fixture-llm",
      "fixture-clips",
      "fixture's",
      "fixture home",
      "lorem",
      // The build machine's folders (build-web-demo.sh remaps them).
      ".cargo/registry",
    ].filter((text) => wasm.includes(Buffer.from(text)));
    assert.deepEqual(found, []);
  });
});

describe("the demo in a browser", () => {
  let server;
  let browser;
  let page;
  const errors = [];
  let step = 0;

  before(async () => {
    server = await serve(`${DEMO}www`, PORT);
    browser = await chromium.launch({ headless: true, args: ["--mute-audio"] });
    const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, deviceScaleFactor: 1 });
    page = await context.newPage();
    page.on("console", (m) => {
      if (m.type() === "error") errors.push(m.text());
    });
    page.on("pageerror", (e) => errors.push(e.message));
    const started = Date.now();
    await page.goto(`http://127.0.0.1:${PORT}/`);
    await page.waitForSelector("#canvas[data-ready=true]", { timeout: 60_000 });
    console.log(`# the demo was ready ${Date.now() - started} ms after the page was asked for`);
    if (PICTURES) mkdirSync(PICTURES, { recursive: true });
    if (POSTERS) mkdirSync(POSTERS, { recursive: true });
  });

  after(async () => {
    await browser?.close();
    server?.close();
  });

  const canvas = () => page.locator("#canvas");
  const state = () => canvas().evaluate((c) => ({ ...c.dataset }));
  /** Waits until the canvas's data says `want` (a subset). */
  const until = async (want, what, timeout = 8_000) => {
    try {
      await page.waitForFunction(
        (w) => {
          const d = document.getElementById("canvas").dataset;
          return Object.entries(w).every(([k, v]) => d[k] === v);
        },
        want,
        { timeout },
      );
    } catch {
      assert.fail(`${what}: wanted ${JSON.stringify(want)}, have ${JSON.stringify(await state())}`);
    }
  };
  /** Waits until `check(dataset)` holds in the page. */
  const untilData = async (check, what, timeout = 8_000) => {
    try {
      await page.waitForFunction(
        (source) => new Function("d", `return (${source})(d)`)(document.getElementById("canvas").dataset),
        check.toString(),
        { timeout },
      );
    } catch {
      assert.fail(`${what}: have ${JSON.stringify(await state())}`);
    }
  };
  /** Two of the browser's frames: what the demo last changed is drawn. */
  const drawn = () => page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
  const picture = async (name) => {
    step += 1;
    if (!PICTURES) return;
    await drawn();
    await page.locator("#stage").screenshot({ path: `${PICTURES}/${String(step).padStart(2, "0")}-${name}.png` });
  };
  /** `set_scene` and the other exports, as the page calls them. */
  const call = async (fn, arg) => {
    await page.evaluate(async ([m, f, a]) => (await import(m))[f](a), [MODULE, fn, arg]);
  };
  /** A real click at (x, y) in the window's logical pixels. */
  const click = async (x, y) => {
    const box = await canvas().boundingBox();
    await page.mouse.click(box.x + x, box.y + y);
  };
  /**
   * The pill floats outside the window, as on Windows, never over it; its
   * canvas settles at its box's size (the pill's real size), grown past its
   * least height for `what`.
   */
  const pillCheck = async (what) => {
    try {
      await page.waitForFunction(() => {
        const box = document.getElementById("pill").getBoundingClientRect();
        const c = document.getElementById("pill-canvas").getBoundingClientRect();
        return Math.abs(c.width - box.width) < 1 && Math.abs(c.height - box.height) < 1;
      });
    } catch {
      assert.fail("the pill's canvas fills its box");
    }
    const win = await canvas().boundingBox();
    const pill = await page.locator("#pill").boundingBox();
    assert.ok(pill.y >= win.y + win.height, `the pill (${JSON.stringify(pill)}) is below the window (${JSON.stringify(win)})`);
    assert.ok(pill.height > 80, `the pill grew past its least height for ${what} (${pill.height} px)`);
  };
  /** The scripted dictation's words. */
  const WORDS = 18;

  test("starts on Home, in Midnight, with the sample history", async () => {
    const s = await state();
    assert.equal(s.page, "Home");
    assert.equal(s.theme, "midnight");
    assert.equal(s.dictation, "idle");
    assert.equal(s.pill, "hidden");
    assert.equal(s.history, "12");
    await picture("home");
    if (POSTERS) {
      await drawn();
      await canvas().screenshot({ path: `${POSTERS}/poster-dark.png` });
    }
  });

  test("a second start does nothing", async () => {
    await call("start");
    const s = await state();
    assert.equal(s.page, "Home");
    assert.equal(s.history, "12");
    assert.equal(await page.locator("canvas").count(), 2, "still the window's and the pill's canvas");
  });

  test("the scripted dictation: the pill, the live words, the transcript in History", async () => {
    await call("dictate");
    await until({ dictation: "recording", pill: "shown" }, "the dictation starts with the pill");
    // The live words grow step by step while it records. The page notes
    // every count as it shows it (`data-live-words-seen`), so a fast or
    // slow runner checks the same record, not what its polling caught.
    await until({ liveWordsAtStop: String(WORDS) }, "the recording stops after every live word", 15_000);
    const counts = (text) => text.split(" ").filter(Boolean).map(Number);
    const { liveWordsPlan, liveWordsSeen } = await state();
    const plan = counts(liveWordsPlan);
    const seen = counts(liveWordsSeen);
    assert.ok(plan.length >= 3, `the script sends its words in steps: ${liveWordsPlan}`);
    assert.deepEqual(seen, plan, "every step of the script showed, in order");
    assert.ok(
      seen.every((count, i) => i === 0 || count > seen[i - 1]),
      `the live words only grow: ${liveWordsSeen}`,
    );
    assert.equal(seen.at(-1), WORDS, "the last step shows every word");
    // Every word showed before the recording stopped, and the pill's box
    // held them all then (the text box shows only while recording). The
    // page notes both as it stops: a slow runner may not look in the 1.5 s
    // every word shows. The recording's picture is the held live scene's.
    await until({ liveWordsAtStop: String(WORDS), pillFitsAtStop: "true" }, "every live word, fitting the pill, as it stopped", 15_000);
    await pillCheck(`${WORDS} words`);
    // Transcribing lasts under a second: wait for the transcript itself.
    await until({ dictation: "ready", dictations: "1", history: "13" }, "the transcript is saved", 20_000);
    await until({ pillFits: "true" }, "the pill's box fits the transcript");
    await picture("dictation-done");
    await until({ dictation: "idle" }, "back to idle", 15_000);
    await call("set_scene", "history");
    await until({ page: "History", scene: "history" }, "History");
    // The page itself lists it first, not only the engine.
    await until({ historyRecords: "1-13 of 13 local records" }, "History's page counts the new record");
    await untilData((d) => (d.historyFirst ?? "").startsWith("Remind me to send Maya"), "History's first row is the new transcript");
    await picture("history-with-the-new-transcript");
  });

  test("every scene", async () => {
    const SCENES = JSON.parse(readFileSync(`${DEMO}scenes.json`, "utf8")).scenes;
    const PAGES = {
      home: "Home",
      dictate: "Home",
      live: "Home",
      history: "History",
      notes: "History",
      models: "Models & language",
      words: "Words",
      themes: "Appearance",
    };
    for (const s of SCENES) {
      await call("set_scene", s.id);
      await until({ scene: s.id }, `scene ${s.id}`);
      const { page: shown } = await state();
      assert.equal(shown, PAGES[s.id], `scene ${s.id} shows ${PAGES[s.id]}`);
      if (s.id === "live") {
        // Held mid-sentence: half the words, still recording.
        await until(
          { dictation: "recording", pill: "shown", liveWords: String(Math.ceil(WORDS / 2)) },
          "the live scene holds the recording mid-sentence",
        );
        await untilData((d) => d.liveWordsSeen === d.liveWordsPlan, "every step of the held script showed");
        await until({ pillFits: "true" }, "the live pill's box fits its text");
        await pillCheck(`${Math.ceil(WORDS / 2)} words`);
      }
      await picture(`scene-${s.id}`);
    }
    await call("reset");
    await until({ scene: "home", page: "Home", dictation: "idle" }, "reset");
  });

  test("themes", async () => {
    for (const theme of ["ocean", "daylight", "midnight"]) {
      await page.click(`#themes button[data-theme="${theme}"]`);
      await until({ theme }, `the ${theme} button`);
      await picture(`theme-${theme}`);
      if (POSTERS && theme === "daylight") {
        await drawn();
        await canvas().screenshot({ path: `${POSTERS}/poster-light.png` });
      }
    }
  });

  test("real clicks: the sidebar opens pages, the title bar's Start, Stop and Discard", async () => {
    await call("reset");
    await until({ scene: "home", page: "Home", dictation: "idle" }, "reset");
    // The sidebar's entries: 24 px apart under the search field.
    for (const [y, want] of [
      [132, "History"],
      [156, "Stats"],
      [108, "Home"],
    ]) {
      await click(90, y);
      await until({ page: want }, `the sidebar entry at y ${y}`);
      if (want === "Stats") await picture("stats");
    }
    await picture("click-sidebar");
    // While idle the title bar's right holds Start (1068 by 60 in the
    // window); while recording, Stop (about x 942-1010) and Discard (about
    // x 1019-1103) take its place.
    const START = [1068, 60];
    const STOP = [976, 60];
    const DISCARD = [1061, 60];
    const counts = async () => {
      const s = await state();
      return { dictations: Number(s.dictations), history: Number(s.history) };
    };
    // Start, then Stop: the recording is transcribed and saved.
    const before = await counts();
    await click(...START);
    await until({ dictation: "recording", pill: "shown" }, "the title bar's Start");
    await untilData((d) => Number(d.liveWords) > 0, "live words after Start");
    await picture("click-start");
    await click(...STOP);
    await untilData((d) => d.dictation === "transcribing" || d.dictation === "ready", "the title bar's Stop");
    await until(
      { dictations: String(before.dictations + 1), history: String(before.history + 1) },
      "Stop saves one more dictation",
      15_000,
    );
    await until({ dictation: "idle" }, "back to idle after Stop", 15_000);
    // Start, then Discard: the recording is dropped, nothing is saved.
    const kept = await counts();
    await click(...START);
    await until({ dictation: "recording", pill: "shown" }, "the title bar's Start again");
    await untilData((d) => Number(d.liveWords) > 0, "live words before Discard");
    await click(...DISCARD);
    // Discard ends the script at once (no transcribing step), so idle here
    // means nothing more will be saved.
    await until({ dictation: "idle" }, "the title bar's Discard");
    assert.deepEqual(await counts(), kept, "Discard saves nothing");
  });

  test("at phone width the page never scrolls sideways", async () => {
    await page.setViewportSize({ width: 390, height: 844 });
    await drawn();
    const { scroll, client } = await page.evaluate(() => ({
      scroll: document.documentElement.scrollWidth,
      client: document.documentElement.clientWidth,
    }));
    assert.ok(scroll <= client, `the page is ${scroll} px wide in a ${client} px viewport`);
    await call("dictate");
    await until({ dictation: "recording", pill: "shown" }, "the dictation at phone width");
    await untilData((d) => Number(d.liveWords) >= 6, "live words at phone width");
    if (PICTURES) {
      await drawn();
      await page.screenshot({ path: `${PICTURES}/phone-dictating.png`, fullPage: true });
    }
    await until({ dictation: "idle" }, "back to idle at phone width", 30_000);
    await call("set_scene", "history");
    await until({ page: "History", scene: "history" }, "History at phone width");
    if (PICTURES) {
      await drawn();
      await page.screenshot({ path: `${PICTURES}/phone-history.png`, fullPage: true });
    }
    await page.setViewportSize({ width: 1280, height: 900 });
  });

  test("no console errors", () => {
    assert.deepEqual(errors, []);
  });
});
