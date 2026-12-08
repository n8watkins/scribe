// The owner's page for the Windows proofs (Stage 1c of
// docs/NATIVE-PHASE3.md): one self-contained HTML file built from the two
// artifacts of a "Native proofs (Windows)" run. "At a glance" says pass or
// fail for each proof with its evidence; then every Today and Kit pair as
// Windows drew it; then the window's own pictures; then what nobody
// checked. Words that are not numbers are in proofs-notes.mjs.
//
// Usage: node proofs-page.mjs --look <native-proofs-look folder>
//          --window <native-proofs-window folder> --out <file.html>
//          [--run <url of the run>] [--pr <url of the pull request>]
// Get the folders with `gh run download <run id> -D <folder>`.
import { existsSync, readFileSync, readdirSync, writeFileSync, mkdirSync } from "node:fs";
import path from "node:path";
import { CONTROLS } from "./controls.mjs";
import { NOTES, TITLES, ORDER } from "./notes.mjs";
import { PAGE_TITLE, APPROVED_DIFFERENT, LOOK_NOTES, NOT_CHECKED, HANDS_ON, LINUX_ROUNDS, CHECK_NOTES } from "./proofs-notes.mjs";

const args = process.argv.slice(2);
const arg = (flag) => (args.includes(flag) ? args[args.indexOf(flag) + 1] : undefined);
const LOOK = arg("--look");
const WINDOW = arg("--window");
const OUT = arg("--out");
if (!LOOK || !WINDOW || !OUT) throw new Error("usage: node proofs-page.mjs --look <folder> --window <folder> --out <file.html> [--run <url>] [--pr <url>]");
const RUN = arg("--run");
const PR = arg("--pr");

const json = (file) => JSON.parse(readFileSync(file, "utf8").replace(/^﻿/, ""));
const results = json(path.join(LOOK, "results.json"));
const report = json(path.join(WINDOW, "report.json"));
const machine = existsSync(path.join(LOOK, "machine.json")) ? json(path.join(LOOK, "machine.json")) : {};

const esc = (s) => String(s ?? "").replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
const pct = (share) => `${(share * 100).toFixed(1)}%`;
const plural = (n, word) => `${n} ${word}${n === 1 ? "" : "s"}`;
const THEME_NAMES = { midnight: "Midnight", daylight: "Pewter" };

// A PNG as an <img>, each picture pixel `zoom` screen pixels wide, or null.
function img(file, alt, zoom = 2) {
  if (!file || !existsSync(file)) return null;
  const data = readFileSync(file);
  const [w, h] = [data.readUInt32BE(16), data.readUInt32BE(20)];
  return `<img alt="${esc(alt)}" width="${Math.round(w * zoom)}" height="${Math.round(h * zoom)}" src="data:image/png;base64,${data.toString("base64")}">`;
}

// ---- proof A: the look, from results.json ---------------------------------
const set = (scale, theme) => results.sets[`${scale}/${theme}`];
const allPairs = (scale) => results.themes.flatMap((theme) => Object.entries(set(scale, theme)?.pairs ?? {}).map(([key, p]) => ({ key, theme, p })));
const approved = (key) => APPROVED_DIFFERENT.includes(key.split("/")[0]);

// How far a pair's outer box is from today's, in picture pixels (the
// largest of its four edges), or null when one side drew nothing.
const boxOff = (p) => (p.detail?.box ? Math.max(...Object.values(p.detail.box).map(Math.abs)) : null);
// How far its text is: the largest whole-line shift.
const textOff = (p) => (p.detail?.lines ? Math.max(0, ...p.detail.lines.map((l) => Math.abs(l.shift ?? 0))) : null);

