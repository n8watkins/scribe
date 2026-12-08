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
import { NOTES, TITLES, ORDER, FINDINGS, NOT_CHECKED, VISIBLE, PAGE_TITLE } from "./notes.mjs";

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
await page.addScriptTag({ path: new URL("./geometry.js", import.meta.url).pathname });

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
      diff = { share: (n + total - w * h) / total, web: [wa.w, wa.h], slint: [sb.w, sb.h], position: window.kitGeometry.compare(window.kitGeometry.measure(wa), window.kitGeometry.measure(sb)) };
    }
    return { web: webp(wa), slint: webp(sb), diff };
  }, [a, b]);
}

const esc = (s) => String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;");
const pct = (d) => (d ? `${(d.share * 100).toFixed(1)}%` : "n/a");
const report = {};
const sections = [];
// The position check (geometry.js): per state, the box edges, the edges
// across and down its middle, and its text lines, today against the kit.
const positionsOff = [];
function positionTable(control, positions) {
  if (!positions.length) return "";
  const rows = positions.map(([state, off]) => {
    if (off.length) positionsOff.push(`${control} ${state}: ${off.join("; ")}`);
    return `<tr><td>${esc(state)}</td><td>${off.length ? esc(off.join("; ")) : "All edges match"}</td></tr>`;
  });
  return `<table class="pos"><caption>Position check (picture pixels, Kit minus Today)</caption><tbody>${rows.join("")}</tbody></table>`;
}

for (const control of ORDER) {
  const spec = CONTROLS[control];
  const states = spec?.states ?? NOTES[control]?.states ?? [];
  const rows = [];
  const positions = [];
  report[control] = {};
  for (const state of states) {
    const p = await pair(spec ? path.join(WEB, control, `${state}-midnight.png`) : null, path.join(SLINT, control, `${state}-midnight.png`));
    report[control][state] = { midnight: p.diff };
    if (p.diff) positions.push([state, p.diff.position]);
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
      cells.push(`<div class="tpair"><small>${esc(state)}</small><span class="lab">Today</span>${p.web ? `<img alt="${esc(control)} ${esc(state)}, today, ${THEME_NAMES[theme]}" src="${p.web}">` : `<span class="none">${esc(NOTES[control]?.noWeb ? "None today" : "Not captured")}</span>`}<span class="lab k">Kit</span>${p.slint ? `<img alt="${esc(control)} ${esc(state)}, kit, ${THEME_NAMES[theme]}" src="${p.slint}">` : ""}</div>`);
    }
    thumbs.push(`<div class="theme"><h4>${THEME_NAMES[theme]} <span>Today above, Kit below</span></h4><div class="tgrid">${cells.join("")}</div></div>`);
  }
  const note = NOTES[control]?.note ? `<p class="note">${NOTES[control].note}</p>` : "";
  const where = spec ? `<p class="where">Today: ${esc(spec.page)} page, <code>${esc(spec.sel)}</code>${spec.text ? ` "${esc(spec.text)}"` : ""}</p>` : "";
  sections.push(`<section id="${control}"><h2>${esc(TITLES[control] ?? control)}</h2>${where}${note}${positionTable(control, positions)}${rows.join("")}<details><summary>The other themes</summary>${thumbs.join("")}</details></section>`);
}
await browser.close();

const toc = ORDER.map((c) => `<a href="#${c}">${esc(TITLES[c] ?? c)}</a>`).join("");
// The findings and the unchecked list are notes.mjs's, with this run's
// numbers put in (`{pct:control/state}` and `{worst:control}`).
const worstOf = (control) => Math.max(0, ...Object.values(report[control] ?? {}).map((t) => t.midnight?.share ?? 0));
const fill = (text) =>
  text
    .replace(/\{pct:([^/}]+)\/([^}]+)\}/g, (_, c, s) => pct(report[c]?.[s]?.midnight))
    .replace(/\{worst:([^}]+)\}/g, (_, c) => `${(worstOf(c) * 100).toFixed(1)}%`);
const list = (items) => `<ul class="sum">${items.map((i) => `<li>${fill(i)}</li>`).join("")}</ul>`;

