// Today's main window frame, for the Stage 3 comparison with the native
// one (native/scripts/frame.ps1 -Look). Scribe's real exe on Windows, its
// WebView2 reached through the debugging port of a test build, the
// backend's answers the fixture's (mock-ipc.js), laid out at the size the
// native window is shown at, in every theme:
//
//   <out>/<theme>-full.png   the window as it is, Home page and all;
//   <out>/<theme>.png        the same with the page's own content hidden
//                            (its box stays): the frame alone, which is
//                            what the native window draws until Stage 4;
//   <out>/geometry.json      where the frame's parts are, in CSS pixels.
//
// With --update-states (the engine states the native proofs show, from
// `scribe-update-proof --states`), also the update screens in the window,
// in Midnight and Daylight, the page's content hidden as above:
//
//   <out>/update/<scene>-<theme>.png   `topbar` (the "What's new" line and
//                                      the "Update v…" button) and each
//                                      full-window screen (`overlay-…`);
//   <out>/update/geometry.json         where their parts are, in CSS pixels.
//
// The logo's pulse and the bar's sweep are stopped at the start of their
// loop on this side (the native window's run on).
//
// With --history (the native History page's fixtures, from
// `scribe-history-fixtures`), also the History page in Midnight and
// Daylight, fed the same invented transcripts, in each state the native
// proof pictures (native/scripts/history.ps1 -Look):
//
//   <out>/history/<scene>-<theme>.png   empty, filled, search ("two"),
//                                       search-none, open (the entry with
//                                       line breaks, searched for and
//                                       opened), combine (the first two
//                                       rows), delete (the first row's);
//   <out>/history/geometry.json         where the page's parts are, in CSS
//                                       pixels, and the rows' text styles.
//
// With --general (and --update-states, whose "available" state its update
// scene shows), also the General page in Midnight and Daylight, in each
// state the native proof pictures (native/scripts/general.ps1 -Look):
//
//   <out>/general/<scene>-<theme>.png   default, update (the engine's
//                                       "available" state), error (a refused
//                                       save of Launch at startup), compact
//                                       (960 x 660), narrow (860 x 660);
//   <out>/general/geometry.json         where the page's parts are, in CSS
//                                       pixels, per scene.
// A failure here is written to <out>/general/capture-failed.txt and does not
// fail the capture of the frame and the other pages; the General look fails
// on the missing pictures instead.
//
// With --your-data, also the Your data page in Midnight and Daylight, fed
// the answers the native page's fixture engine gives, in each state the
// native proof pictures at this window size (native/scripts/your_data.ps1
// -Look; your_data-scenes.mjs):
//
//   <out>/your_data/<scene>-<theme>.png  default, history-off, error,
//                                        exported, restore, restore-replace,
//                                        clear;
//   <out>/your_data/geometry.json        where the page's parts are, in CSS
//                                        pixels, per scene;
//   <out>/your_data/capture-failed.txt   why, when it failed (the rest of
//                                        the capture goes on).
//
// Not with --only-history.
//
// Usage: node frame-capture.mjs --cdp http://127.0.0.1:9222 --out <folder>
//          --width 1120 --height 760 [--scale 1] [--update-states <file>]
//          [--history <file> [--only-history]] [--general] [--appearance]
//          [--your-data]
//
// --only-history leaves out the frame and the update screens (the 125
// percent look, which has no frame pictures); the pages asked for are still
// pictured (not Your data).
import { mkdirSync, writeFileSync, readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { attach } from "./frontend.mjs";
import { SCENES as HISTORY_SCENES, transcriptsFor, stage, geometry as historyGeometryOf } from "./history-scenes.mjs";
import * as general from "./general-scenes.mjs";
import { LOOK_SCENES as APPEARANCE_SCENES, stage as stageAppearance, geometry as appearanceGeometryOf } from "./appearance-scenes.mjs";
import { WINDOW_SCENES as YOUR_DATA_SCENES, EXTRA_MOCK as YOUR_DATA_MOCK, stage as yourDataStage, geometry as yourDataGeometryOf } from "./your_data-scenes.mjs";

const args = process.argv.slice(2);
const arg = (flag) => (args.includes(flag) ? args[args.indexOf(flag) + 1] : undefined);
const CDP = arg("--cdp");
const OUT = arg("--out");
const WIDTH = Number(arg("--width") ?? 1120);
const HEIGHT = Number(arg("--height") ?? 760);
const SCALE = Number(arg("--scale") ?? 1);
const UPDATE_STATES = arg("--update-states");
const HISTORY = arg("--history");
// Only the History page (the 125 percent look, which has no frame pictures).
const ONLY_HISTORY = args.includes("--only-history");
// The General page's scenes (native/scripts/general.ps1 -Look).
const GENERAL = args.includes("--general");
// The Appearance page's scenes (native/scripts/appearance.ps1 -Look).
const APPEARANCE = args.includes("--appearance");
// The Your data page's scenes (native/scripts/your_data.ps1 -Look).
const YOUR_DATA = args.includes("--your-data");
if (GENERAL && !UPDATE_STATES) throw new Error("--general needs --update-states (its update scene)");
if (!CDP || !OUT) throw new Error("usage: node frame-capture.mjs --cdp <url> --out <folder> [--width 1120] [--height 760] [--scale 1]");
mkdirSync(OUT, { recursive: true });

const here = path.dirname(fileURLToPath(import.meta.url));
const MOCK = readFileSync(path.join(here, "mock-ipc.js"), "utf8");
const THEMES = ["midnight", "ocean", "slate", "emerald", "violet", "daylight", "custom"];
// The custom theme the gallery and the native proof use.
const CUSTOM = { background: "#1a1410", surface: "#2a2018", accent: "#f59e0b", text: "#fef3c7", textMuted: "#d6b98c" };

const browser = await attach(CDP);
const context = browser.contexts()[0];
if (!context) throw new Error("The app's WebView2 has no browser context");
let page;
for (let i = 0; i < 60 && !page; i++) {
  page = context.pages().find((p) => !p.url().includes("view=pill") && /^https?:\/\/tauri\.localhost\//.test(p.url()));
  if (!page) await new Promise((r) => setTimeout(r, 500));
}
if (!page) throw new Error(`No page is Scribe's main window: ${context.pages().map((p) => p.url()).join(", ")}`);
const cdp = await context.newCDPSession(page);
await cdp.send("Page.enable");
const metrics = { width: WIDTH, height: HEIGHT, deviceScaleFactor: 0, mobile: false };
await cdp.send("Emulation.setDeviceMetricsOverride", metrics);
// A reload, with the page's size asked for again: a run once found the
// page at the window's own 960 x 660 after a reload (run 48166875636).
const reload = async () => {
  await page.reload({ waitUntil: "load" });
  await cdp.send("Emulation.setDeviceMetricsOverride", metrics);
};

const geometry = {};
let script = null;
for (const theme of ONLY_HISTORY ? [] : THEMES) {
  if (script) await cdp.send("Page.removeScriptToEvaluateOnNewDocument", { identifier: script });
  const scenario = { theme, customTheme: CUSTOM, developer: false, status: "Idle", realShell: true };
  const source = `window.__SCRIBE_SCENARIO=${JSON.stringify(scenario)};\n${MOCK}`;
  script = (await cdp.send("Page.addScriptToEvaluateOnNewDocument", { source })).identifier;
  await reload();
  await page.locator("nav.nav-list button.nav-item").first().waitFor({ timeout: 30000 });
  await page.evaluate(() => document.fonts.ready);
  // No pointer over the window: nothing hovered.
  await page.mouse.move(WIDTH - 2, HEIGHT - 2);
  await page.waitForTimeout(900);
  const seen = await page.evaluate(() => ({
    answered: (window.__SCRIBE_ANSWERED || []).length,
    theme: document.documentElement.getAttribute("data-theme"),
    scale: window.devicePixelRatio,
    size: [window.innerWidth, window.innerHeight],
  }));
  if (!seen.answered) throw new Error(`The fixture answered no command: ${JSON.stringify(seen)}`);
  if (seen.theme !== theme) throw new Error(`The page shows ${seen.theme}, not ${theme}`);
  if (Math.abs(seen.scale - SCALE) > 0.001) throw new Error(`The app draws at ${seen.scale * 100}%, not ${SCALE * 100}%`);
  if (seen.size[0] !== WIDTH || seen.size[1] !== HEIGHT) throw new Error(`The page is ${seen.size.join(" x ")}, not ${WIDTH} x ${HEIGHT}`);
  await page.screenshot({ path: path.join(OUT, `${theme}-full.png`) });
  // The frame alone: the page's content, the toasts and the error line
  // hidden, their boxes kept so nothing moves.
  await page.evaluate(() => {
    const style = document.createElement("style");
    style.id = "frame-only";
    style.textContent = `.view, .view *, .toast-stack, .toast-stack *, .inline-error, .inline-error * { visibility: hidden !important; }`;
    document.head.append(style);
  });
  await page.waitForTimeout(300);
  await page.screenshot({ path: path.join(OUT, `${theme}.png`) });
  if (theme === "midnight") {
    Object.assign(
      geometry,
      await page.evaluate(() => {
        const box = (el) => {
          if (!el) return null;
          const r = el.getBoundingClientRect();
          return [r.x, r.y, r.width, r.height].map((v) => Math.round(v * 100) / 100);
        };
        return {
          titlebar: box(document.querySelector(".titlebar")),
          brand: box(document.querySelector(".titlebar-brand")),
          mark: box(document.querySelector(".titlebar-mark")),
          windowButtons: [...document.querySelectorAll(".win-ctl")].map((b) => ({ label: b.getAttribute("aria-label"), box: box(b) })),
          sidebar: box(document.querySelector(".sidebar")),
          search: box(document.querySelector(".settings-search-field")),
          groups: [...document.querySelectorAll(".nav-group-label")].map((g) => ({ label: g.textContent, box: box(g) })),
          entries: [...document.querySelectorAll(".nav-item")].map((b) => ({ label: b.textContent.trim(), box: box(b) })),
          heading: box(document.querySelector(".topbar h1")),
          start: box(document.querySelector(".topbar-actions .primary-button")),
          font: getComputedStyle(document.querySelector(".nav-item")).fontFamily,
          // The text's look as today's draws it, for the comparison with
          // what the Slint frame asks for.
          styles: (() => {
            const pick = (el, pseudo) => {
              if (!el) return null;
              const s = getComputedStyle(el, pseudo);
              return { color: s.color, fontSize: s.fontSize, fontWeight: s.fontWeight, letterSpacing: s.letterSpacing, fontFamily: s.fontFamily, textTransform: s.textTransform, lineHeight: s.lineHeight };
            };
            return {
              entry: pick(document.querySelector(".nav-item:not(.active)")),
              activeEntry: pick(document.querySelector(".nav-item.active")),
              groupHeading: pick(document.querySelector(".nav-group-label")),
              searchPlaceholder: pick(document.querySelector(".settings-search-field input"), "::placeholder"),
              searchKey: pick(document.querySelector(".settings-search-field kbd")),
              heading: pick(document.querySelector(".topbar h1")),
              brand: pick(document.querySelector(".titlebar-brand")),
            };
          })(),
          // Each entry's text run: the box of its text node, in CSS pixels.
          textRuns: [...document.querySelectorAll(".nav-item")].map((b) => {
            const node = [...b.childNodes].find((n) => n.nodeType === 3 && n.textContent.trim());
            if (!node) return null;
            const range = document.createRange();
            range.selectNodeContents(node);
            const r = range.getBoundingClientRect();
            return { label: node.textContent.trim(), box: [r.x, r.y, r.width, r.height].map((v) => Math.round(v * 100) / 100) };
          }),
        };
      }),
    );
  }
  console.log(`today's frame, ${theme}: ${WIDTH} x ${HEIGHT} at ${SCALE * 100}%`);
}
if (!ONLY_HISTORY) writeFileSync(path.join(OUT, "geometry.json"), JSON.stringify(geometry, null, 2));

if (UPDATE_STATES && !ONLY_HISTORY) {
  const { whatsNew, states } = JSON.parse(readFileSync(UPDATE_STATES, "utf8"));
  const dir = path.join(OUT, "update");
  mkdirSync(dir, { recursive: true });
  const scenes = [
    { name: "topbar", state: "available", whatsNew },
    ...["overlay-preparing", "overlay-downloading", "overlay-downloading-unsized", "overlay-restarting", "overlay-failed"].map((name) => ({ name, state: name, whatsNew: null })),
  ];
  const updateGeometry = {};
  for (const theme of ["midnight", "daylight"]) {
    for (const scene of scenes) {
      if (!states[scene.state]) throw new Error(`No engine state ${scene.state} in ${UPDATE_STATES}`);
      if (script) await cdp.send("Page.removeScriptToEvaluateOnNewDocument", { identifier: script });
      const scenario = { theme, customTheme: CUSTOM, developer: false, status: "Idle", realShell: true, updateState: states[scene.state], whatsNew: scene.whatsNew };
      const source = `window.__SCRIBE_SCENARIO=${JSON.stringify(scenario)};\n${MOCK}`;
      script = (await cdp.send("Page.addScriptToEvaluateOnNewDocument", { source })).identifier;
      await reload();
      await page.locator("nav.nav-list button.nav-item").first().waitFor({ timeout: 30000 });
      const ready = scene.name === "topbar" ? ".whats-new-banner" : ".update-overlay-card";
      await page.locator(ready).first().waitFor({ timeout: 15000 });
      await page.evaluate(() => document.fonts.ready);
      await page.mouse.move(WIDTH - 2, HEIGHT - 2);
      await page.evaluate(() => {
        const style = document.createElement("style");
        style.id = "frame-only";
        style.textContent = `.view, .view *, .toast-stack, .toast-stack *, .inline-error, .inline-error * { visibility: hidden !important; }
          .update-overlay-logo, .update-overlay-progress-fill { animation-play-state: paused !important; animation-delay: 0s !important; }`;
        document.head.append(style);
        document.getAnimations().forEach((a) => { a.pause(); a.currentTime = 0; });
      });
      await page.waitForTimeout(900);
      await page.screenshot({ path: path.join(dir, `${scene.name}-${theme}.png`) });
      if (theme === "midnight") {
        updateGeometry[scene.name] = await page.evaluate(() => {
          const box = (el) => {
            if (!el) return null;
            const r = el.getBoundingClientRect();
            return [r.x, r.y, r.width, r.height].map((v) => Math.round(v * 100) / 100);
          };
          return {
            heading: box(document.querySelector(".topbar h1")),
            banner: box(document.querySelector(".whats-new-banner")),
            updateButton: box(document.querySelector(".update-available-button")),
            start: box(document.querySelector(".topbar-actions .primary-button")),
            card: box(document.querySelector(".update-overlay-card")),
            logo: box(document.querySelector(".update-overlay-logo")),
            title: box(document.querySelector(".update-overlay-title")),
            progress: box(document.querySelector(".update-overlay-progress")),
            notes: box(document.querySelector(".update-overlay-notes")),
            continueButton: box(document.querySelector(".update-overlay-continue")),
          };
        });
      }
      console.log(`today's update screens, ${scene.name}, ${theme}: ${WIDTH} x ${HEIGHT} at ${SCALE * 100}%`);
    }
  }
  writeFileSync(path.join(dir, "geometry.json"), JSON.stringify(updateGeometry, null, 2));
}

if (HISTORY) {
  const fixtures = JSON.parse(readFileSync(HISTORY, "utf8"));
  const dir = path.join(OUT, "history");
  mkdirSync(dir, { recursive: true });
  const historyGeometry = {};
  for (const theme of ["midnight", "daylight"]) {
    for (const scene of HISTORY_SCENES) {
      if (script) await cdp.send("Page.removeScriptToEvaluateOnNewDocument", { identifier: script });
      const historyTranscripts = transcriptsFor(scene, fixtures);
      const scenario = { theme, customTheme: CUSTOM, developer: false, status: "Idle", realShell: true, historyTranscripts };
      const source = `window.__SCRIBE_SCENARIO=${JSON.stringify(scenario)};\n${MOCK}`;
      script = (await cdp.send("Page.addScriptToEvaluateOnNewDocument", { source })).identifier;
      await reload();
      await page.locator("nav.nav-list button.nav-item").first().waitFor({ timeout: 30000 });
      await stage(page, scene, WIDTH, HEIGHT);
      const drawn = await page.evaluate(() => [window.devicePixelRatio, window.innerWidth, window.innerHeight]);
      if (Math.abs(drawn[0] - SCALE) > 0.001 || drawn[1] !== WIDTH || drawn[2] !== HEIGHT) {
        throw new Error(`The page is ${drawn[1]} x ${drawn[2]} at ${drawn[0] * 100}%, not ${WIDTH} x ${HEIGHT} at ${SCALE * 100}%`);
      }
      await page.screenshot({ path: path.join(dir, `${scene}-${theme}.png`) });
      if (theme === "midnight") historyGeometry[scene] = await historyGeometryOf(page);
      console.log(`today's History, ${scene}, ${theme}: ${WIDTH} x ${HEIGHT} at ${SCALE * 100}%`);
    }
  }
  writeFileSync(path.join(dir, "geometry.json"), JSON.stringify(historyGeometry, null, 2));
}

if (GENERAL) {
  const dir = path.join(OUT, "general");
  mkdirSync(dir, { recursive: true });
  try {
    await captureGeneral(dir);
  } catch (error) {
    console.error(`today's General page could not be captured: ${error.stack ?? error}`);
    writeFileSync(path.join(dir, "capture-failed.txt"), String(error.stack ?? error));
  } finally {
    // Its compact and narrow scenes change the size; the pages after it are
    // pictured at the size asked for.
    await cdp.send("Emulation.setDeviceMetricsOverride", { width: WIDTH, height: HEIGHT, deviceScaleFactor: 0, mobile: false });
  }
}

async function captureGeneral(dir) {
  const states = JSON.parse(readFileSync(UPDATE_STATES, "utf8"));
  const generalGeometry = {};
  for (const theme of ["midnight", "daylight"]) {
    for (const scene of general.SCENES) {
      const [width, height] = general.sizeOf(scene, WIDTH, HEIGHT);
      await cdp.send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 0, mobile: false });
      if (script) await cdp.send("Page.removeScriptToEvaluateOnNewDocument", { identifier: script });
      const scenario = { theme, customTheme: CUSTOM, developer: false, status: "Idle", realShell: true, ...general.scenarioFor(scene, states) };
      const source = `window.__SCRIBE_SCENARIO=${JSON.stringify(scenario)};\n${MOCK}`;
      script = (await cdp.send("Page.addScriptToEvaluateOnNewDocument", { source })).identifier;
      await page.reload();
      await page.locator("nav.nav-list button.nav-item").first().waitFor({ timeout: 30000 });
      await general.stage(page, scene, width, height);
      const drawn = await page.evaluate(() => [window.devicePixelRatio, window.innerWidth, window.innerHeight]);
      if (Math.abs(drawn[0] - SCALE) > 0.001 || drawn[1] !== width || drawn[2] !== height) {
        throw new Error(`The page is ${drawn[1]} x ${drawn[2]} at ${drawn[0] * 100}%, not ${width} x ${height} at ${SCALE * 100}%`);
      }
      await page.screenshot({ path: path.join(dir, `${scene}-${theme}.png`) });
      // With the scene's box count and today's boxes no native box pairs
      // with, so general.ps1 -Look takes them from general-scenes.mjs too.
      if (theme === "midnight") generalGeometry[scene] = { size: [width, height], expected: general.EXPECTED[scene], unpaired: general.UNPAIRED, ...(await general.geometry(page)) };
      console.log(`today's General, ${scene}, ${theme}: ${width} x ${height} at ${SCALE * 100}%`);
    }
  }
  writeFileSync(path.join(dir, "geometry.json"), JSON.stringify(generalGeometry, null, 2));
}

