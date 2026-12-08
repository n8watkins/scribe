// Today's History page in the states the native proofs picture beside it
// (native/scripts/history.ps1 -Look, native/tests/history_pictures.rs), for
// the capture of today's real app (frame-capture.mjs --history) and the
// comparison in headless Chromium (history-compare.mjs).
//
// The page is fed the native fixtures' invented transcripts (mock-ipc.js,
// `historyTranscripts`); each state is reached as a person reaches it.

// The scenes, in the order the native proofs draw them.
export const SCENES = ["empty", "filled", "search", "search-none", "open", "combine", "delete"];

// What the scenario gives the page: the fixtures' twelve entries, or none.
export function transcriptsFor(scene, fixtures) {
  return scene === "empty" ? fixtures.empty : fixtures.filled;
}

// Opens History on `page` (already loaded with the scenario) and brings it
// to `scene`; leaves nothing hovered and no caret in a field.
export async function stage(page, scene, width, height) {
  await page.locator("nav.nav-list button.nav-item", { hasText: "History" }).first().click();
  const rows = page.locator(".history-row");
  if (scene === "empty") await page.locator(".view-history .empty-state").first().waitFor({ timeout: 15000 });
  else await rows.first().waitFor({ timeout: 15000 });
  if (scene === "search" || scene === "search-none") {
    await page.locator(".search-field input").fill(scene === "search" ? "two" : "nothing like this");
    if (scene === "search") await page.waitForFunction(() => document.querySelectorAll(".history-row").length === 2, null, { timeout: 15000 });
    else await page.locator(".view-history .empty-state").first().waitFor({ timeout: 15000 });
  }
  if (scene === "open") {
    // The entry with line breaks, alone: open, its three lines show where
    // the clamp ran them into one.
    await page.locator(".search-field input").fill("Recipe");
    await page.waitForFunction(() => document.querySelectorAll(".history-row").length === 1, null, { timeout: 15000 });
    await rows.nth(0).locator(".see-toggle").click();
    // The click focuses See more and Chromium scrolls the list 2 px to show
    // all of it; the native list does not move under a click, so both are
    // pictured at the top.
    await page.evaluate(() => {
      const list = document.querySelector(".history-scroll");
      if (list) list.scrollTop = 0;
    });
  }
  if (scene === "combine") {
    await rows.nth(0).locator(".history-row-select").check();
    await rows.nth(1).locator(".history-row-select").check();
    await page.locator(".combine-button").click();
    await page.locator(".combine-panel").waitFor({ timeout: 15000 });
  }
  if (scene === "delete") {
    await rows.nth(0).locator('button[aria-label="Delete transcript"]').click();
    await page.locator(".modal-panel").waitFor({ timeout: 15000 });
  }
  await page.evaluate(() => document.fonts.ready);
  await page.mouse.move(width - 2, height - 2);
  // The dialog keeps the focus its confirm button took; elsewhere the
  // native pictures set their state without the keyboard.
  if (scene !== "delete") await page.evaluate(() => document.activeElement && document.activeElement.blur && document.activeElement.blur());
  await page.waitForTimeout(900);
}

// Where the page's parts are, in CSS pixels, and the rows' text styles.
export async function geometry(page) {
  return page.evaluate(() => {
    const box = (el) => {
      if (!el) return null;
      const r = el.getBoundingClientRect();
      return [r.x, r.y, r.width, r.height].map((v) => Math.round(v * 100) / 100);
    };
    const q = (s) => document.querySelector(s);
    const cards = document.querySelectorAll(".view-history .view-grid > article");
    const row = q(".history-row");
    const pick = (el) => {
      if (!el) return null;
      const s = getComputedStyle(el);
      return { color: s.color, fontSize: s.fontSize, fontWeight: s.fontWeight, lineHeight: s.lineHeight, fontFamily: s.fontFamily };
    };
    return {
      tabs: box(q(".page-tabs")),
      tab: box(q(".page-tabs .settings-tab.is-active")),
      dates: [...document.querySelectorAll(".filter-field input")].map(box),
      sortSelect: box(q(".filter-field select")),
      toolbar: box(cards[0]),
      archive: box(cards[1]),
      search: box(q(".search-field")),
      searchInput: box(q(".search-field input")),
      clear: box(q(".toolbar-row .danger")),
      settings: box(q(".toolbar-row .ghost-button")),
      filters: [...document.querySelectorAll(".filter-field")].map(box),
      combine: box(q(".combine-button")),
      selectAll: box(q(".select-all-button")),
      heading: box(q(".view-history .section-heading h2")),
      records: box(q(".notes-records")),
      list: box(q(".history-scroll")),
      rows: [...document.querySelectorAll(".history-row")].slice(0, 4).map(box),
      firstRow: row && {
        check: box(row.querySelector(".history-row-select")),
        date: box(row.querySelector(".history-row-date")),
        text: box(row.querySelector("p")),
        meta: box(row.querySelector(".history-row-meta")),
        actions: box(row.querySelector(".row-actions")),
      },
      pages: box(q(".pagination-row")),
      previous: box(q(".pagination-row button")),
      empty: box(q(".view-history .empty-state")),
      preview: box(q(".combine-panel")),
      dialog: box(q(".modal-panel")),
      styles: row && {
        date: pick(row.querySelector(".history-row-date")),
        text: pick(row.querySelector("p")),
        meta: pick(row.querySelector(".history-row-meta-text")),
        seeMore: pick(document.querySelector(".see-toggle")),
        records: pick(q(".notes-records .muted")),
      },
    };
  });
}

// The regions whose differing pixels are counted, in CSS pixels, from
// today's geometry of the scene: the whole window, the page, and its parts.
export function regions(g, width, height) {
  const out = { whole: [0, 0, width, height] };
  // The frame's sidebar is 190 px; the page is what is right of it and
  // under the 32 px title bar.
  out.page = [190, 32, width - 190, height - 32];
  if (g.tabs) out.tabs = g.tabs;
  if (g.toolbar) out.toolbar = g.toolbar;
  if (g.archive) out.archive = g.archive;
  if (g.rows && g.rows[0]) out.firstRow = g.rows[0];
  if (g.list) out.list = g.list;
  if (g.empty) out.empty = g.empty;
  if (g.preview) out.preview = g.preview;
  if (g.dialog) out.dialog = g.dialog;
  return out;
}