// A page body for a hosted artifact: no document skeleton, sides that
// reach the screen edges with safe gutters, and pictures at 1 picture pixel
// to 1 screen pixel (they are 2x, so twice the size on a normal monitor).
// "At a glance": every control with a Today picture counted by its worst
// Midnight state, the differences seen by eye (notes.mjs), the thumbnails
// counted the same way, and what nobody checked.
const compared = ORDER.filter((c) => CONTROLS[c]);
const kitOnly = ORDER.filter((c) => !CONTROLS[c]);
// Bucketed by the percentage as printed (one decimal).
const r1 = (s) => Math.round(s * 1000) / 10;
const buckets = [
  ["Under 3%", (s) => r1(s) < 3],
  ["3 to 8%", (s) => r1(s) >= 3 && r1(s) <= 8],
  ["Above 8%", (s) => r1(s) > 8],
];
const named = (c) => `${esc(TITLES[c] ?? c)} ${(worstOf(c) * 100).toFixed(1)}`;
const glanceCards = buckets
  .map(([title, test]) => {
    const hits = compared.filter((c) => test(worstOf(c)));
    return `<div><h3>${title}</h3><div class="big">${hits.length} control${hits.length === 1 ? "" : "s"}</div><p class="names">${hits.map(named).join(", ")}</p></div>`;
  })
  .join("");
const thumbShares = [];
for (const c of compared) {
  for (const t of Object.values(report[c] ?? {})) {
    for (const [theme, d] of Object.entries(t)) {
      if (theme !== "midnight" && d) thumbShares.push({ c, share: d.share });
    }
  }
}
const over = thumbShares.filter((t) => r1(t.share) > 8);
const overBy = {};
for (const t of over) overBy[t.c] = (overBy[t.c] ?? 0) + 1;
const overText = Object.entries(overBy)
  .sort((a, b) => b[1] - a[1])
  .map(([c, n]) => `${n} ${esc(TITLES[c] ?? c)}`)
  .join(", ");
const glanceSection = `<section id="glance"><h2>At a glance</h2>
<p class="note">${compared.length} controls have a Today picture to compare${kitOnly.length ? `, and the ${kitOnly.map((c) => esc(TITLES[c] ?? c).toLowerCase()).join(", ")} ${kitOnly.length === 1 ? "has" : "have"} none (no page uses ${kitOnly.length === 1 ? "one" : "them"} today)` : ""}. Each control is counted by its worst state in the main pictures, using the percentage printed beside each state. The percentage counts every pixel that differs, including the edges of letters, so a high number does not always mean a visible difference.</p>
<div class="glance">${glanceCards}</div>
<h3>Visibly different to the eye (default theme unless noted)</h3>
${list(VISIBLE)}
<h3>Other themes (${thumbShares.length} small pairs)</h3>
<p class="note">${thumbShares.filter((t) => r1(t.share) < 3).length} pairs under 3%, ${thumbShares.filter((t) => r1(t.share) >= 3 && r1(t.share) <= 8).length} from 3 to 8%, and ${over.length} above 8%${over.length ? `: ${overText}` : ""}. Small pictures weigh letter edges more, so their percentages run higher than the main pictures'.</p>
<h3>What nobody checked</h3>
${list(NOT_CHECKED)}</section>`;

