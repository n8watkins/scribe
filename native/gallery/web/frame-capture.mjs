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
// With --home, also the Home page in Midnight and Daylight, fed the answers
// the native page's fixture engine gives, in each scene its golden pictures
// show (home-scenes.mjs):
//
//   <out>/home/<scene>-<theme>.png    default, no-model, fallback, warnings,
//                                     dictating, empty;
//   <out>/home/geometry.json          per scene, where the page's parts are
//                                     in CSS pixels (`boxes`) and how many
//                                     the look compares (`expected`), both
//                                     from home-scenes.mjs's BOXES;
//
// With --words (the native Words page's fixtures, from
// `scribe-words-fixtures`), also the Words page in Midnight and Daylight, in
// each scene the native look pictures (native/scripts/words.ps1 -Look), at
// this capture's size:
//
//   <out>/words/<scene>-<theme>.png     default, busy, parakeet, paste, format;
//   <out>/words/geometry.json           where the page's parts are, in CSS
//                                       pixels.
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
//
// With --github-backup, also the GitHub backup page in Midnight and
// Daylight, fed the answers the native page's fixture engine gives (all
// invented; no account or token), in each state the native pictures draw
// at this window size (github_backup-scenes.mjs):
//
//   <out>/github_backup/<scene>-<theme>.png  connected, disconnected,
//                                            unconfigured, signing-in,
//                                            synced, failed,
//                                            nothing-selected;
//   <out>/github_backup/geometry.json        per scene, where the page's
//                                            parts are in CSS pixels
//                                            (`boxes`) and how many the
//                                            look compares (`expected`),
//                                            both from
//                                            github_backup-scenes.mjs's
//                                            BOXES;
// With --about, also the About page in Midnight and Daylight, each of its
// four tabs, as the native proof pictures it (native/scripts/about.ps1
// -Look):
//
//   <out>/about/<scene>-<theme>.png     details, releases, features, setup;
//   <out>/about/geometry.json           where the page's parts are, in CSS
//                                       pixels.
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
//
// With --microphone, also the Microphone page in Midnight and Daylight, fed
// the native fixture's devices and settings, in each state the native
// proof pictures (native/scripts/microphone.ps1 -Look), at this run's size:
//
//   <out>/microphone/<scene>-<theme>.png   default, advanced, blocked,
//                                          fallback, error, testing
//                                          (microphone-scenes.mjs);
//   <out>/microphone/geometry.json         where the page's parts are.
//
// Each page is captured through `capturePage` behind its own flag (a page
// captured at 125 percent is given its flag beside --only-history), and a
// page whose capture fails twice gets <out>/<page>/capture-failed.txt
// instead of stopping the others; its -Look then fails and says why.
//
// With --dictation-page, also the Dictation page in each state its native
// look pictures (dictation_page-scenes.mjs): <out>/dictation_page/.
//
// Usage: node frame-capture.mjs --cdp http://127.0.0.1:9222 --out <folder>
//          --width 1120 --height 760 [--scale 1] [--update-states <file>]
//          [--history <file> [--only-history]] [--general] [--appearance]
//          [--github-backup] [--about] [--your-data] [--transcribe] [--dictation-page]
//          [--hotkeys] [--words <file>] [--microphone] [--developer] [--home]
//          [--models] [--local-ai]
//
// --only-history leaves out the frame and the update screens (the 125
// percent look, which has no frame pictures); the pages asked for are still
// pictured (not Your data).
import { mkdirSync, writeFileSync, readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { attach } from "./frontend.mjs";
import { capturePage as capturePageIn } from "./capture-page.mjs";
import { SCENES as HISTORY_SCENES, transcriptsFor, stage, geometry as historyGeometryOf } from "./history-scenes.mjs";
import { SCENES as ABOUT_SCENES, stage as aboutStage, geometry as aboutGeometryOf } from "./about-scenes.mjs";
import { LOOK_SCENES as WORDS_SCENES, sceneOf as wordsSceneOf, answerWords, stage as stageWords, geometry as wordsGeometryOf } from "./words-scenes.mjs";
import * as general from "./general-scenes.mjs";
import { LOOK_SCENES as APPEARANCE_SCENES, stage as stageAppearance, geometry as appearanceGeometryOf } from "./appearance-scenes.mjs";
import { WINDOW_SCENES as GITHUB_BACKUP_SCENES, EXTRA_MOCK as GITHUB_BACKUP_MOCK, stage as githubBackupStage, geometry as githubBackupGeometryOf } from "./github_backup-scenes.mjs";
import { SCENES as HOTKEYS_SCENES, stage as stageHotkeys, geometry as hotkeysGeometryOf } from "./hotkeys-scenes.mjs";
import { SCENES as HOME_SCENES, stage as stageHome, geometry as homeGeometryOf } from "./home-scenes.mjs";
import { WINDOW_SCENES as YOUR_DATA_SCENES, EXTRA_MOCK as YOUR_DATA_MOCK, stage as yourDataStage, geometry as yourDataGeometryOf } from "./your_data-scenes.mjs";
import { SCENES as MODELS_SCENES, THEMES as MODELS_THEMES, GEOMETRY_SCENES as MODELS_GEOMETRY_SCENES, engineStatus, stage as stageModels, geometry as modelsGeometryOf } from "./models-scenes.mjs";
import { SCENES as TRANSCRIBE_SCENES, scenario as transcribeScenario, stage as stageTranscribe, geometry as transcribeGeometryOf } from "./transcribe-scenes.mjs";
import { capture as captureDictationPage } from "./dictation_page-scenes.mjs";
import * as microphone from "./microphone-scenes.mjs";
import { LOOK_SCENES as DEVELOPER_SCENES, stage as stageDeveloper, geometry as developerGeometryOf } from "./developer-scenes.mjs";
import { SCENES as LOCAL_AI_SCENES, stage as stageLocalAi, geometry as localAiGeometryOf } from "./local_ai-scenes.mjs";

const args = process.argv.slice(2);
const arg = (flag) => (args.includes(flag) ? args[args.indexOf(flag) + 1] : undefined);
const CDP = arg("--cdp");
const OUT = arg("--out");
const WIDTH = Number(arg("--width") ?? 1120);
const HEIGHT = Number(arg("--height") ?? 760);
const SCALE = Number(arg("--scale") ?? 1);
const UPDATE_STATES = arg("--update-states");
const HISTORY = arg("--history");
// The Words page's fixtures (native/scripts/words.ps1 -Look).
const WORDS = arg("--words");
// Only the History page (the 125 percent look, which has no frame pictures).
const ONLY_HISTORY = args.includes("--only-history");
// The General page's scenes (native/scripts/general.ps1 -Look).
const GENERAL = args.includes("--general");
// The Appearance page's scenes (native/scripts/appearance.ps1 -Look).
const APPEARANCE = args.includes("--appearance");
// The GitHub backup page's scenes.
const GITHUB_BACKUP = args.includes("--github-backup");
// The About page's tabs (native/scripts/about.ps1 -Look).
const ABOUT = args.includes("--about");
// The Hotkeys page's scenes (hotkeys-scenes.mjs).
const HOTKEYS = args.includes("--hotkeys");
// The Home page's scenes (native/tests/home_pictures.rs).
const HOME = args.includes("--home");
// The Your data page's scenes (native/scripts/your_data.ps1 -Look).
const YOUR_DATA = args.includes("--your-data");
// The Models and language page's scenes (native/scripts/models.ps1 -Look).
const MODELS = args.includes("--models");
// The Transcribe a file page's scenes (native/scripts/transcribe.ps1 -Look).
const TRANSCRIBE = args.includes("--transcribe");
// The Dictation page's states (native/scripts/dictation_page.ps1 -Look).
const DICTATION_PAGE = args.includes("--dictation-page");
// The Microphone page's scenes (native/scripts/microphone.ps1 -Look).
const MICROPHONE = args.includes("--microphone");
// The Developer page's scenes (native/scripts/developer.ps1 -Look).
const DEVELOPER = args.includes("--developer");
if (GENERAL && !UPDATE_STATES) throw new Error("--general needs --update-states (its update scene)");
// The Local AI page's scenes (native/scripts/local_ai.ps1 -Look).
const LOCAL_AI = args.includes("--local-ai");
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
const METRICS = { width: WIDTH, height: HEIGHT, deviceScaleFactor: 0, mobile: false };
await cdp.send("Emulation.setDeviceMetricsOverride", METRICS);

let script = null;
// Loads the window again on the fixture `scenario` (mock-ipc.js reads it,
// with a page's own `extraMock` after it), asks for the page's size again
// (a reload can drop the override, and the page is then the window's own
// size: run 48166875636, native/README.md lesson 21), and waits for the
// sidebar. Every scene loop reloads through this.
async function reload(scenario, extraMock = "") {
  if (scenario) {
    if (script) await cdp.send("Page.removeScriptToEvaluateOnNewDocument", { identifier: script });
    const source = `window.__SCRIBE_SCENARIO=${JSON.stringify(scenario)};\n${MOCK}${extraMock ? `\n${extraMock}` : ""}`;
    script = (await cdp.send("Page.addScriptToEvaluateOnNewDocument", { source })).identifier;
  }
  await page.reload({ waitUntil: "load" });
  await cdp.send("Emulation.setDeviceMetricsOverride", METRICS);
  await page.locator("nav.nav-list button.nav-item").first().waitFor({ timeout: 30000 });
}

// One page's capture into <out>/<name>/, behind its own flag, tried twice,
// a second failure written to capture-failed.txt (capture-page.mjs).
const capturePage = (name, flag, fn) => capturePageIn(OUT, name, flag, fn);

const geometry = {};
for (const theme of ONLY_HISTORY ? [] : THEMES) {
  await reload({ theme, customTheme: CUSTOM, developer: false, status: "Idle", realShell: true });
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
      await reload({ theme, customTheme: CUSTOM, developer: false, status: "Idle", realShell: true, updateState: states[scene.state], whatsNew: scene.whatsNew });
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

// Throws unless the page is drawn at the size and scale asked for, so a
// picture at the wrong size is never compared.
async function checkDrawn(width = WIDTH, height = HEIGHT) {
  const drawn = await page.evaluate(() => [window.devicePixelRatio, window.innerWidth, window.innerHeight]);
  if (Math.abs(drawn[0] - SCALE) > 0.001 || drawn[1] !== width || drawn[2] !== height) {
    throw new Error(`The page is ${drawn[1]} x ${drawn[2]} at ${drawn[0] * 100}%, not ${width} x ${height} at ${SCALE * 100}%`);
  }
}

await capturePage("history", HISTORY, async (dir) => {
  const fixtures = JSON.parse(readFileSync(HISTORY, "utf8"));
  const historyGeometry = {};
  for (const theme of ["midnight", "daylight"]) {
    for (const scene of HISTORY_SCENES) {
      const historyTranscripts = transcriptsFor(scene, fixtures);
      await reload({ theme, customTheme: CUSTOM, developer: false, status: "Idle", realShell: true, historyTranscripts });
      await stage(page, scene, WIDTH, HEIGHT);
      await checkDrawn();
      await page.screenshot({ path: path.join(dir, `${scene}-${theme}.png`) });
      if (theme === "midnight") historyGeometry[scene] = await historyGeometryOf(page);
      console.log(`today's History, ${scene}, ${theme}: ${WIDTH} x ${HEIGHT} at ${SCALE * 100}%`);
    }
  }
  writeFileSync(path.join(dir, "geometry.json"), JSON.stringify(historyGeometry, null, 2));
});

// With --words (described at the top), at every scale (today-baseline.ps1
// passes it at 125 percent beside --only-history too).
await capturePage("words", WORDS, captureWords);

async function captureWords(dir) {
  const fixtures = JSON.parse(readFileSync(WORDS, "utf8"));
  const wordsGeometry = {};
  for (const theme of ["midnight", "daylight"]) {
    for (const scene of WORDS_SCENES) {
      const fixture = wordsSceneOf(fixtures, scene);
      await reload({ theme, customTheme: CUSTOM, developer: false, status: "Idle", realShell: true }, answerWords(fixture));
      await stageWords(page, fixture, WIDTH, HEIGHT);
      await checkDrawn();
      await page.screenshot({ path: path.join(dir, `${scene}-${theme}.png`) });
      if (theme === "midnight") wordsGeometry[scene] = await wordsGeometryOf(page);
      console.log(`today's Words, ${scene}, ${theme}: ${WIDTH} x ${HEIGHT} at ${SCALE * 100}%`);
    }
  }
  writeFileSync(path.join(dir, "geometry.json"), JSON.stringify(wordsGeometry, null, 2));
}

await capturePage("general", GENERAL, captureGeneral);

async function captureGeneral(dir) {
  const states = JSON.parse(readFileSync(UPDATE_STATES, "utf8"));
  const generalGeometry = {};
  try {
    for (const theme of ["midnight", "daylight"]) {
      for (const scene of general.SCENES) {
        await reload({ theme, customTheme: CUSTOM, developer: false, status: "Idle", realShell: true, ...general.scenarioFor(scene, states) });
        // The scene's own size (compact and narrow are smaller), asked for
        // after the reload, which puts the window's size back.
        const [width, height] = general.sizeOf(scene, WIDTH, HEIGHT);
        await cdp.send("Emulation.setDeviceMetricsOverride", { ...METRICS, width, height });
        await general.stage(page, scene, width, height);
        await checkDrawn(width, height);
        await page.screenshot({ path: path.join(dir, `${scene}-${theme}.png`) });
        // With the scene's box count and today's boxes no native box pairs
        // with, so general.ps1 -Look takes them from general-scenes.mjs too.
        if (theme === "midnight") generalGeometry[scene] = { size: [width, height], expected: general.EXPECTED[scene], unpaired: general.UNPAIRED, ...(await general.geometry(page)) };
        console.log(`today's General, ${scene}, ${theme}: ${width} x ${height} at ${SCALE * 100}%`);
      }
    }
  } finally {
    // The window's own size again, for whatever runs after.
    await cdp.send("Emulation.setDeviceMetricsOverride", METRICS);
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
await capturePage("appearance", APPEARANCE, captureAppearance);

async function captureAppearance(dir) {
  const appearanceGeometry = {};
  for (const { scene, themes } of APPEARANCE_SCENES) {
    for (const theme of themes) {
      await reload({ theme, customTheme: CUSTOM, developer: false, status: "Idle", realShell: true });
      await stageAppearance(page, WIDTH, HEIGHT);
      await checkDrawn();
      await page.screenshot({ path: path.join(dir, `${scene}-${theme}.png`) });
      if (theme !== "daylight") appearanceGeometry[scene] = await appearanceGeometryOf(page);
      console.log(`today's Appearance, ${scene}, ${theme}: ${WIDTH} x ${HEIGHT} at ${SCALE * 100}%`);
    }
  }
  writeFileSync(path.join(dir, "geometry.json"), JSON.stringify(appearanceGeometry, null, 2));
}

// With --github-backup (described at the top). Passed at every scale
// (today-baseline.ps1), so a page's look at 125 percent has pictures too.
await capturePage("github_backup", GITHUB_BACKUP, captureGitHubBackup);

async function captureGitHubBackup(dir) {
  const githubGeometry = {};
  for (const theme of ["midnight", "daylight"]) {
    for (const { scene, github } of GITHUB_BACKUP_SCENES) {
      await reload({ theme, customTheme: CUSTOM, developer: false, status: "Idle", realShell: true, github, githubScene: scene }, GITHUB_BACKUP_MOCK);
      await githubBackupStage(page, scene, WIDTH, HEIGHT);
      await checkDrawn();
      await page.screenshot({ path: path.join(dir, `${scene}-${theme}.png`) });
      if (theme === "midnight") githubGeometry[scene] = await githubBackupGeometryOf(page, scene);
      console.log(`today's GitHub backup, ${scene}, ${theme}: ${WIDTH} x ${HEIGHT} at ${SCALE * 100}%`);
    }
  }
  writeFileSync(path.join(dir, "geometry.json"), JSON.stringify(githubGeometry, null, 2));
}

// With --about, the About page in Midnight and Daylight, each of its four
// tabs (native/scripts/about.ps1 -Look); at 125 percent too, where
// today-baseline.ps1 passes it beside --only-history.
await capturePage("about", ABOUT, captureAbout);

async function captureAbout(dir) {
  const aboutGeometry = {};
  for (const theme of ["midnight", "daylight"]) {
    for (const scene of ABOUT_SCENES) {
      await reload({ theme, customTheme: CUSTOM, developer: false, status: "Idle", realShell: true });
      await aboutStage(page, scene, WIDTH, HEIGHT);
      await checkDrawn();
      await page.screenshot({ path: path.join(dir, `${scene}-${theme}.png`) });
      if (theme === "midnight") aboutGeometry[scene] = await aboutGeometryOf(page);
      console.log(`today's About, ${scene}, ${theme}: ${WIDTH} x ${HEIGHT} at ${SCALE * 100}%`);
    }
  }
  writeFileSync(path.join(dir, "geometry.json"), JSON.stringify(aboutGeometry, null, 2));
}

// With --models, the Models and language page in each scene of
// models-scenes.mjs, in Midnight and Daylight, at the window's size (the
// narrow scene at its own):
//
//   <out>/models/<scene>-<theme>.png   default, catalog (open), delete (its
//                                      dialog), suggestion (Base English in
//                                      use), narrow (860 x 660);
//   <out>/models/geometry.json         where the page's parts are, in CSS
//                                      pixels, for the default and catalog
//                                      scenes.
// Passed at every scale, 125 percent beside --only-history (today-baseline.ps1).
await capturePage("models", MODELS, captureModels);

async function captureModels(dir) {
  const modelsGeometry = {};
  try {
    for (const { scene, size, model } of MODELS_SCENES) {
      const [width, height] = size ?? [WIDTH, HEIGHT];
      for (const theme of MODELS_THEMES) {
        await reload({
          theme,
          customTheme: CUSTOM,
          developer: false,
          status: "Idle",
          realShell: true,
          selectedModelId: model,
          engineStatus: engineStatus(model),
        });
        // The scene's own window size, after the reload put the window's back.
        await cdp.send("Emulation.setDeviceMetricsOverride", { ...METRICS, width, height });
        await stageModels(page, scene, width, height);
        await checkDrawn(width, height);
        await page.screenshot({ path: path.join(dir, `${scene}-${theme}.png`) });
        if (theme === "midnight" && MODELS_GEOMETRY_SCENES.includes(scene)) {
          modelsGeometry[scene] = await modelsGeometryOf(page);
        }
        console.log(`today's Models and language, ${scene}, ${theme}: ${width} x ${height} at ${SCALE * 100}%`);
      }
    }
    writeFileSync(path.join(dir, "geometry.json"), JSON.stringify(modelsGeometry, null, 2));
  } finally {
    // The window's own size again, for whatever runs after.
    await cdp.send("Emulation.setDeviceMetricsOverride", METRICS);
  }
}

// With --your-data (described at the top). Not passed at 125 percent
// (today-baseline.ps1), whose look the page skips.
await capturePage("your_data", YOUR_DATA, captureYourData);

// With --home (described at the top).
await capturePage("home", HOME, captureHome);

async function captureHome(dir) {
  const homeGeometry = {};
  for (const theme of ["midnight", "daylight"]) {
    for (const [scene, extra] of Object.entries(HOME_SCENES)) {
      await reload({ theme, customTheme: CUSTOM, developer: false, status: "Idle", realShell: true, ...extra });
      await stageHome(page, scene, WIDTH, HEIGHT);
      await checkDrawn();
      await page.screenshot({ path: path.join(dir, `${scene}-${theme}.png`) });
      if (theme === "midnight") homeGeometry[scene] = await homeGeometryOf(page, scene);
      console.log(`today's Home, ${scene}, ${theme}: ${WIDTH} x ${HEIGHT} at ${SCALE * 100}%`);
    }
  }
  writeFileSync(path.join(dir, "geometry.json"), JSON.stringify(homeGeometry, null, 2));
}

async function captureYourData(dir) {
  const yourDataGeometry = {};
  for (const theme of ["midnight", "daylight"]) {
    for (const scene of YOUR_DATA_SCENES) {
      await reload({ theme, customTheme: CUSTOM, developer: false, status: "Idle", realShell: true }, YOUR_DATA_MOCK);
      await yourDataStage(page, scene, WIDTH, HEIGHT);
      await checkDrawn();
      await page.screenshot({ path: path.join(dir, `${scene}-${theme}.png`) });
      if (theme === "midnight") yourDataGeometry[scene] = await yourDataGeometryOf(page);
      console.log(`today's Your data, ${scene}, ${theme}: ${WIDTH} x ${HEIGHT} at ${SCALE * 100}%`);
    }
  }
  writeFileSync(path.join(dir, "geometry.json"), JSON.stringify(yourDataGeometry, null, 2));
}

// With --transcribe, the Transcribe a file page in each scene of
// transcribe-scenes.mjs, in Midnight and Daylight:
//
//   <out>/transcribe/<scene>-<theme>.png   default, busy, done, saved, error;
//   <out>/transcribe/geometry.json         where the page's parts are, in CSS
//                                          pixels, by scene.
// Passed at 100, 125 and 150 percent (today-baseline.ps1).
await capturePage("transcribe", TRANSCRIBE, captureTranscribe);

async function captureTranscribe(dir) {
  const transcribeGeometry = {};
  for (const { scene, themes } of TRANSCRIBE_SCENES) {
    for (const theme of themes) {
      await reload({ theme, customTheme: CUSTOM, developer: false, status: "Idle", realShell: true, ...transcribeScenario(scene) });
      await stageTranscribe(page, scene, WIDTH, HEIGHT);
      await checkDrawn();
      await page.screenshot({ path: path.join(dir, `${scene}-${theme}.png`) });
      if (theme === "midnight") transcribeGeometry[scene] = await transcribeGeometryOf(page);
      console.log(`today's Transcribe a file, ${scene}, ${theme}: ${WIDTH} x ${HEIGHT} at ${SCALE * 100}%`);
    }
  }
  writeFileSync(path.join(dir, "geometry.json"), JSON.stringify(transcribeGeometry, null, 2));
}
// With --microphone (described at the top). Also passed at 125 percent
// beside --only-history (today-baseline.ps1), so the page's look compares
// its boxes at 125 percent too.
await capturePage("microphone", MICROPHONE, captureMicrophone);

async function captureMicrophone(dir) {
  const micGeometry = {};
  // The window sizes of the comparisons' compact and narrow scenes are not
  // this run's: the 150 percent run is the Compact size already.
  const scenes = microphone.SCENES.map((s) => s.name).filter((s) => s !== "compact" && s !== "narrow");
  for (const theme of ["midnight", "daylight"]) {
    for (const scene of scenes) {
      await reload({ theme, customTheme: CUSTOM, developer: false, status: "Idle", realShell: true, ...microphone.scenarioFor(scene) });
      await microphone.stage(page, scene, WIDTH, HEIGHT);
      await checkDrawn();
      await page.screenshot({ path: path.join(dir, `${scene}-${theme}.png`) });
      if (theme === "midnight") micGeometry[scene] = await microphone.geometry(page);
      console.log(`today's Microphone, ${scene}, ${theme}: ${WIDTH} x ${HEIGHT} at ${SCALE * 100}%`);
    }
  }
  writeFileSync(path.join(dir, "geometry.json"), JSON.stringify(micGeometry, null, 2));
}

// With --developer, the Developer page in each scene of developer-scenes.mjs:
//
//   <out>/developer/<scene>-<theme>.png   default-midnight, default-daylight,
//                                         loaded-midnight, stable-midnight;
//   <out>/developer/geometry.json         where the page's parts are, in CSS
//                                         pixels, by scene.
await capturePage("developer", DEVELOPER, captureDeveloper);

async function captureDeveloper(dir) {
  const developerGeometry = {};
  for (const { scene, themes, appName } of DEVELOPER_SCENES) {
    for (const theme of themes) {
      await reload({ theme, customTheme: CUSTOM, developer: true, appName, status: "Idle", realShell: true });
      await stageDeveloper(page, scene, WIDTH, HEIGHT);
      await checkDrawn();
      await page.screenshot({ path: path.join(dir, `${scene}-${theme}.png`) });
      if (theme === "midnight") developerGeometry[scene] = await developerGeometryOf(page);
      console.log(`today's Developer, ${scene}, ${theme}: ${WIDTH} x ${HEIGHT} at ${SCALE * 100}%`);
    }
  }
  writeFileSync(path.join(dir, "geometry.json"), JSON.stringify(developerGeometry, null, 2));
}

// With --hotkeys, the Hotkeys page as it opens, in Midnight and Daylight:
//
//   <out>/hotkeys/<scene>-<theme>.png   default-midnight, default-daylight;
//   <out>/hotkeys/geometry.json         where the page's parts are, in CSS
//                                       pixels, by scene.
// Passed at every scale, 125 percent beside --only-history (today-baseline.ps1).
await capturePage("hotkeys", HOTKEYS, captureHotkeys);

async function captureHotkeys(dir) {
  const hotkeysGeometry = {};
  for (const { scene, themes } of HOTKEYS_SCENES) {
    for (const theme of themes) {
      await reload({ theme, customTheme: CUSTOM, developer: false, status: "Idle", realShell: true });
      await stageHotkeys(page, WIDTH, HEIGHT);
      await checkDrawn();
      await page.screenshot({ path: path.join(dir, `${scene}-${theme}.png`) });
      if (theme === "midnight") hotkeysGeometry[scene] = await hotkeysGeometryOf(page);
      console.log(`today's Hotkeys, ${scene}, ${theme}: ${WIDTH} x ${HEIGHT} at ${SCALE * 100}%`);
    }
  }
  writeFileSync(path.join(dir, "geometry.json"), JSON.stringify(hotkeysGeometry, null, 2));
}

// With --dictation-page (described at the top), at 100, 125 and 150 percent.
await capturePage("dictation_page", DICTATION_PAGE, (dir) =>
  captureDictationPage({
    page,
    dir,
    width: WIDTH,
    height: HEIGHT,
    scale: SCALE,
    load: (theme) => reload({ theme, customTheme: CUSTOM, developer: false, status: "Idle", realShell: true }),
    check: checkDrawn,
  }),
);

// With --local-ai, the Local AI page in each scene today's fixture IPC can
// show (local_ai-scenes.mjs), in Midnight and Daylight:
//
//   <out>/local_ai/<scene>-<theme>.png   on, off, connected, down;
//   <out>/local_ai/geometry.json         each scene's boxes in CSS pixels,
//                                        by the names of local_ai-scenes.mjs
//                                        BOXES, and how many it counts.
// Passed at 100, 125 and 150 percent (today-baseline.ps1).
await capturePage("local_ai", LOCAL_AI, captureLocalAi);

async function captureLocalAi(dir) {
  const localAiGeometry = {};
  for (const scene of LOCAL_AI_SCENES) {
    for (const theme of ["midnight", "daylight"]) {
      await reload({ theme, customTheme: CUSTOM, developer: false, status: "Idle", realShell: true, ...scene.scenario });
      await stageLocalAi(page, scene, WIDTH, HEIGHT);
      await checkDrawn();
      await page.screenshot({ path: path.join(dir, `${scene.scene}-${theme}.png`) });
      if (theme === "midnight") localAiGeometry[scene.scene] = await localAiGeometryOf(page, scene.scene);
      console.log(`today's Local AI, ${scene.scene}, ${theme}: ${WIDTH} x ${HEIGHT} at ${SCALE * 100}%`);
    }
  }
  writeFileSync(path.join(dir, "geometry.json"), JSON.stringify(localAiGeometry, null, 2));
}
await browser.close().catch(() => {});
