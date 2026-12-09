// The release notes word by word, today's beside the native ones, at 100,
// 125 and 150 percent: today's Updates card in headless Chromium (its own
// Vite, the fixture IPC fed the scene's engine state, Inter, today's default
// window of 1120 x 760 CSS pixels, where the card is 445 wide) with the
// notes box let out to hold every line, and the native card's boxes as
// `native/tests/update_pictures.rs` writes them (`SCRIBE_NOTES_BOXES`:
// <scene>-<percent>.json). For every run of every word: where its text
// starts and the top of its line box; for every line of notes (a heading, a
// list item, a paragraph): its box; and the notes box. All in device pixels,
// and how far apart: the notes fit today's when each is within one device
// pixel. Headless Chromium draws a 1 px border as 1 CSS px at every scale
// (WebView2, like the shell, draws one device pixel: `Theme.hairline`), so
// the native boxes are measured with borders of one logical pixel too.
//
// Usage: node notes-boxes.mjs --scenes <scenes.json> --native <folder>
//          --out <file.json> [--port 5199]
// (scenes.json: `SCRIBE_UPDATE_SCENES=<file> cargo test --test update_pictures`.)
import { readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { serve, launch, nav } from "./frontend.mjs";

const args = process.argv.slice(2);
const arg = (flag) => (args.includes(flag) ? args[args.indexOf(flag) + 1] : undefined);
const SCENES = arg("--scenes");
const NATIVE = arg("--native");
const OUT = arg("--out");
const PORT = Number(arg("--port") ?? 5199);
if (!SCENES || !NATIVE || !OUT) throw new Error("usage: node notes-boxes.mjs --scenes <scenes.json> --native <folder> --out <file.json>");
const here = path.dirname(fileURLToPath(import.meta.url));
const MOCK = readFileSync(path.join(here, "mock-ipc.js"), "utf8");
const INTER = readFileSync(path.join(here, "../fonts/Inter-VariableFont.ttf")).toString("base64");
const NAMES = ["panel-available", "panel-notes-rich", "panel-notes-long", "panel-notes-paragraph"];
const SCALES = [1, 1.25, 1.5];
// Inter's and DejaVu Sans Mono's ascent and descent, as the native pictures
// set them (`tests/update_pictures.rs`).
const FONT = { ascent: 1984 / 2048, descent: 494 / 2048 };
const MONO = { ascent: 1901 / 2048, descent: 483 / 2048 };

/** Chromium's baseline in a line box (`Theme.css-baseline`). */
function cssBaseline(size, line) {
  const a = Math.round(size * FONT.ascent);
  const d = Math.round(size * FONT.descent);
  return Math.floor((line - a - d) / 2) + a;
}

async function open(browser, scene, scale) {
  const context = await browser.newContext({ viewport: { width: 1120, height: 760 }, deviceScaleFactor: scale, locale: "en-US", timezoneId: "UTC" });
  const page = await context.newPage();
  page.on("pageerror", (e) => console.error("page error:", e.message));
  const snap = scene.state.snapshot;
  const feed = `(() => { const internals = window.__TAURI_INTERNALS__; const orig = internals.invoke;
internals.invoke = async (cmd, a) => { if (cmd === "update_state") return ${JSON.stringify(snap)}; if (cmd === "whats_new_pending") return null;
if (cmd === "get_settings") return { ...(await orig(cmd, a)), ...${JSON.stringify(scene.state.settings)} }; return orig(cmd, a); }; })();`;
  await page.addInitScript({ content: `window.__SCRIBE_SCENARIO=${JSON.stringify({ theme: "midnight" })};\n${MOCK}\n${feed}` });
  await page.goto(`http://127.0.0.1:${PORT}/`);
  await page.addStyleTag({ content: `@font-face { font-family: Inter; src: url(data:font/ttf;base64,${INTER}) format("truetype"); font-weight: 100 900; }
.update-notes { max-height: none !important; }` });
  await page.evaluate(() => document.fonts.ready);
  await page.waitForTimeout(700);
  await nav(page, "General");
  await page.locator(".update-notes").first().waitFor({ timeout: 5000 });
  return page;
}

/** Today's boxes for the native runs, found by their text in order. */
async function todays(page, runs) {
  return page.evaluate((runs) => {
    const root = document.querySelector(".update-notes");
    const o = root.getBoundingClientRect();
    const rel = (r) => [r.left - o.left, r.top - o.top, r.width, r.height];
    // Every character that is not white space, with its text node.
    const chars = [];
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    for (let n = walker.nextNode(); n; n = walker.nextNode()) {
      for (let i = 0; i < n.textContent.length; i++) {
        if (!/\s/.test(n.textContent[i])) chars.push({ c: n.textContent[i].toLowerCase(), n, i });
      }
    }
    let at = 0;
    const found = runs.map((run) => {
      const want = [...run.text.replace(/\s+/g, "").toLowerCase()];
      if (!want.length) return null;
      for (let s = at; s + want.length <= chars.length; s++) {
        if (want.every((c, k) => chars[s + k].c === c)) {
          const a = chars[s];
          const b = chars[s + want.length - 1];
          const range = document.createRange();
          range.setStart(a.n, a.i);
          range.setEnd(b.n, b.i + 1);
          at = s + want.length;
          const el = a.n.parentElement;
          const block = el.closest("h4, li, p");
          return { rect: rel(range.getClientRects()[0]), size: parseFloat(getComputedStyle(el).fontSize), block: parseFloat(getComputedStyle(block).fontSize), mono: el.closest("code") !== null };
        }
      }
      return { missing: true };
    });
    const blocks = [...root.querySelectorAll(".release-notes > h4, .release-notes > p, .release-notes li")].map((e) => rel(e.getBoundingClientRect()));
    return { box: [0, 0, o.width, o.height], blocks, found };
  }, runs);
}

const scenes = JSON.parse(readFileSync(SCENES, "utf8"));
const vite = await serve(PORT);
const browser = await launch();
const report = { worstDevicePx: 0, parts: {} };
try {
  for (const name of NAMES) {
    const scene = scenes.find((s) => s.name === name);
    if (!scene) throw new Error(`no scene ${name} in ${SCENES}`);
    for (const scale of SCALES) {
      const percent = Math.round(scale * 100);
      const native = JSON.parse(readFileSync(path.join(NATIVE, `${name}-${percent}.json`), "utf8"));
      const page = await open(browser, scene, scale);
      const web = await todays(page, native.runs);
      await page.context().close();
      const apart = (a, b) => Math.round(Math.abs(a - b) * scale * 100) / 100;
      const part = { box: { native: native.box, today: web.box, apart: [apart(native.box[2], web.box[2]), apart(native.box[3], web.box[3])] }, lines: [], runs: [], missing: [] };
      native.flows.forEach((f, i) => {
        const t = web.blocks[i];
        if (!t) return part.missing.push(`line ${i}`);
        part.lines.push({ native: f, today: t, apart: f.map((v, k) => apart(v, t[k])) });
      });
      if (native.flows.length !== web.blocks.length) part.missing.push(`${native.flows.length} lines native, ${web.blocks.length} today`);
      native.runs.forEach((run, i) => {
        const t = web.found[i];
        if (!t) return;
        if (t.missing) return part.missing.push(run.text);
        const [nx, ny] = run.box;
        // Where the run's text starts: a code piece's text is inside its
        // padding and border.
        const lead = run.kind === "Code" && run.opens ? 6 : 0;
        // The top of the run's line box: today's text box sits at the
        // baseline less the font's rounded ascent.
const ascent = Math.round(t.size * (t.mono ? MONO.ascent : FONT.ascent));
        const top = t.rect[1] + ascent - cssBaseline(t.block, t.block * 1.5);
        part.runs.push({ text: run.text, kind: run.kind, native: [nx + lead, ny], today: [t.rect[0], top], apart: [apart(nx + lead, t.rect[0]), apart(ny, top)] });
      });
      const all = [...part.box.apart, ...part.lines.flatMap((l) => l.apart), ...part.runs.flatMap((r) => r.apart)];
      part.worstDevicePx = Math.max(0, ...all);
      report.worstDevicePx = Math.max(report.worstDevicePx, part.worstDevicePx);
      report.parts[`${name}-${percent}`] = part;
      const worst = part.runs.filter((r) => Math.max(...r.apart) > 1).map((r) => `${r.text} ${r.apart.join("/")}`);
      console.log(`${name} ${percent}%: worst ${part.worstDevicePx} device px; box ${part.box.apart.join("/")}; runs over 1 px: ${worst.length ? worst.join(", ") : "none"}${part.missing.length ? `; missing: ${part.missing.join(", ")}` : ""}`);
    }
  }
} finally {
  await browser.close();
  vite.kill();
}
writeFileSync(OUT, JSON.stringify(report, null, 1));
