// The owner's comparison page: for each control, today's rendering (from
// capture.mjs) beside the kit's (from the gallery), the default theme at
// full size and the other themes as thumbnails, as one self-contained HTML
// file. Also measures each pair: the share of pixels that differ by more
// than 24 of 255 in a channel (the slint trial's measure), where both
// pictures have the same size.
//
// Usage: node compare.mjs --web <folder> --slint <folder> --thumbs-web <folder>
//          --thumbs-slint <folder> --out <file.html> [--report <file.json>]
// The full-size folders hold 2x pictures, the thumbnail folders 1x.
import { readFileSync, writeFileSync, existsSync } from "node:fs";
import path from "node:path";
import { launch } from "./frontend.mjs";
import { CONTROLS } from "./controls.mjs";
import { NOTES, TITLES, ORDER } from "./notes.mjs";

const args = process.argv.slice(2);
const arg = (flag) => (args.includes(flag) ? args[args.indexOf(flag) + 1] : undefined);
const WEB = arg("--web");
const SLINT = arg("--slint");
const TWEB = arg("--thumbs-web");
const TSLINT = arg("--thumbs-slint");
const OUT = arg("--out");
const REPORT = arg("--report");
const THEMES = ["midnight", "ocean", "slate", "emerald", "violet", "daylight", "custom"];
const THEME_NAMES = { midnight: "Midnight", ocean: "Ocean", slate: "Slate", emerald: "Emerald", violet: "Violet", daylight: "Pewter", custom: "Custom" };

const browser = await launch();
const page = await browser.newPage();

// Re-encodes a PNG as lossless WebP (smaller in the page) and, for a pair,
// measures the difference.
async function load(file) {
  if (!file || !existsSync(file)) return null;
  return `data:image/png;base64,${readFileSync(file).toString("base64")}`;
}

async function pair(webFile, slintFile) {
  const [a, b] = [await load(webFile), await load(slintFile)];
  return page.evaluate(async ([a, b]) => {
    const decode = async (src) => {
      if (!src) return null;
      const img = new Image();
      img.src = src;
      await img.decode();
      const c = document.createElement("canvas");
      c.width = img.width;
      c.height = img.height;
      const g = c.getContext("2d");
      g.drawImage(img, 0, 0);
      return { c, w: img.width, h: img.height, data: g.getImageData(0, 0, img.width, img.height).data };
    };
    const [wa, sb] = [await decode(a), await decode(b)];
    const webp = (x) => (x ? x.c.toDataURL("image/webp", 1) : null);
    let diff = null;
    if (wa && sb) {
      const w = Math.min(wa.w, sb.w);
      const h = Math.min(wa.h, sb.h);
      let n = 0;
      for (let y = 0; y < h; y++) {
        for (let x = 0; x < w; x++) {
          const i = (y * wa.w + x) * 4;
          const j = (y * sb.w + x) * 4;
          if (Math.abs(wa.data[i] - sb.data[j]) > 24 || Math.abs(wa.data[i + 1] - sb.data[j + 1]) > 24 || Math.abs(wa.data[i + 2] - sb.data[j + 2]) > 24) n++;
        }
      }
      // Pixels outside the shared area count as different.
      const total = Math.max(wa.w, sb.w) * Math.max(wa.h, sb.h);
      diff = { share: (n + total - w * h) / total, web: [wa.w, wa.h], slint: [sb.w, sb.h] };
    }
    return { web: webp(wa), slint: webp(sb), diff };
  }, [a, b]);
}

const esc = (s) => String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;");
const pct = (d) => (d ? `${(d.share * 100).toFixed(1)}%` : "n/a");
const report = {};
const sections = [];

for (const control of ORDER) {
  const spec = CONTROLS[control];
  const states = spec?.states ?? NOTES[control]?.states ?? [];
  const rows = [];
  report[control] = {};
  for (const state of states) {
    const p = await pair(spec ? path.join(WEB, control, `${state}-midnight.png`) : null, path.join(SLINT, control, `${state}-midnight.png`));
    report[control][state] = { midnight: p.diff };
    const sizeNote = p.diff && (p.diff.web[0] !== p.diff.slint[0] || p.diff.web[1] !== p.diff.slint[1])
      ? ` · sizes ${p.diff.web[0] / 2}x${p.diff.web[1] / 2} and ${p.diff.slint[0] / 2}x${p.diff.slint[1] / 2}`
      : "";
    rows.push(`<div class="pair"><div class="state">${esc(state)}<span>${p.diff ? `${pct(p.diff)} of pixels differ${sizeNote}` : "kit only"}</span></div>
<div class="sides"><figure><figcaption>Today</figcaption>${p.web ? `<img alt="${esc(control)} ${esc(state)}, today" src="${p.web}">` : `<p class="none">${esc(NOTES[control]?.noWeb ?? "Not captured")}</p>`}</figure>
<figure><figcaption>Kit</figcaption>${p.slint ? `<img alt="${esc(control)} ${esc(state)}, kit" src="${p.slint}">` : '<p class="none">Missing</p>'}</figure></div></div>`);
  }
  const thumbs = [];
  for (const theme of THEMES.slice(1)) {
    const cells = [];
    for (const state of states) {
      const p = await pair(spec ? path.join(TWEB, control, `${state}-${theme}.png`) : null, path.join(TSLINT, control, `${state}-${theme}.png`));
      report[control][state][theme] = p.diff;
      cells.push(`<div class="tpair"><small>${esc(state)}</small>${p.web ? `<img alt="" src="${p.web}">` : '<span class="none">-</span>'}${p.slint ? `<img alt="" src="${p.slint}">` : ""}</div>`);
    }
    thumbs.push(`<div class="theme"><h4>${THEME_NAMES[theme]} <span>today above, kit below</span></h4><div class="tgrid">${cells.join("")}</div></div>`);
  }
  const note = NOTES[control]?.note ? `<p class="note">${NOTES[control].note}</p>` : "";
  const where = spec ? `<p class="where">Today: ${esc(spec.page)} page, <code>${esc(spec.sel)}</code>${spec.text ? ` "${esc(spec.text)}"` : ""}</p>` : "";
  sections.push(`<section id="${control}"><h2>${esc(TITLES[control] ?? control)}</h2>${where}${note}${rows.join("")}<details><summary>The other themes</summary>${thumbs.join("")}</details></section>`);
}
await browser.close();

