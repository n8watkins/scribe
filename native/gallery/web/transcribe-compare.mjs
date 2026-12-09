// Today's Transcribe a file page beside the native page's golden pictures
// (native/tests/transcribe-goldens), in headless Chromium on Linux: today's
// frontend served by its own Vite, fed the native fixture's invented file
// (transcribe-scenes.mjs), drawn in the bundled Inter at 1120 x 760 (the
// `compact` scene at 960 x 660), and each pair side by side with the pixels
// that differ in red, with the share that differs per region. A comparison,
// not a gate.
//
// With --native <folder> (the boxes `tests/transcribe_pictures.rs` writes
// when SCRIBE_TRANSCRIBE_PICTURES names a folder), each box's edges apart,
// native less today's, in CSS pixels.
//
// Usage: node transcribe-compare.mjs --out <folder> [--port 4371] [--native <folder>]
import { mkdirSync, readFileSync, writeFileSync, existsSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { serve, launch } from "./frontend.mjs";
import { SCENES, scenario, stage, geometry } from "./transcribe-scenes.mjs";

const args = process.argv.slice(2);
const arg = (flag) => (args.includes(flag) ? args[args.indexOf(flag) + 1] : undefined);
const OUT = arg("--out");
const PORT = Number(arg("--port") ?? 4371);
const NATIVE = arg("--native");
if (!OUT) throw new Error("usage: node transcribe-compare.mjs --out <folder> [--port 4371] [--native <folder>]");
const here = path.dirname(fileURLToPath(import.meta.url));
const MOCK = readFileSync(path.join(here, "mock-ipc.js"), "utf8");
const INTER = readFileSync(path.join(here, "../fonts/Inter-VariableFont.ttf")).toString("base64");
const GOLDENS = path.resolve(here, "../../tests/transcribe-goldens");
mkdirSync(path.join(OUT, "today"), { recursive: true });
mkdirSync(path.join(OUT, "side-by-side"), { recursive: true });

// The golden pictures' scenes: today's scenes, and `compact` (`done` in the
// Compact window).
const COMPARE = [
  ...SCENES.map(({ scene, themes }) => ({ scene, stageAs: scene, themes, size: [1120, 760] })),
  { scene: "compact", stageAs: "done", themes: ["midnight", "daylight"], size: [960, 660] },
];

async function capture(browser, theme, stageAs, [width, height], file) {
  const context = await browser.newContext({ viewport: { width, height }, deviceScaleFactor: 1, locale: "en-US" });
  try {
    const page = await context.newPage();
    page.on("pageerror", (e) => console.error("page error:", e.message));
    const s = { theme, developer: false, status: "Idle", ...scenario(stageAs) };
    await page.addInitScript({ content: `window.__SCRIBE_SCENARIO=${JSON.stringify(s)};\n${MOCK}` });
    await page.goto(`http://127.0.0.1:${PORT}/`);
    await page.addStyleTag({
      content: `@font-face { font-family: Inter; src: url(data:font/ttf;base64,${INTER}) format("truetype"); font-weight: 100 900; }`,
    });
    await page.evaluate(() => document.fonts.ready);
    await page.locator("nav.nav-list button.nav-item").first().waitFor({ timeout: 30000 });
    await stage(page, stageAs, width, height);
    await page.screenshot({ path: file });
    return await geometry(page);
  } finally {
    await context.close();
  }
}

async function compare(page, todayFile, nativeFile, boxes) {
  return page.evaluate(
    async ([a, b, boxes]) => {
      const load = async (src) => {
        const img = new Image();
        img.src = src;
        await img.decode();
        return img;
      };
      const [wa, sb] = [await load(a), await load(b)];
      const w = Math.max(wa.width, sb.width);
      const h = Math.max(wa.height, sb.height);
      const read = (img) => {
        const t = document.createElement("canvas");
        t.width = w;
        t.height = h;
        const x = t.getContext("2d");
        x.drawImage(img, 0, 0);
        return x.getImageData(0, 0, w, h).data;
      };
      const [da, db] = [read(wa), read(sb)];
      const off = (i) => Math.abs(da[i] - db[i]) > 24 || Math.abs(da[i + 1] - db[i + 1]) > 24 || Math.abs(da[i + 2] - db[i + 2]) > 24;
      const shares = {};
      for (const [name, [bx, by, bw, bh]] of Object.entries(boxes)) {
        let n = 0;
        let total = 0;
        for (let y = Math.max(0, Math.floor(by)); y < Math.min(h, Math.ceil(by + bh)); y++) {
          for (let x = Math.max(0, Math.floor(bx)); x < Math.min(w, Math.ceil(bx + bw)); x++) {
            total++;
            if (off((y * w + x) * 4)) n++;
          }
        }
        shares[name] = total ? Math.round((n / total) * 10000) / 100 : null;
      }
      const gap = 12;
      const c = document.createElement("canvas");
      c.width = w * 3 + gap * 2;
      c.height = h + 20;
      const g = c.getContext("2d");
      g.fillStyle = "#808080";
      g.fillRect(0, 0, c.width, c.height);
      g.font = "12px sans-serif";
      g.fillStyle = "#fff";
      g.fillText("Today", 2, 13);
      g.fillText("Native", w + gap + 2, 13);
      g.fillText("Where they differ", 2 * (w + gap) + 2, 13);
      g.drawImage(wa, 0, 20);
      g.drawImage(sb, w + gap, 20);
      const out = g.createImageData(w, h);
      for (let i = 0; i < da.length; i += 4) {
        const o = off(i);
        out.data[i] = o ? 255 : da[i] / 3 + 100;
        out.data[i + 1] = o ? 0 : da[i + 1] / 3 + 100;
        out.data[i + 2] = o ? 0 : da[i + 2] / 3 + 100;
        out.data[i + 3] = 255;
      }
      g.putImageData(out, 2 * (w + gap), 20);
      return { shares, picture: c.toDataURL("image/png") };
    },
    [`data:image/png;base64,${readFileSync(todayFile).toString("base64")}`, `data:image/png;base64,${readFileSync(nativeFile).toString("base64")}`, boxes],
  );
}

// Each box's edges apart (native less today's), in CSS pixels.
function boxesApart(today, native) {
  const out = {};
  let worst = 0;
  const missing = [];
  for (const [name, tb] of Object.entries(today)) {
    const nb = native[name];
    if (!tb && !nb) continue;
    if (!tb || !nb) {
      missing.push(name);
      continue;
    }
    const ne = [nb[0], nb[1], nb[0] + nb[2], nb[1] + nb[3]];
    const te = [tb[0], tb[1], tb[0] + tb[2], tb[1] + tb[3]];
    const apart = ne.map((v, i) => Math.round((v - te[i]) * 100) / 100);
    for (const a of apart) worst = Math.max(worst, Math.abs(a));
    out[name] = { native: nb, today: tb, apart };
  }
  return { worst, missing, boxes: out };
}

const vite = await serve(PORT);
const browser = await launch();
try {
  const compose = await browser.newPage();
  const report = {};
  const failures = [];
  for (const { scene, stageAs, themes, size } of COMPARE) {
    report[scene] = {};
    for (const theme of themes) {
      const today = path.join(OUT, "today", `${scene}-${theme}.png`);
      const native = path.join(GOLDENS, `${scene}-${theme}.png`);
      let g;
      try {
        g = await capture(browser, theme, stageAs, size, today);
      } catch (error) {
        failures.push(`${scene} ${theme}: ${error.message}`);
        continue;
      }
      if (!existsSync(native)) {
        failures.push(`${scene} ${theme}: no native picture at ${native}`);
        continue;
      }
      const regions = { whole: [0, 0, size[0], size[1]], ...(g && g.card ? { card: g.card } : {}) };
      const r = await compare(compose, today, native, regions);
      writeFileSync(path.join(OUT, "side-by-side", `${scene}-${theme}.png`), Buffer.from(r.picture.split(",")[1], "base64"));
      const entry = { shares: r.shares, geometry: theme === "daylight" ? undefined : g };
      const nativeGeometry = NATIVE && path.join(NATIVE, `${scene}-geometry.json`);
      if (theme !== "daylight" && nativeGeometry && existsSync(nativeGeometry)) {
        entry.boxes = boxesApart(g, JSON.parse(readFileSync(nativeGeometry, "utf8")));
        console.log(`${scene}: boxes within ${entry.boxes.worst} px${entry.boxes.missing.length ? `; not measured: ${entry.boxes.missing.join(", ")}` : ""}`);
      }
      report[scene][theme] = entry;
      console.log(`${scene} ${theme}: ${Object.entries(r.shares).map(([k, v]) => `${k} ${v}%`).join(", ")}`);
    }
  }
  writeFileSync(path.join(OUT, "report.json"), JSON.stringify({ failures, report }, null, 2));
  if (failures.length) {
    console.error(failures.join("\n"));
    process.exitCode = 1;
  }
} finally {
  await browser.close();
  vite.kill();
}
