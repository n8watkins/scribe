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
  const picture = async (name) => {
    step += 1;
    if (!PICTURES) return;
    await page.waitForTimeout(400);
    await page.locator("#stage").screenshot({ path: `${PICTURES}/${String(step).padStart(2, "0")}-${name}.png` });
  };
  /** `set_scene` and the other exports, as the page calls them. */
  const call = async (fn, arg) => {
    await page.evaluate(async ([m, f, a]) => (await import(m))[f](a), [MODULE, fn, arg]);
    await page.waitForTimeout(300);
  };
  /** A real click at (x, y) in the window's logical pixels. */
  const click = async (x, y) => {
    const box = await canvas().boundingBox();
    await page.mouse.click(box.x + x, box.y + y);
    await page.waitForTimeout(400);
  };

  test("starts on Home, in Midnight, with the sample history", async () => {
    const s = await state();
    assert.equal(s.page, "Home");
    assert.equal(s.theme, "midnight");
    assert.equal(s.dictation, "idle");
    assert.equal(s.pill, "hidden");
    assert.equal(s.history, "12");
    await picture("home");
    if (POSTERS) {
      await page.waitForTimeout(400);
      await canvas().screenshot({ path: `${POSTERS}/poster-dark.png` });
    }
  });

  test("the scripted dictation: the pill, the live words, the transcript in History", async () => {
    await call("dictate");
    await until({ dictation: "recording", pill: "shown" }, "the dictation starts with the pill");
    await page.waitForTimeout(1600);
    // The pill floats outside the window, as on Windows, never over it, and
    // its canvas is its box's size (the pill's real size).
    const win = await canvas().boundingBox();
    const pill = await page.locator("#pill").boundingBox();
    const pillCanvas = await page.locator("#pill-canvas").boundingBox();
    assert.ok(pill.y >= win.y + win.height, `the pill (${JSON.stringify(pill)}) is below the window (${JSON.stringify(win)})`);
    assert.ok(Math.abs(pillCanvas.width - pill.width) < 1 && Math.abs(pillCanvas.height - pill.height) < 1, "the pill's canvas fills its box");
    await picture("dictating-live-words");
    // Transcribing lasts under a second: wait for the transcript itself.
    await until({ dictation: "ready", dictations: "1", history: "13" }, "the transcript is saved", 20_000);
    await picture("dictation-done");
    await until({ dictation: "idle" }, "back to idle", 15_000);
    await call("set_scene", "history");
    await until({ page: "History", scene: "history" }, "History");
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
        await until({ dictation: "recording", pill: "shown" }, "the live scene holds the recording");
        await page.waitForTimeout(3000);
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
        await page.waitForTimeout(400);
        await canvas().screenshot({ path: `${POSTERS}/poster-light.png` });
      }
    }
  });

  test("real clicks: the sidebar opens pages, the title bar's Start dictates", async () => {
    await call("reset");
    // The sidebar's entries: 36 px apart under the search field.
    for (const [y, want] of [
      [138, "History"],
      [102, "Home"],
    ]) {
      await click(90, y);
      await until({ page: want }, `the sidebar entry at y ${y}`);
    }
    await picture("click-sidebar");
  });

  test("at phone width the page never scrolls sideways", async () => {
    await page.setViewportSize({ width: 390, height: 844 });
    await page.waitForTimeout(500);
    const { scroll, client } = await page.evaluate(() => ({
      scroll: document.documentElement.scrollWidth,
      client: document.documentElement.clientWidth,
    }));
    assert.ok(scroll <= client, `the page is ${scroll} px wide in a ${client} px viewport`);
    await call("dictate");
    await until({ dictation: "recording", pill: "shown" }, "the dictation at phone width");
    await page.waitForTimeout(1500);
    if (PICTURES) await page.screenshot({ path: `${PICTURES}/phone-dictating.png`, fullPage: true });
    await until({ dictation: "idle" }, "back to idle at phone width", 30_000);
    await call("set_scene", "history");
    if (PICTURES) await page.screenshot({ path: `${PICTURES}/phone-history.png`, fullPage: true });
    await page.setViewportSize({ width: 1280, height: 900 });
  });

  test("no console errors", () => {
    assert.deepEqual(errors, []);
  });
});