const toc = ORDER.map((c) => `<a href="#${c}">${esc(TITLES[c] ?? c)}</a>`).join("");
const html = `<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Scribe kit comparison</title>
<style>
:root { --bg: #f6f7f9; --fg: #1b1f24; --muted: #5b6470; --line: #d9dde3; --card: #ffffff; --accent: #0b6bcb; }
@media (prefers-color-scheme: dark) { :root:not([data-theme="light"]) { --bg: #111418; --fg: #e8ebef; --muted: #9aa3ad; --line: #2a3038; --card: #191d22; --accent: #6cb6ff; } }
:root[data-theme="dark"] { --bg: #111418; --fg: #e8ebef; --muted: #9aa3ad; --line: #2a3038; --card: #191d22; --accent: #6cb6ff; }
* { box-sizing: border-box; }
body { margin: 0; background: var(--bg); color: var(--fg); font: 15px/1.5 system-ui, -apple-system, "Segoe UI", sans-serif; }
main { max-width: 980px; margin: 0 auto; padding: 16px; }
h1 { font-size: 22px; margin: 8px 0 4px; }
h2 { font-size: 18px; margin: 0 0 4px; }
h4 { font-size: 14px; margin: 10px 0 6px; }
h4 span, .state span { color: var(--muted); font-weight: 400; font-size: 13px; margin-left: 8px; }
p { margin: 6px 0; }
.lead { color: var(--muted); }
nav { display: flex; flex-wrap: wrap; gap: 6px; margin: 12px 0 16px; }
nav a { color: var(--accent); text-decoration: none; border: 1px solid var(--line); border-radius: 999px; padding: 2px 10px; font-size: 13px; background: var(--card); }
section { background: var(--card); border: 1px solid var(--line); border-radius: 10px; padding: 14px; margin: 0 0 14px; }
.where, .note { font-size: 13px; color: var(--muted); }
.note { color: var(--fg); }
code { font-size: 12px; overflow-wrap: anywhere; }
.pair { border-top: 1px solid var(--line); padding: 8px 0; }
.state { font-weight: 600; font-size: 14px; }
.sides { display: flex; flex-wrap: wrap; gap: 12px; margin-top: 4px; }
figure { margin: 0; min-width: 0; max-width: 100%; }
figcaption { font-size: 12px; color: var(--muted); }
figure img { display: block; max-width: 100%; height: auto; zoom: 0.5; image-rendering: auto; }
@supports not (zoom: 0.5) { figure img { width: 50%; } }
.none { color: var(--muted); font-size: 13px; font-style: italic; }
details { margin-top: 8px; }
summary { cursor: pointer; color: var(--accent); font-size: 14px; }
.tgrid { display: flex; flex-wrap: wrap; gap: 8px; }
.tpair { display: flex; flex-direction: column; gap: 2px; min-width: 0; max-width: 100%; }
.tpair small { color: var(--muted); font-size: 11px; }
.tpair img { display: block; max-width: 100%; height: auto; }
</style></head><body><main>
<h1>Scribe kit beside today's controls</h1>
<p class="lead">Stage 1b of the native Windows interface. Each control is shown as today's window draws it (the real frontend, headless Chromium) and as the new Slint kit draws it (software renderer, headless), in the same states, at twice the size. Both sides use the Inter font, so the comparison is about shapes, colors and spacing, not font choice. The percentage is the share of pixels that differ by more than 24 of 255 in a channel; text edges alone account for about 1 to 5%.</p>
<p class="lead">Default theme (Midnight) at full size; open "The other themes" under each control for Ocean, Slate, Emerald, Violet, Pewter and a custom theme as thumbnails.</p>
<nav>${toc}</nav>
${sections.join("\n")}
</main></body></html>`;
writeFileSync(OUT, html);
if (REPORT) writeFileSync(REPORT, JSON.stringify(report, null, 1));
console.log(`Wrote ${OUT} (${(Buffer.byteLength(html) / 1e6).toFixed(2)} MB)`);