function lookAt(scale) {
  const pairs = allPairs(scale).filter(({ key }) => !approved(key));
  const boxes = pairs.filter(({ p }) => boxOff(p) !== null);
  const exact = boxes.filter(({ p }) => boxOff(p) === 0);
  const within1 = boxes.filter(({ p }) => boxOff(p) <= 1);
  const beyond = boxes.filter(({ p }) => boxOff(p) > 1);
  const texts = pairs.filter(({ p }) => p.detail?.lines?.length);
  const shifted = texts.filter(({ p }) => textOff(p) >= 1);
  const lower = shifted.filter(({ p }) => p.detail.lines.find((l) => l.shift).shift > 0);
  const far = texts.filter(({ p }) => textOff(p) > 1);
  const lineCount = pairs.filter(({ p }) => p.detail && p.detail.linesToday !== p.detail.linesKit);
  return { pairs, boxes, exact, within1, beyond, texts, shifted, lower, higher: shifted.length - lower.length, far, lineCount };
}
const name = ({ key, theme }) => `${TITLES[key.split("/")[0]] ?? key.split("/")[0]}, ${key.split("/")[1]} (${THEME_NAMES[theme] ?? theme})`;
const listNames = (items, limit = 12) => (items.length ? `${items.slice(0, limit).map(name).join("; ")}${items.length > limit ? `; and ${items.length - limit} more` : ""}` : "none");

const fontsWeb = results.fonts?.["100"];
const fontsKit = results.kitFonts?.["100"];
const webFamilies = (fontsWeb?.ui?.platform ?? []).map((f) => f.family);
const sameFont = !!fontsKit?.ui?.chosen && webFamilies.includes(fontsKit.ui.chosen);
const monoFamilies = (fontsWeb?.mono?.platform ?? []).map((f) => f.family);
const sameMono = !!fontsKit?.mono?.chosen && monoFamilies.includes(fontsKit.mono.chosen);
const failures = Object.values(results.failures ?? {}).flat();
const [l100, l150] = [lookAt("100"), lookAt("150")];

const lookChecks = [
  {
    title: "Every control and state was captured on both sides",
    result: results.missing.length === 0 && failures.length === 0,
    evidence: `${plural(allPairs("100").length + allPairs("150").length, "pair")} measured at 100% and 150% in ${results.themes.map((t) => THEME_NAMES[t] ?? t).join(" and ")}; ${results.missing.length} missing a picture${results.missing.length ? ` (${results.missing.slice(0, 6).map(esc).join("; ")})` : ""}.`,
  },
  {
    title: "The Kit is drawn in the font WebView2 drew",
    result: sameFont && sameMono,
    evidence: `Today's interface text was drawn by WebView2 in ${webFamilies.map((f) => `"${esc(f)}"`).join(", ") || "an unknown font"} and its key caps in ${monoFamilies.map((f) => `"${esc(f)}"`).join(", ") || "an unknown font"}. Slint drew the Kit in "${esc(fontsKit?.ui?.chosen ?? "nothing it could find")}" and "${esc(fontsKit?.mono?.chosen ?? "nothing it could find")}".`,
  },
  {
    title: "Boxes at 100%: no control's outer box more than 1 pixel from today's",
    result: l100.beyond.length === 0,
    evidence: `${l100.exact.length} of ${l100.boxes.length} pairs have all four edges of the outer box exactly on today's, ${l100.within1.length - l100.exact.length} more are within 1 pixel, and ${l100.beyond.length} are further off${l100.beyond.length ? `: ${esc(listNames(l100.beyond))}` : ""}.`,
  },
  {
    title: "Text at 100%: no line more than 1 pixel higher or lower than today's",
    result: l100.far.length === 0,
    evidence: `Of ${l100.texts.length} pairs whose text lines could be matched, ${l100.shifted.length} have a whole line 1 pixel or more off (${l100.lower.length} lower in the Kit, ${l100.higher} higher), ${l100.far.length} of them by more than 1 pixel${l100.far.length ? ` (${esc(listNames(l100.far))})` : ""}. In ${l100.lineCount.length} more pairs the check found a different number of lines of ink on the two sides, so their text was not compared by number.`,
  },
  {
    title: "Boxes at 150%: no control's outer box more than 1 pixel from today's",
    result: l150.beyond.length === 0,
    evidence: `${l150.exact.length} of ${l150.boxes.length} pairs exactly on today's edges, ${l150.within1.length - l150.exact.length} more within 1 device pixel, ${l150.beyond.length} further off${l150.beyond.length ? `: ${esc(listNames(l150.beyond))}` : ""}.`,
  },
  {
    title: "Text at 150%: no line more than 1 pixel higher or lower than today's",
    result: l150.far.length === 0,
    evidence: `Of ${l150.texts.length} pairs whose text lines could be matched, ${l150.shifted.length} have a whole line 1 device pixel or more off (${l150.lower.length} lower, ${l150.higher} higher), ${l150.far.length} by more than 1${l150.far.length ? ` (${esc(listNames(l150.far))})` : ""}. In ${l150.lineCount.length} more pairs the two sides have a different number of lines of ink.`,
  },
].map((c) => ({ ...c, result: c.result ? "pass" : "fail" }));