// With --appearance, the Appearance page in each scene the native proof
// pictures (native/scripts/appearance.ps1 -Look): the page as it opens in
// Midnight and Daylight, and with Custom chosen in the custom theme above.
//
//   <out>/appearance/<scene>-<theme>.png   default-midnight, default-daylight,
//                                          custom-custom;
//   <out>/appearance/geometry.json         where the page's parts are, in CSS
//                                          pixels, by scene.
// A failure here is written to <out>/appearance/capture-error.txt and does
// not fail the capture of the frame and the other pages; the Appearance look
// fails on the missing pictures instead.
if (APPEARANCE) {
  const dir = path.join(OUT, "appearance");
  mkdirSync(dir, { recursive: true });
  try {
    await captureAppearance(dir);
  } catch (error) {
    console.error(`today's Appearance page could not be captured: ${error.stack ?? error}`);
    writeFileSync(path.join(dir, "capture-error.txt"), String(error.stack ?? error));
  }
}

async function captureAppearance(dir) {
  const appearanceGeometry = {};
  for (const { scene, themes } of APPEARANCE_SCENES) {
    for (const theme of themes) {
      if (script) await cdp.send("Page.removeScriptToEvaluateOnNewDocument", { identifier: script });
      const scenario = { theme, customTheme: CUSTOM, developer: false, status: "Idle", realShell: true };
      const source = `window.__SCRIBE_SCENARIO=${JSON.stringify(scenario)};\n${MOCK}`;
      script = (await cdp.send("Page.addScriptToEvaluateOnNewDocument", { source })).identifier;
      await page.reload();
      await page.locator("nav.nav-list button.nav-item").first().waitFor({ timeout: 30000 });
      await stageAppearance(page, WIDTH, HEIGHT);
      const drawn = await page.evaluate(() => [window.devicePixelRatio, window.innerWidth, window.innerHeight]);
      if (Math.abs(drawn[0] - SCALE) > 0.001 || drawn[1] !== WIDTH || drawn[2] !== HEIGHT) {
        throw new Error(`The page is ${drawn[1]} x ${drawn[2]} at ${drawn[0] * 100}%, not ${WIDTH} x ${HEIGHT} at ${SCALE * 100}%`);
      }
      await page.screenshot({ path: path.join(dir, `${scene}-${theme}.png`) });
      if (theme !== "daylight") appearanceGeometry[scene] = await appearanceGeometryOf(page);
      console.log(`today's Appearance, ${scene}, ${theme}: ${WIDTH} x ${HEIGHT} at ${SCALE * 100}%`);
    }
  }
  writeFileSync(path.join(dir, "geometry.json"), JSON.stringify(appearanceGeometry, null, 2));
}

