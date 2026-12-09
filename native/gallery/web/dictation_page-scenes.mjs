// Today's Dictation page in the states the native look pictures beside it
// (native/scripts/dictation_page.ps1 -Look, native/tests/dictation_page_pictures.rs
// LOOK_SCENES), for the capture of today's real app (frame-capture.mjs,
// which calls `capture`). Each state is reached as a person reaches it, from
// the fixture's settings (mock-ipc.js: Insert at cursor, pasting with the
// clipboard put back, the pill shown as the waveform and text):
//
//   default    as it opens;
//   type       "Type it out" chosen as the insert method;
//   copy       "Copy only" chosen after dictation (the Insert method row goes);
//   pill-off   "Show floating pill" switched off (the note under Pill style).
//
// Writes <dir>/<scene>-<theme>.png and geometry.json (<dir> is
// <out>/dictation_page): per
// scene (Midnight), where the page's cards, rows and controls are, in CSS
// pixels, under the names the native side writes (`"<label> (<role>)"`, as
// a screen reader names them; tests/dictation_page_pictures.rs).
import { writeFileSync } from "node:fs";
import path from "node:path";

export const SCENES = ["default", "type", "copy", "pill-off"];

export async function stage(page, scene, width, height) {
  await page.locator("nav.nav-list button.nav-item", { hasText: "Dictation" }).first().click();
  await page.locator('article[data-setting="After you dictate"]').waitFor({ timeout: 15000 });
  if (scene === "type") {
    await page.locator(".output-method-select").selectOption("type");
    await page.waitForFunction(() => document.querySelector(".output-method-select")?.value === "type", null, { timeout: 15000 });
  }
  if (scene === "copy") {
    await page.locator(".output-after-control button", { hasText: "Copy only" }).click();
    await page.locator(".output-method-select").waitFor({ state: "detached", timeout: 15000 });
  }
  if (scene === "pill-off") {
    await page.locator('button.toggle[aria-label="Show floating pill"]').click();
    await page.locator(".setting-blocked").first().waitFor({ timeout: 15000 });
  }
  await page.evaluate(() => document.fonts.ready);
  await page.mouse.move(width - 2, height - 2);
  // No caret or focus ring: the native pictures set their state without
  // the keyboard.
  await page.evaluate(() => document.activeElement && document.activeElement.blur && document.activeElement.blur());
  await page.waitForTimeout(900);
}

export function geometry(page) {
  return page.evaluate(() => {
    const box = (el) => {
      if (!el) return null;
      const r = el.getBoundingClientRect();
      return [r.x, r.y, r.width, r.height].map((v) => Math.round(v * 100) / 100);
    };
    const out = {};
    const put = (key, el) => {
      const b = box(el);
      if (b) out[key] = b;
    };
    for (const card of ["After you dictate", "Floating pill"]) put(`${card} (Groupbox)`, document.querySelector(`article.panel-card[data-setting="${card}"]`));
    for (const row of ["After dictation", "Insert method", "Show floating pill", "Pill style"]) put(`${row} (Groupbox)`, document.querySelector(`.settings-row[data-setting="${row}"]`));
    put("Segmented 0", document.querySelector(".output-after-control"));
    for (const b of document.querySelectorAll(".output-after-control button")) put(`${b.textContent.trim()} (Tab)`, b);
    put("Insert method (Combobox)", document.querySelector(".output-method-select"));
    put("Pill style (Combobox)", document.querySelector('select[aria-label="Pill style"]'));
    put("Show floating pill (Switch)", document.querySelector('button.toggle[aria-label="Show floating pill"]'));
    return out;
  });
}

// Captures every scene in Midnight and Daylight. `load(theme)` loads the
// window with the fixture's scenario in that theme (frame-capture.mjs's
// reload); `check` throws when the page is not drawn at the size and scale
// asked for. `dir` is the page's own folder, made and emptied by
// frame-capture.mjs's `capturePage`.
export async function capture({ page, load, check, dir, width, height, scale }) {
  const boxes = {};
  for (const theme of ["midnight", "daylight"]) {
    for (const scene of SCENES) {
      await load(theme);
      await stage(page, scene, width, height);
      await check();
      await page.screenshot({ path: path.join(dir, `${scene}-${theme}.png`) });
      if (theme === "midnight") boxes[scene] = await geometry(page);
      console.log(`today's Dictation, ${scene}, ${theme}: ${width} x ${height} at ${scale * 100}%`);
    }
  }
  writeFileSync(path.join(dir, "geometry.json"), JSON.stringify(boxes, null, 2));
}
