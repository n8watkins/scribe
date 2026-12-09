// The General page box by box, today's beside the native one, in every
// scene at 100, 125 and 150 percent: today's frontend in headless Chromium
// (its own Vite, the fixture IPC, Inter, the window sizes the Windows look
// uses, the display's scale forced as WebView2 has it) and the native page's boxes as native/tests/general_pictures.rs
// writes them (`SCRIBE_GENERAL_PICTURES`: <scene>-geometry-<percent>.json).
// Every box in device pixels, and how far apart: a page fits today's when
// each edge is within one device pixel.
//
// Usage: node general-boxes.mjs --states <update-states.json>
//          --native <folder> --out <file.json> [--port 5199]
import { readFileSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { serve } from "./frontend.mjs";
import { SCENES, EXPECTED, sizeOf, scenarioFor, stage, geometry, pairs, leftOut, apart } from "./general-scenes.mjs";

const args = process.argv.slice(2);
const arg = (flag) => (args.includes(flag) ? args[args.indexOf(flag) + 1] : undefined);
const STATES = arg("--states");
const NATIVE = arg("--native");
const OUT = arg("--out");
const PORT = Number(arg("--port") ?? 5199);
if (!STATES || !NATIVE || !OUT) throw new Error("usage: node general-boxes.mjs --states <file> --native <folder> --out <file.json>");
const here = path.dirname(fileURLToPath(import.meta.url));
const MOCK = readFileSync(path.join(here, "mock-ipc.js"), "utf8");
const INTER = readFileSync(path.join(here, "../fonts/Inter-VariableFont.ttf")).toString("base64");
const states = JSON.parse(readFileSync(STATES, "utf8"));

// The scales and the window sizes the Windows look uses at each.
const SCALES = [
  [100, 1, 1120, 760],
  [125, 1.25, 1120, 760],
  [150, 1.5, 960, 660],
];

// Chromium told its display's scale, as WebView2 is on a display set to it
// (today-baseline.ps1): only then does it lay a 1 px border out as one whole
// device pixel, as today's window does. A scale emulated per page
// (`deviceScaleFactor`) keeps the border at 1 CSS px.
const { chromium } = createRequire(import.meta.url)(process.env.PLAYWRIGHT ?? "/home/natkins/.npm-global/lib/node_modules/playwright");
const launchAt = (scale, width, height) =>
  chromium.launch({
    headless: true,
    args: ["--mute-audio", "--font-render-hinting=none", "--disable-lcd-text", `--force-device-scale-factor=${scale}`, `--window-size=${width},${height}`],
    ignoreDefaultArgs: ["--hide-scrollbars"],
  });

const vite = await serve(PORT);
const report = {};
let worstOfAll = 0;
try {
  for (const [percent, scale, lookWidth, lookHeight] of SCALES) {
    for (const scene of SCENES) {
      const [width, height] = sizeOf(scene, lookWidth, lookHeight);
      const browser = await launchAt(scale, width, height);
      const context = await browser.newContext({ viewport: null, timezoneId: "UTC", locale: "en-US" });
      const page = await context.newPage();
      const scenario = { theme: "midnight", developer: false, status: "Idle", ...scenarioFor(scene, states) };
      await page.addInitScript({ content: `window.__SCRIBE_SCENARIO=${JSON.stringify(scenario)};\n${MOCK}` });
      await page.goto(`http://127.0.0.1:${PORT}/`);
      await page.addStyleTag({ content: `@font-face { font-family: Inter; src: url(data:font/ttf;base64,${INTER}) format("truetype"); font-weight: 100 900; }` });
      await page.evaluate(() => document.fonts.ready);
      await page.locator("nav.nav-list button.nav-item").first().waitFor({ timeout: 30000 });
      await stage(page, scene, width, height);
      const drawn = await page.evaluate(() => [window.devicePixelRatio, window.innerWidth, window.innerHeight]);
      if (Math.abs(drawn[0] - scale) > 0.001 || drawn[1] !== width || drawn[2] !== height) {
        throw new Error(`The page is ${drawn[1]} x ${drawn[2]} at ${drawn[0] * 100}%, not ${width} x ${height} at ${percent}%`);
      }
      const g = await geometry(page);
      if (args.includes("--shots")) await page.screenshot({ path: path.join(path.dirname(OUT), `today-${scene}-${percent}.png`) });
      await browser.close();
      const n = JSON.parse(readFileSync(path.join(NATIVE, `${scene}-geometry-${percent}.json`), "utf8"));
      const rows = {};
      let worst = 0;
      for (const [part, [t, nb]] of Object.entries(pairs(g, n))) {
        const d = apart(t, nb, scale);
        rows[part] = { today: t, native: nb ?? null, deviceApart: d };
        if (d) worst = Math.max(worst, ...d.map(Math.abs));
        else worst = Infinity;
        console.log(`${percent}% ${scene.padEnd(8)} ${part.padEnd(36)} today ${JSON.stringify(t)} native ${JSON.stringify(nb ?? null)} apart ${JSON.stringify(d)}`);
      }
      const compared = Object.keys(rows).length;
      // Fewer or more boxes than the scene shows: not a measurement to trust.
      if (compared !== EXPECTED[scene]) worst = Infinity;
      report[`${scene}-${percent}`] = { worstDevicePx: worst, compared, expected: EXPECTED[scene], leftOut: leftOut(g), parts: rows };
      worstOfAll = Math.max(worstOfAll, worst);
      console.log(`${percent}% ${scene}: ${compared} of ${EXPECTED[scene]} boxes, worst edge ${worst} device px; left out: ${leftOut(g).join("; ")}`);
    }
  }
  writeFileSync(OUT, JSON.stringify(report, null, 2));
  console.log(`worst edge of all: ${worstOfAll} device px`);
} finally {
  vite.kill();
}