// ---- proofs B, C, D and memory, from report.json ---------------------------
// The script's evidence as a sentence.
const sentence = (text) => {
  const t = String(text ?? "").trim();
  return t ? `${t[0].toUpperCase()}${t.slice(1)}${/[.!?]$/.test(t) ? "" : "."}` : "";
};
const checksOf = (letter) => report.checks.filter((c) => c.proof === letter).map((c) => ({ title: c.title, result: c.result, evidence: esc(sentence(c.evidence)), id: c.id }));
const proofs = [
  { letter: "A", title: "The look on Windows", what: "Every Kit control and state beside today's app, both drawn on Windows. Each check's bar is in its title; the proof is marked Pass only when every check passes.", checks: lookChecks },
  { letter: "B", title: "Keyboard", what: "Real key presses in the native shell's window, read back through UI Automation (what Narrator reads).", checks: checksOf("B") },
  { letter: "C", title: "Text entry", what: "Typing, selecting, the clipboard, undo and the caret in the Kit's editor, with real key presses.", checks: checksOf("C") },
  { letter: "D", title: "Scaling", what: "The same window at 100, 125, 150 and 200 percent, and a change of scale while it is open.", checks: checksOf("D") },
  { letter: "M", title: "Memory", what: "The native shell's memory with the window never opened, open, and closed again.", checks: checksOf("M") },
];
const verdict = (checks) => {
  if (!checks.length) return ["not run", "none"];
  const failed = checks.filter((c) => c.result === "fail").length;
  const skipped = checks.filter((c) => c.result === "not-run").length;
  if (failed) return ["Fail", "fail"];
  return [skipped ? "Pass, with checks not run" : "Pass", "pass"];
};
const badge = (result) => `<span class="res ${result === "pass" ? "pass" : result === "fail" ? "fail" : "skip"}">${result === "pass" ? "Pass" : result === "fail" ? "Fail" : "Not run"}</span>`;
const glance = proofs
  .map((p) => {
    const [word, cls] = verdict(p.checks);
    const counts = `${p.checks.filter((c) => c.result === "pass").length} of ${p.checks.length} checks passed`;
    const rows = p.checks
      .map((c) => `<tr><td>${badge(c.result)}</td><td><b>${esc(c.title)}.</b> ${c.evidence}${CHECK_NOTES[c.id] ? ` <span class="why">${CHECK_NOTES[c.id]}</span>` : ""}</td></tr>`)
      .join("");
    return `<div class="proof" id="proof-${p.letter}"><h3><span class="letter">${p.letter === "M" ? "Memory" : `Proof ${p.letter}`}</span> ${esc(p.letter === "M" ? "" : p.title)} <span class="verdict ${cls}">${word}</span> <span class="count">${counts}</span></h3><p class="what">${esc(p.what)}</p><table class="checks"><tbody>${rows}</tbody></table></div>`;
  })
  .join("\n");

