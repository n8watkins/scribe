// Today's Hotkeys page in the scenes the native proof pictures
// (frame-capture.mjs --hotkeys): the page as it opens, on the fixture's
// answers (mock-ipc.js), which never register a hotkey.

export const SCENES = [{ scene: "default", themes: ["midnight", "daylight"] }];

// Opens Hotkeys on `page` (already loaded with the scenario); leaves nothing
// hovered and nothing focused, so no row's hint shows.
export async function stage(page, width, height) {
  await page.locator("nav.nav-list button.nav-item", { hasText: "Hotkeys" }).first().click();
  await page.locator("main .hotkeys-row").first().waitFor({ timeout: 15000 });
  await page.evaluate(() => document.fonts.ready);
  await page.mouse.move(width - 2, height - 2);
  await page.evaluate(() => document.activeElement && document.activeElement.blur && document.activeElement.blur());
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
    const all = (s, root = document) => [...root.querySelectorAll(s)].map(box);
    const pick = (el) => {
      if (!el) return null;
      const s = getComputedStyle(el);
      return { color: s.color, fontSize: s.fontSize, fontWeight: s.fontWeight, letterSpacing: s.letterSpacing, lineHeight: s.lineHeight };
    };
    const rows = [...document.querySelectorAll("main .hotkeys-row")];
    return {
      toolbar: box(document.querySelector("main .hotkeys-toolbar")),
      toolbarButtons: all("main .hotkeys-toolbar button"),
      rows: rows.map((row) => ({
        label: row.querySelector(".hotkeys-row-label")?.textContent ?? "",
        box: box(row),
        name: box(row.querySelector(".hotkeys-row-label")),
        line: box(row.querySelector(".hotkeys-row-desc, .hotkeys-row-error")),
        triggers: box(row.querySelector(".trigger-segments")),
        bind: box(row.querySelector(".hotkeys-bind")),
      })),
      notes: box(document.querySelector("main .hotkeys-notes")),
      styles: {
        name: pick(document.querySelector("main .hotkeys-row-label")),
        line: pick(document.querySelector("main .hotkeys-row-desc")),
        bind: pick(document.querySelector("main .hotkeys-bind")),
      },
    };
  });
}
