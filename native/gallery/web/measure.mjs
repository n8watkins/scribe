// Measures every Today and Kit pair of a Windows comparison run and writes
// the results file the proofs page is built from (proofs-page.mjs): per
// pair the share of differing pixels and the position check (pairs.mjs),
// and per set the count of pairs whose text sits a pixel higher or lower.
//
// Usage: node measure.mjs --root <folder> --out <results.json>
//          [--scales 100,150] [--themes midnight,daylight]
// `<root>/web/<scale>/<control>/<state>-<theme>.png` is today's app
// (capture.mjs --cdp) and `<root>/kit/<scale>/...` the kit (the gallery).
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { launch } from "./frontend.mjs";
import { openPairer } from "./pairs.mjs";
import { CONTROLS } from "./controls.mjs";
import { ORDER } from "./notes.mjs";

const args = process.argv.slice(2);
const arg = (flag) => (args.includes(flag) ? args[args.indexOf(flag) + 1] : undefined);
const ROOT = arg("--root");
const OUT = arg("--out");
if (!ROOT || !OUT) throw new Error("usage: node measure.mjs --root <folder> --out <results.json> [--scales 100,150] [--themes midnight,daylight]");
const SCALES = (arg("--scales") ?? "100,150").split(",");
const THEMES = (arg("--themes") ?? "midnight,daylight").split(",");

/**
 * What a set's pairs say about text position: a pair counts once, by its
 * first text line whose top and bottom moved together (a whole line higher
 * or lower in the Kit; a single edge off by one can be anti-aliasing alone).
 */
function textShifts(pairs) {
  const out = { compared: 0, withText: 0, shifted: 0, lower: 0, higher: 0, byAmount: {}, list: [] };
  for (const [key, p] of Object.entries(pairs)) {
    if (!p?.detail) continue;
    out.compared++;
    const lines = p.detail.lines;
    if (!lines || !lines.length) continue;
    out.withText++;
    const moved = lines.find((l) => l.shift);
    if (!moved) continue;
    out.shifted++;
    if (moved.shift > 0) out.lower++;
    else out.higher++;
    out.byAmount[moved.shift] = (out.byAmount[moved.shift] ?? 0) + 1;
    out.list.push(`${key} ${moved.shift > 0 ? "+" : ""}${moved.shift}`);
  }
  return out;
}

const browser = await launch();
const { pair } = await openPairer(browser, { encode: false });
const results = { scales: SCALES, themes: THEMES, sets: {}, missing: [] };
try {
  for (const scale of SCALES) {
    for (const theme of THEMES) {
      const pairs = {};
      for (const control of ORDER) {
        const spec = CONTROLS[control];
        if (!spec) continue;
        for (const state of spec.states) {
          const web = path.join(ROOT, "web", scale, control, `${state}-${theme}.png`);
          const kit = path.join(ROOT, "kit", scale, control, `${state}-${theme}.png`);
          if (!existsSync(web) || !existsSync(kit)) {
            results.missing.push(`${scale}% ${theme} ${control}/${state}: ${existsSync(web) ? "" : "no Today picture "}${existsSync(kit) ? "" : "no Kit picture"}`.trim());
            continue;
          }
          pairs[`${control}/${state}`] = (await pair(web, kit)).diff;
        }
      }
      const shares = Object.values(pairs).map((p) => p.share);
      results.sets[`${scale}/${theme}`] = {
        scale,
        theme,
        pairs,
        count: shares.length,
        medianShare: shares.length ? [...shares].sort((a, b) => a - b)[Math.floor(shares.length / 2)] : null,
        // A pair's box matches when the outer box's four edges are where today's are.
        boxesMatching: Object.values(pairs).filter((p) => p.detail?.box && Object.values(p.detail.box).every((d) => d === 0)).length,
        sameSize: Object.values(pairs).filter((p) => p.web[0] === p.slint[0] && p.web[1] === p.slint[1]).length,
        text: textShifts(pairs),
      };
      const s = results.sets[`${scale}/${theme}`];
      console.log(`${scale}% ${theme}: ${s.count} pairs, ${s.boxesMatching} with the outer box on today's edges, text a whole line off in ${s.text.shifted} of ${s.text.withText} (${s.text.lower} lower, ${s.text.higher} higher)`);
    }
  }
} finally {
  await browser.close();
}
for (const file of ["fonts.json", "failures.json"]) {
  for (const scale of SCALES) {
    const from = path.join(ROOT, "web", scale, file);
    if (existsSync(from)) (results[file.replace(".json", "")] ??= {})[scale] = JSON.parse(readFileSync(from, "utf8"));
  }
}
for (const scale of SCALES) {
  const from = path.join(ROOT, "kit", scale, "kit-fonts.json");
  if (existsSync(from)) (results.kitFonts ??= {})[scale] = JSON.parse(readFileSync(from, "utf8").replace(/^﻿/, ""));
}
writeFileSync(OUT, JSON.stringify(results, null, 1));
console.log(`Wrote ${OUT}${results.missing.length ? ` (${results.missing.length} pairs missing a picture)` : ""}`);
// A comparison with holes is a failed run; how close the pairs are is not.
if (results.missing.length) {
  for (const line of results.missing) console.error(`Missing: ${line}`);
  process.exitCode = 1;
}