// ---- memory table ----------------------------------------------------------
const mem = report.memory?.points ?? [];
const memTable = mem.length
  ? `<table class="data"><thead><tr><th>When</th><th>Private working set, MB<br><small>Task Manager's "Memory" column</small></th><th>Private bytes, MB<br><small>commit: everything the process has reserved for itself</small></th><th>Working set, MB<br><small>with shared pages</small></th><th>The proof window exists</th></tr></thead><tbody>${mem
      .map((m) => `<tr><td>${esc(m.point)}</td><td class="n">${m.privateWorkingSetMb ?? "n/a"}</td><td class="n">${m.privateBytesMb}</td><td class="n">${m.workingSetMb}</td><td>${m.proofWindowExists ? "yes" : "no"}</td></tr>`)
      .join("")}</tbody></table>`
  : "<p class=\"none\">No memory figures in this run.</p>";

// The table's first open and close in a sentence.
const mb = (n) => `${Math.round(n * 10) / 10} MB`;
const memWords = (() => {
  const s = report.memory?.summary;
  if (!s || s.idlePrivateWorkingSetMb == null) return "";
  const opened = s.openPrivateWorkingSetMb - s.idlePrivateWorkingSetMb;
  const back = s.openPrivateWorkingSetMb - s.closedPrivateWorkingSetMb;
  const openedCommit = s.openPrivateBytesMb - s.idlePrivateBytesMb;
  const backCommit = s.openPrivateBytesMb - s.closedPrivateBytesMb;
  return `<p class="note">By private working set: opening the window added ${mb(opened)} to the ${mb(s.idlePrivateWorkingSetMb)} of a shell whose window was never opened; closing it gave back ${mb(back)}, and ${mb(opened - back)} stayed. By private bytes: opening added ${mb(openedCommit)} to ${mb(s.idlePrivateBytesMb)}, closing gave back ${mb(backCommit)}, and ${mb(openedCommit - backCommit)} stayed. The plan's mark for the real main window is about 10 MB or less on top of idle (<code>docs/NATIVE-PHASE3.md</code>); this proof window is smaller than that window will be.</p>`;
})();
const treeCount = report.keyboard?.tree;
const treeWords = treeCount ? `<p class="note">The window's tree has ${treeCount.elements} elements; ${treeCount.unnamed} have no name${treeCount.unnamed ? ` (said as ${(Array.isArray(treeCount.unnamedSaidAs) ? treeCount.unnamedSaidAs : [treeCount.unnamedSaidAs]).map((x) => `"${esc(x)}"`).join(", ")})` : ""}. The first run of these proofs found 31 nameless "region" elements among 46: the Kit's labels, focus rings and wrappers. They were removed from the tree in this pull request.</p>` : "";