// With --your-data (described at the top), gated and contained as
// Appearance's: a failure here is written to
// <out>/your_data/capture-failed.txt and does not fail the capture of the
// frame and the other pages; the Your data look (native/scripts/your_data.ps1
// -Look) fails on it. Not under --only-history (the 125 percent capture,
// whose look the page skips).
if (YOUR_DATA && !ONLY_HISTORY) {
  const dir = path.join(OUT, "your_data");
  mkdirSync(dir, { recursive: true });
  try {
    await captureYourData(dir);
  } catch (error) {
    console.error(`today's Your data page could not be captured: ${error.stack ?? error}`);
    writeFileSync(path.join(dir, "capture-failed.txt"), String(error.stack ?? error));
  }
}

async function captureYourData(dir) {
  const yourDataGeometry = {};
  for (const theme of ["midnight", "daylight"]) {
    for (const scene of YOUR_DATA_SCENES) {
      if (script) await cdp.send("Page.removeScriptToEvaluateOnNewDocument", { identifier: script });
      const scenario = { theme, customTheme: CUSTOM, developer: false, status: "Idle", realShell: true };
      const source = `window.__SCRIBE_SCENARIO=${JSON.stringify(scenario)};\n${MOCK}\n${YOUR_DATA_MOCK}`;
      script = (await cdp.send("Page.addScriptToEvaluateOnNewDocument", { source })).identifier;
      await reload();
      await page.locator("nav.nav-list button.nav-item").first().waitFor({ timeout: 30000 });
      await yourDataStage(page, scene, WIDTH, HEIGHT);
      const drawn = await page.evaluate(() => [window.devicePixelRatio, window.innerWidth, window.innerHeight]);
      if (Math.abs(drawn[0] - SCALE) > 0.001 || drawn[1] !== WIDTH || drawn[2] !== HEIGHT) {
        throw new Error(`The page is ${drawn[1]} x ${drawn[2]} at ${drawn[0] * 100}%, not ${WIDTH} x ${HEIGHT} at ${SCALE * 100}%`);
      }
      await page.screenshot({ path: path.join(dir, `${scene}-${theme}.png`) });
      if (theme === "midnight") yourDataGeometry[scene] = await yourDataGeometryOf(page);
      console.log(`today's Your data, ${scene}, ${theme}: ${WIDTH} x ${HEIGHT} at ${SCALE * 100}%`);
    }
  }
  writeFileSync(path.join(dir, "geometry.json"), JSON.stringify(yourDataGeometry, null, 2));
}
await browser.close().catch(() => {});