const html = `<title>${PAGE_TITLE}</title>
<meta name="claude:viewport-fit-sides" content="cover">
<style>
:root { --bg: #f6f7f9; --fg: #1b1f24; --muted: #5b6470; --line: #d9dde3; --card: #ffffff; --accent: #0b6bcb; color-scheme: light; }
@media (prefers-color-scheme: dark) { :root:not([data-theme="light"]) { --bg: #111418; --fg: #e8ebef; --muted: #9aa3ad; --line: #2a3038; --card: #191d22; --accent: #6cb6ff; color-scheme: dark; } }
:root[data-theme="dark"] { --bg: #111418; --fg: #e8ebef; --muted: #9aa3ad; --line: #2a3038; --card: #191d22; --accent: #6cb6ff; color-scheme: dark; }
* { box-sizing: border-box; }
body { margin: 0; background: var(--bg); color: var(--fg); font: 15px/1.5 system-ui, -apple-system, "Segoe UI", sans-serif; }
main { max-width: 1880px; margin: 0 auto; padding-block: 16px; padding-left: max(16px, env(safe-area-inset-left, 0px)); padding-right: max(16px, env(safe-area-inset-right, 0px)); }
h1 { font-size: 22px; margin: 8px 0 4px; }
h2 { font-size: 18px; margin: 0 0 4px; }
h3 { font-size: 16px; margin: 14px 0 4px; }
h4 { font-size: 14px; margin: 10px 0 6px; }
h4 span, .state span { color: var(--muted); font-weight: 400; font-size: 13px; margin-left: 8px; }
p { margin: 6px 0; }
.lead { color: var(--muted); }
nav { display: flex; flex-wrap: wrap; gap: 6px; margin: 12px 0 16px; }
nav a { color: var(--accent); text-decoration: none; border: 1px solid var(--line); border-radius: 999px; padding: 2px 10px; font-size: 13px; background: var(--card); }
summary:focus-visible, nav a:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
section { background: var(--card); border: 1px solid var(--line); border-radius: 10px; padding: 14px; margin: 0 0 14px; }
.sum { margin: 10px 0 0; padding-left: 20px; }
.sum li { margin: 4px 0; }
.where, .note { font-size: 13px; color: var(--muted); }
.note { color: var(--fg); }
code { font-size: 12px; overflow-wrap: anywhere; }
.pair { border-top: 1px solid var(--line); padding: 8px 0; }
.state { font-weight: 600; font-size: 14px; }
.sides { display: flex; flex-wrap: wrap; gap: 12px; margin-top: 4px; }
figure { margin: 0; min-width: 0; max-width: 100%; overflow-x: auto; }
figcaption { font-size: 12px; color: var(--muted); }
figure img { display: block; max-width: 100%; height: auto; }
.none { color: var(--muted); font-size: 13px; font-style: italic; }
details { margin-top: 8px; }
summary { cursor: pointer; color: var(--accent); font-size: 14px; }
.theme { margin-top: 6px; }
.tgrid { display: flex; flex-wrap: wrap; gap: 8px; }
.tpair { display: flex; flex-direction: column; gap: 2px; min-width: 0; max-width: 100%; }
.tpair small { color: var(--muted); font-size: 11px; }
.tpair .lab { color: var(--muted); font-size: 9px; letter-spacing: .04em; text-transform: uppercase; line-height: 1.2; }
.tpair .lab.k { margin-top: 2px; }
.tpair img { display: block; max-width: 100%; height: auto; }
.glance { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 340px), 1fr)); gap: 12px; margin: 10px 0 0; }
.glance > div { min-width: 0; border: 1px solid var(--line); border-radius: 8px; padding: 10px 12px; }
.glance h3 { margin: 0 0 4px; font-size: 15px; }
.glance .big { font-size: 28px; font-weight: 700; line-height: 1.1; font-variant-numeric: tabular-nums; }
.glance p { margin: 4px 0; font-size: 13px; }
.glance .names { color: var(--muted); }
table.pos { border-collapse: collapse; font-size: 13px; margin: 6px 0 4px; max-width: 100%; }
table.pos caption { text-align: left; color: var(--muted); font-size: 12px; padding-bottom: 2px; }
table.pos td { border-top: 1px solid var(--line); padding: 3px 10px 3px 0; vertical-align: top; overflow-wrap: anywhere; }
</style>
<main>
<h1>${PAGE_TITLE}</h1>
<p class="lead">Each control of Scribe's planned native Windows interface (built with Slint) is shown twice: <b>Today</b> is how the current window draws it (the real frontend in headless Chromium), and <b>Kit</b> is how the new Slint kit draws it (software renderer, headless). Both are drawn in the same states, each control alone over its theme's page color (flat on both sides: today's page adds two faint glows, which would make the surround differ by position), and shown at twice the size, one picture pixel to one screen pixel on a normal monitor.</p>
<p class="lead">The main pictures use the default theme (Midnight). Under each control, "The other themes" opens Ocean, Slate, Emerald, Violet, Pewter and a custom theme as small pictures, Today above and Kit below. The percentage next to each state is the share of pixels that differ by more than 24 of 255 in a channel; text edges alone account for about 1 to 7% of a small picture.</p>
${glanceSection}
<section id="findings"><h2>Where the match is off</h2>
${list(FINDINGS)}
</section>
<nav>${toc}</nav>
${sections.join("\n")}
</main>
`;
writeFileSync(OUT, html);
if (REPORT) writeFileSync(REPORT, JSON.stringify(report, null, 1));
if (REPORT) writeFileSync(REPORT.replace(/\.json$/, "-positions.txt"), positionsOff.join("\n") + "\n");
console.log(`Wrote ${OUT} (${(Buffer.byteLength(html) / 1e6).toFixed(2)} MB)`);