// ---- the pairs ---------------------------------------------------------------
const cell = (scale, theme, control, state, side) => path.join(LOOK, side, scale, control, `${state}-${theme}.png`);
function pairBlock(control, state, theme) {
  const spec = CONTROLS[control];
  const hasWeb = spec?.states.includes(state);
  const cols = results.scales
    .map((scale) => {
      const p = set(scale, theme)?.pairs?.[`${control}/${state}`];
      const web = hasWeb ? img(cell(scale, theme, control, state, "web"), `${control} ${state}, today, ${scale}%`) : null;
      const kit = img(cell(scale, theme, control, state, "kit"), `${control} ${state}, kit, ${scale}%`);
      const sizes = p && (p.web[0] !== p.slint[0] || p.web[1] !== p.slint[1]) ? ` · sizes ${p.web.join("x")} and ${p.slint.join("x")}` : "";
      const numbers = p ? `${pct(p.share)} of pixels differ${sizes}` : hasWeb ? "not measured" : "Kit only";
      const position = p ? (p.position.length ? esc(p.position.join("; ")) : "All edges match") : "";
      return `<div class="at"><div class="scale">${scale}% <span>${numbers}</span></div><div class="sides"><figure><figcaption>Today</figcaption>${web ?? `<p class="none">${esc(hasWeb ? "Not captured" : (NOTES[control]?.noWeb ?? "Nothing to compare today"))}</p>`}</figure><figure><figcaption>Kit</figcaption>${kit ?? '<p class="none">Missing</p>'}</figure></div>${position ? `<p class="pos">Position, Kit minus Today: ${position}</p>` : ""}</div>`;
    })
    .join("");
  return `<div class="pair"><div class="state">${esc(state)}</div><div class="scales">${cols}</div></div>`;
}
// The gallery's states per control, read from its picture folders (the Kit
// draws states today's window has no picture of: open lists, the slider).
function statesOf(control) {
  const dir = path.join(LOOK, "kit", results.scales[0], control);
  const drawn = existsSync(dir) ? readdirSync(dir).filter((f) => f.endsWith("-midnight.png")).map((f) => f.replace(/-midnight\.png$/, "")) : [];
  const known = CONTROLS[control]?.states ?? [];
  return [...known, ...drawn.filter((s) => !known.includes(s))];
}
const sections = ORDER.map((control) => {
  const spec = CONTROLS[control];
  const states = statesOf(control);
  const where = spec ? `<p class="where">Today: ${esc(spec.page)} page, <code>${esc(spec.sel)}</code>${spec.text ? ` "${esc(spec.text)}"` : ""}</p>` : "";
  const note = LOOK_NOTES[control] ?? NOTES[control]?.note;
  const main = states.map((state) => pairBlock(control, state, "midnight")).join("");
  const other = results.themes.includes("daylight") ? `<details><summary>The same in Pewter (the light theme)</summary>${states.map((state) => pairBlock(control, state, "daylight")).join("")}</details>` : "";
  return `<section id="${control}"><h2>${esc(TITLES[control] ?? control)}</h2>${where}${note ? `<p class="note">${note}</p>` : ""}${main}${other}</section>`;
});
const toc = ORDER.map((c) => `<a href="#${c}">${esc(TITLES[c] ?? c)}</a>`).join("");

// ---- the window's own pictures ---------------------------------------------
// `top` shows only that many picture rows from the top (the editor's
// pictures are of its whole box; its text is in the first lines).
const shot = (file, caption, zoom = 1, top = 0) => {
  const tag = img(path.join(WINDOW, file), caption, zoom);
  if (!tag) return "";
  const body = top ? `<div class="crop" style="max-height: ${top * zoom}px">${tag}</div>` : tag;
  return `<figure class="shot"><figcaption>${esc(caption)}</figcaption>${body}</figure>`;
};
const scaleShots = ["100", "125", "150", "200"].map((s) => shot(`scale-${s}.png`, `Started at ${s}%: the whole client area, one picture pixel to one screen pixel`)).join("");
const changeShots = ["125", "150", "200", "100"].map((s) => shot(`scale-change-${s}.png`, `Changed to ${s}% while open`)).join("");
const scalingRows = Object.entries(report.scaling?.byScale ?? {})
  .map(([s, m]) => `<tr><td>${s}%</td><td class="n">${m.client.join(" x ")}</td><td>${esc(m.label)}</td><td>${m.borderLeft.width} px, ${m.borderLeft.crisp ? "one flat color" : `${m.borderLeft.colors.length} colors (${esc(m.borderLeft.colors.join(" / "))})`}</td><td>${m.borderTop.width} px, ${m.borderTop.crisp ? "one flat color" : `${m.borderTop.colors.length} colors (${esc(m.borderTop.colors.join(" / "))})`}</td><td>${m.perMonitorV2 ? "per monitor, version 2" : `awareness ${m.dpiAwareness}`}</td></tr>`)
  .join("");
