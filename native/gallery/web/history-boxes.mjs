// The History page box by box, today's beside the native one, at 100, 125
// and 150 percent: today's frontend in headless Chromium (its own Vite, the
// fixture IPC fed the native fixtures' transcripts, Inter, the window sizes
// the Windows look uses) and the native page's boxes as
// native/tests/history_pictures.rs writes them (`SCRIBE_HISTORY_PICTURES`:
// filled-geometry-<percent>.json). Every box in device pixels, and how far
// apart: a page fits today's when each edge is within one device pixel.
//
// Usage: node history-boxes.mjs --fixtures <file> --native <folder>
//          --out <file.json> [--port 5198]
import { readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { serve, launch } from "./frontend.mjs";
import { stage, geometry } from "./history-scenes.mjs";

const args = process.argv.slice(2);
const arg = (flag) => (args.includes(flag) ? args[args.indexOf(flag) + 1] : undefined);
const FIXTURES = arg("--fixtures");
const NATIVE = arg("--native");
const OUT = arg("--out");
const PORT = Number(arg("--port") ?? 5198);
if (!FIXTURES || !NATIVE || !OUT) throw new Error("usage: node history-boxes.mjs --fixtures <file> --native <folder> --out <file.json>");
const here = path.dirname(fileURLToPath(import.meta.url));
const MOCK = readFileSync(path.join(here, "mock-ipc.js"), "utf8");
const INTER = readFileSync(path.join(here, "../fonts/Inter-VariableFont.ttf")).toString("base64");
const fixtures = JSON.parse(readFileSync(FIXTURES, "utf8"));

// The scales and the window sizes the Windows look uses at each.
export const SCALES = [
  [100, 1, 1120, 760],
  [125, 1.25, 1120, 760],
  [150, 1.5, 960, 660],
];

// Today's box (from `geometry`) and the native one (by the name
// `write_geometry` gives it) for each part.
export function pairs(g, n) {
  // The page's search field (the sidebar's settings search is one too).
  const search = Object.entries(n).find(([k, b]) => k.startsWith("SearchField") && b[0] > 190)?.[1];
  return {
    tabStrip: [g.tabs, n["Tabs 0"]],
    tab: [g.tab, n["Dictations (Tab)"]],
    toolbarCard: [g.toolbar, n["Panel 0"]],
    searchField: [g.search, search],
    clearAll: [g.clear, n["Clear all (Button)"]],
    settings: [g.settings, n["Settings (Button)"]],
    from: [g.filters?.[0], n["DateFilter 0"]],
    to: [g.filters?.[1], n["DateFilter 1"]],
    sort: [g.filters?.[2], n["SortField 0"]],
    sortSelect: [g.sortSelect, n["Sort transcripts (Combobox)"]],
    combine: [g.combine, n["Combine (0) (Button)"]],
    archiveCard: [g.archive, n["Panel 1"]],
    selectAll: [g.selectAll, n["SelectAll 0"]],
    list: [g.list, n["Transcript archive (List)"]],
    firstRow: [g.rows?.[0], n["row 0"]],
    secondRow: [g.rows?.[1], n["row 1"]],
    previous: [g.previous, n["Previous (Button)"]],
  };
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
    const context = await browser.newContext({ viewport: { width, height }, deviceScaleFactor: scale, timezoneId: "UTC", locale: "en-US" });
    const page = await context.newPage();
    const scenario = { theme: "midnight", developer: false, status: "Idle", historyTranscripts: fixtures.filled };
    await page.addInitScript({ content: `window.__SCRIBE_SCENARIO=${JSON.stringify(scenario)};\n${MOCK}` });
    await page.goto(`http://127.0.0.1:${PORT}/`);
    await page.addStyleTag({ content: `@font-face { font-family: Inter; src: url(data:font/ttf;base64,${INTER}) format("truetype"); font-weight: 100 900; }` });
    await page.evaluate(() => document.fonts.ready);
    await page.locator("nav.nav-list button.nav-item").first().waitFor({ timeout: 30000 });
    await stage(page, "filled", width, height);
    const g = await geometry(page);
    await context.close();
    const n = JSON.parse(readFileSync(path.join(NATIVE, `filled-geometry-${percent}.json`), "utf8"));
    const rows = {};
    let worst = 0;
    for (const [part, [t, nb]] of Object.entries(pairs(g, n))) {
      const d = apart(t, nb, scale);
      rows[part] = { today: t, native: nb, deviceApart: d };
      if (d) worst = Math.max(worst, ...d.map(Math.abs));
      console.log(`${percent}% ${part.padEnd(12)} today ${JSON.stringify(t)} native ${JSON.stringify(nb)} apart (device px: left, top, right, bottom) ${JSON.stringify(d)}`);
    }
    report[percent] = { worstDevicePx: worst, parts: rows };
    console.log(`${percent}%: worst edge ${worst} device px`);
  }
  writeFileSync(OUT, JSON.stringify(report, null, 2));
} finally {
  await browser.close();
  vite.kill();
}
