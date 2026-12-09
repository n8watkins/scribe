// The About page box by box, today's beside the native one, at 100, 125 and
// 150 percent, each tab: today's frontend in headless Chromium (its own
// Vite, the fixture IPC, Inter, the window sizes the Windows look uses) and
// the native page's boxes as native/tests/about_pictures.rs writes them
// (`SCRIBE_ABOUT_PICTURES`: <tab>-geometry-<percent>.json). Every box in
// device pixels, and how far apart: a page fits today's when each edge is
// within one device pixel. The Slint attribution, which today's page has
// not, is left out.
//
// Usage: node about-boxes.mjs --native <folder> --out <file.json> [--port 4350]
import { readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { serve, launch } from "./frontend.mjs";
import { SCENES, stage, geometry } from "./about-scenes.mjs";

const args = process.argv.slice(2);
const arg = (flag) => (args.includes(flag) ? args[args.indexOf(flag) + 1] : undefined);
const NATIVE = arg("--native");
const OUT = arg("--out");
const PORT = Number(arg("--port") ?? 4350);
if (!NATIVE || !OUT) throw new Error("usage: node about-boxes.mjs --native <folder> --out <file.json>");
const here = path.dirname(fileURLToPath(import.meta.url));
const MOCK = readFileSync(path.join(here, "mock-ipc.js"), "utf8");
const INTER = readFileSync(path.join(here, "../fonts/Inter-VariableFont.ttf")).toString("base64");

// The scales and the window sizes the Windows look uses at each.
export const SCALES = [
  [100, 1, 1120, 760],
  [125, 1.25, 1120, 760],
  [150, 1.5, 960, 660],
];

const TABS = ["App details", "Release notes", "What Scribe does", "Setup"];
const CARDS = { details: "DetailsCard 0", releases: "ReleasesCard 0", features: "FeaturesCard 0", setup: "SetupCard 0" };

// Today's box (from `geometry`) and the native one (by the name
// `write_geometry` gives it) for each part of `scene`.
export function pairs(scene, g, n) {
  const out = { tabStrip: [g.tabs, n["Tabs 0"]], card: [g.card, n[CARDS[scene]]] };
  TABS.forEach((name, i) => (out[`tab ${name}`] = [g.tabList?.[i], n[`${name} (Tab)`]]));
  if (scene !== "releases") out.lead = [g.lead, n["Lead 0"]];
  if (scene === "details") {
    (g.blocks ?? []).forEach((b, i) => (out[`block ${i}`] = [b, n[`Block ${i}`]]));
    out.openGeneral = [g.buttons?.[0], n["Open General (Button)"]];
    out.copyDiagnostics = [g.buttons?.[1], n["Copy diagnostics (Button)"]];
  }
  if (scene === "releases") {
    out.list = [g.releaseList, n["ReleaseList 0"]];
    (g.releases ?? []).forEach((b, i) => (out[`release ${i}`] = [b, n[`ReleaseItem ${i}`]]));
    out.releasesOnGitHub = [g.releasesAll, n["Releases on GitHub (Button)"]];
  }
  if (scene === "features") (g.features ?? []).forEach((b, i) => (out[`feature ${i}`] = [b, n[`FeatureCard ${i}`]]));
  if (scene === "setup") {
    (g.steps ?? []).forEach((b, i) => (out[`step ${i}`] = [b, n[`Step ${i}`]]));
    ["Open Models and language", "Open Microphone", "Open Hotkeys"].forEach((name, i) => (out[name] = [g.buttons?.[i], n[`${name} (Button)`]]));
  }
  return out;
}

// How far apart two boxes are, edge by edge, in device pixels.
export function apart(t, n, scale) {
  if (!t || !n) return null;
  const edges = (b) => [b[0], b[1], b[0] + b[2], b[1] + b[3]];
  const [a, b] = [edges(t), edges(n)];
  return a.map((v, i) => Math.round((b[i] - v) * scale * 100) / 100);
}

const vite = await serve(PORT);
const browser = await launch();
const report = {};
try {
  for (const [percent, scale, width, height] of SCALES) {
    for (const scene of SCENES) {
      const context = await browser.newContext({ viewport: { width, height }, deviceScaleFactor: scale, timezoneId: "UTC", locale: "en-US" });
      const page = await context.newPage();
      const scenario = { theme: "midnight", developer: false, status: "Idle" };
      await page.addInitScript({ content: `window.__SCRIBE_SCENARIO=${JSON.stringify(scenario)};\n${MOCK}` });
      await page.goto(`http://127.0.0.1:${PORT}/`);
      await page.addStyleTag({ content: `@font-face { font-family: Inter; src: url(data:font/ttf;base64,${INTER}) format("truetype"); font-weight: 100 900; }` });
      await page.evaluate(() => document.fonts.ready);
      await page.locator("nav.nav-list button.nav-item").first().waitFor({ timeout: 30000 });
      await stage(page, scene, width, height);
      const g = await geometry(page);
      await context.close();
      const n = JSON.parse(readFileSync(path.join(NATIVE, `${scene}-geometry-${percent}.json`), "utf8"));
      const rows = {};
      let worst = 0;
      let worstPart = "";
      const missing = [];
      const excused = [];
      const list = g.releaseList;
      for (const [part, [t, nb]] of Object.entries(pairs(scene, g, n))) {
        // The native list builds only the releases in its view; today's
        // page gives its first three whatever the list shows.
        if (!nb && t && part.startsWith("release ") && list && t[1] + t[3] > list[1] + list[3]) {
          excused.push(`${part} (past the list's bottom; the native list builds only the releases in view)`);
          continue;
        }
        const d = apart(t, nb, scale);
        rows[part] = { today: t, native: nb, deviceApart: d };
        if (!d) missing.push(part);
        else {
          const m = Math.max(...d.map(Math.abs));
          if (m > worst) [worst, worstPart] = [m, part];
        }
        if (d && Math.max(...d.map(Math.abs)) > 1) console.log(`${percent}% ${scene} ${part}: today ${JSON.stringify(t)} native ${JSON.stringify(nb)} apart ${JSON.stringify(d)}`);
      }
      const compared = Object.keys(rows).length - missing.length;
      report[`${scene}-${percent}`] = { worstDevicePx: worst, worstPart, compared, missing, excused, parts: rows };
      console.log(`${percent}% ${scene}: worst edge ${worst} device px (${worstPart}), ${compared} boxes compared${excused.length ? `; excused: ${excused.join(", ")}` : ""}${missing.length ? `; not measured: ${missing.join(", ")}` : ""}`);
    }
  }
  writeFileSync(OUT, JSON.stringify(report, null, 2));
} finally {
  await browser.close();
  vite.kill();
}