const tree = existsSync(path.join(WINDOW, "tree-start.txt")) ? readFileSync(path.join(WINDOW, "tree-start.txt"), "utf8").replace(/^﻿/, "") : "";
const stops = (report.keyboard?.tabStops ?? []).map((s, i) => `<tr><td class="n">${i + 1}</td><td>${esc(s.type)}</td><td>${esc(s.said)}</td><td>${esc(s.name?.length > 70 ? `${s.name.slice(0, 70)}...` : s.name)}</td><td>${s.focusable ? "yes" : "no"}</td><td>${s.focused ? "yes" : "no"}</td><td>${esc(s.toggle ?? s.value ?? (s.selected === undefined ? "" : `selected: ${s.selected}`))}</td></tr>`).join("");

const link = (url, text) => (url ? `<a href="${esc(url)}">${esc(text)}</a>` : esc(text));
const list = (items) => `<ul class="sum">${items.map((i) => `<li>${i}</li>`).join("")}</ul>`;

const html = `<title>${PAGE_TITLE}</title>
<meta name="claude:viewport-fit-sides" content="cover">
<style>
:root { --bg: #f6f7f9; --fg: #1b1f24; --muted: #5b6470; --line: #d9dde3; --card: #ffffff; --accent: #0b6bcb; --pass: #116b33; --pass-bg: #dff3e6; --fail: #a3171b; --fail-bg: #fbe1e2; --skip: #6b5300; --skip-bg: #f6ecc4; --stage: #20242b; color-scheme: light; }
@media (prefers-color-scheme: dark) { :root:not([data-theme="light"]) { --bg: #111418; --fg: #e8ebef; --muted: #9aa3ad; --line: #2a3038; --card: #191d22; --accent: #6cb6ff; --pass: #7fdc9f; --pass-bg: #12301d; --fail: #ff9ea1; --fail-bg: #3b1416; --skip: #e9cf6a; --skip-bg: #352c08; --stage: #0b0d10; color-scheme: dark; } }
:root[data-theme="dark"] { --bg: #111418; --fg: #e8ebef; --muted: #9aa3ad; --line: #2a3038; --card: #191d22; --accent: #6cb6ff; --pass: #7fdc9f; --pass-bg: #12301d; --fail: #ff9ea1; --fail-bg: #3b1416; --skip: #e9cf6a; --skip-bg: #352c08; --stage: #0b0d10; color-scheme: dark; }
* { box-sizing: border-box; }
body { margin: 0; background: var(--bg); color: var(--fg); font: 15px/1.5 system-ui, -apple-system, "Segoe UI", sans-serif; }
main { max-width: 2400px; margin: 0 auto; padding-block: 16px; padding-left: max(16px, env(safe-area-inset-left, 0px)); padding-right: max(16px, env(safe-area-inset-right, 0px)); }
h1 { font-size: 24px; margin: 8px 0 4px; }
h2 { font-size: 19px; margin: 0 0 6px; }
h3 { font-size: 16px; margin: 14px 0 4px; }
p { margin: 6px 0; }
a { color: var(--accent); }
.lead { color: var(--muted); max-width: 150ch; }
nav { display: flex; flex-wrap: wrap; gap: 6px; margin: 12px 0 16px; }
nav a { text-decoration: none; border: 1px solid var(--line); border-radius: 999px; padding: 2px 10px; font-size: 13px; background: var(--card); }
a:focus-visible, summary:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
section { background: var(--card); border: 1px solid var(--line); border-radius: 10px; padding: 14px; margin: 0 0 14px; }
.proofs { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 720px), 1fr)); gap: 12px; }
.proof { min-width: 0; border: 1px solid var(--line); border-radius: 8px; padding: 10px 12px; }
.proof h3 { margin: 0 0 2px; display: flex; flex-wrap: wrap; align-items: baseline; gap: 8px; }
.letter { font-weight: 700; }
.verdict, .res { border-radius: 4px; padding: 1px 8px; font-size: 13px; font-weight: 700; white-space: nowrap; }
.verdict.pass, .res.pass { color: var(--pass); background: var(--pass-bg); }
.verdict.fail, .res.fail { color: var(--fail); background: var(--fail-bg); }
.verdict.none, .res.skip { color: var(--skip); background: var(--skip-bg); }
.count, .what { color: var(--muted); font-size: 13px; font-weight: 400; }
table { border-collapse: collapse; max-width: 100%; }
table.checks td { border-top: 1px solid var(--line); padding: 5px 8px 5px 0; vertical-align: top; font-size: 13.5px; overflow-wrap: anywhere; }
.why { color: var(--muted); }
.scroll { overflow-x: auto; }
table.data { font-size: 13.5px; margin: 6px 0; }
table.data th, table.data td { border: 1px solid var(--line); padding: 4px 9px; text-align: left; vertical-align: top; }
table.data th small { font-weight: 400; color: var(--muted); }
td.n { font-variant-numeric: tabular-nums; text-align: right; }
.sum { margin: 8px 0 0; padding-left: 20px; max-width: 170ch; }
.sum li { margin: 5px 0; }
.where, .note, .pos { font-size: 13px; color: var(--muted); }
.note { color: var(--fg); max-width: 170ch; }
code, pre { font: 12px/1.45 ui-monospace, Consolas, monospace; }
code { overflow-wrap: anywhere; }
pre { margin: 6px 0; padding: 10px; border: 1px solid var(--line); border-radius: 6px; overflow-x: auto; }
.pair { border-top: 1px solid var(--line); padding: 8px 0; }
.state { font-weight: 600; font-size: 14px; }
.scales { display: flex; flex-wrap: wrap; gap: 10px 28px; margin-top: 4px; }
.at { min-width: 0; max-width: 100%; }
.scale { font-size: 13px; font-weight: 600; }
.scale span { color: var(--muted); font-weight: 400; margin-left: 6px; }
.sides { display: flex; flex-wrap: wrap; gap: 10px; margin-top: 3px; }
figure { margin: 0; min-width: 0; max-width: 100%; overflow-x: auto; }
figcaption { font-size: 12px; color: var(--muted); }
figure img { display: block; image-rendering: pixelated; }
.shot { margin: 10px 0; }
.shot img { border: 1px solid var(--line); }
.crop { overflow: hidden; max-width: 540px; }
.shots { display: flex; flex-wrap: wrap; gap: 12px 20px; }
.none { color: var(--muted); font-size: 13px; font-style: italic; }
details { margin-top: 8px; }
summary { cursor: pointer; color: var(--accent); font-size: 14px; }
</style>
<main>
<h1>${PAGE_TITLE}</h1>
<p class="lead">Scribe's Windows interface is planned to move from the web view to a native one built with Slint. A trial in November left three things unproven: whether the History list can be reached by keyboard, whether the editor handles typing and the clipboard, and how the window behaves at other screen scales. This page is the result of running those proofs, and a look comparison, on a Windows machine: ${link(RUN, "a GitHub-hosted runner")}${machine.os ? ` (${esc(machine.os)})` : ""}, not the owner's PC. Nothing here is shipped.${PR ? ` The code is in ${link(PR, "the pull request")}.` : ""}</p>
<p class="lead"><b>Today</b> is the current app: its real Windows program, drawn by WebView2, with fixture data in place of the backend's answers so that every control and state exists. <b>Kit</b> is the new Slint widget kit, drawn by Slint's software renderer on the same machine in the same fonts. Each check below has a fixed bar, written in its title, and its measured evidence.</p>

<section id="glance"><h2>At a glance</h2>
<div class="proofs">
${glance}
</div>
</section>

<section id="look-notes"><h2>Proof A in words: what Windows changed</h2>
${list(LOOK_NOTES.summary(results, { l100, l150, fontsWeb, fontsKit, machine, LINUX_ROUNDS }))}
</section>

<section id="keyboard"><h2>Proof B in detail: what UI Automation reports</h2>
<p class="note">Each row is one press of Tab from a freshly opened window, and what UI Automation then says has the keyboard focus. "Said as" is the control type a screen reader announces.</p>
<div class="scroll"><table class="data"><thead><tr><th>Tab</th><th>Control type</th><th>Said as</th><th>Name</th><th>Reports it can take focus</th><th>Reports it has focus</th><th>State</th></tr></thead><tbody>${stops}</tbody></table></div>
<div class="shots">${shot("focus-row-focused.png", "Row 1 with the keyboard focus (twice the size)", 2)}${shot("focus-row-unfocused.png", "Row 1 without it", 2)}</div>
<div class="shots">${shot("keyboard-search.png", 'After typing "dentist" in the search field')}${shot("keyboard-end-row.png", "After End: the last row, scrolled into view")}</div>
${treeWords}
<details><summary>The whole accessibility tree of the window, as UI Automation gives it</summary><pre>${esc(tree)}</pre></details>
</section>

<section id="text"><h2>Proof C in detail: the editor</h2>
<p class="note">The top of the editor, each picture pixel shown as three screen pixels.</p>
<div class="shots">${shot("editor-selection.png", "Everything selected with Ctrl+A", 3, 26)}${shot("editor-no-selection.png", "After Ctrl+End: no selection", 3, 26)}${shot("editor-caret-a.png", "The caret, one moment", 3, 26)}${shot("editor-caret-b.png", "The caret, a moment later", 3, 26)}</div>
<div class="shots">${shot("text-non-ascii.png", "Accented and Chinese characters sent as key events")}</div>
</section>

<section id="scaling"><h2>Proof D in detail: the window at each scale</h2>
<div class="scroll"><table class="data"><thead><tr><th>Scale</th><th>Client area, device px</th><th>The window says</th><th>The list's 1 px border, left edge</th><th>Top edge</th><th>DPI awareness</th></tr></thead><tbody>${scalingRows}</tbody></table></div>
<p class="note">A 1 px border is one whole device pixel at 100% and two at 200%. At 125% and 150% it is 1.25 and 1.5 device pixels: "one flat color" means it was drawn on whole pixels, several colors mean its edge is blended over a neighboring pixel.</p>
${scaleShots}
<details><summary>The same window told its scale changed while open (what a move to another monitor sends)</summary>${changeShots}</details>
</section>

<section id="memory"><h2>Memory in detail</h2>
<p class="note">Measured on the runner, with the real engine running and no speech model loaded. The first row is the shell started as at sign-in, its window never opened. The two measures differ: private working set is what Task Manager shows; private bytes (commit) is larger because it counts memory the process has reserved but Windows has not put in RAM.</p>
<div class="scroll">${memTable}</div>
${memWords}
</section>

<section id="unchecked"><h2>What nobody checked</h2>
${list(NOT_CHECKED)}
<h3>What a hands-on check on a real PC would need to cover</h3>
${list(HANDS_ON)}
</section>

<h2 id="pairs">Every control: Today beside Kit, on Windows</h2>
<p class="lead">Each picture pixel is shown as two screen pixels, so single-pixel differences can be seen. The main pictures are the default theme (Midnight); Pewter opens under each control. The percentage counts every pixel that differs by more than 24 of 255 in a channel, letter edges included. "Position" compares where the box, its face and its text lines are, in picture pixels.</p>
<nav>${toc}</nav>
${sections.join("\n")}
</main>
`;
mkdirSync(path.dirname(OUT), { recursive: true });
writeFileSync(OUT, html);
console.log(`Wrote ${OUT} (${(Buffer.byteLength(html) / 1e6).toFixed(2)} MB)`);
