// Today's Appearance page in the states the native proofs picture beside it
// (native/scripts/appearance.ps1 -Look, native/tests/appearance_pictures.rs),
// for the capture of today's real app (frame-capture.mjs) and the comparison
// in headless Chromium (appearance-compare.mjs).

// The custom theme of the gallery and the frame's look (frame-capture.mjs,
// `CUSTOM`), which the native pictures use too.
export const CUSTOM = { background: "#1a1410", surface: "#2a2018", accent: "#f59e0b", text: "#fef3c7", textMuted: "#d6b98c" };

// The scenes the Windows look pictures, and the themes each is drawn in:
// the page as it opens, and with Custom chosen (its five colors open).
export const LOOK_SCENES = [
  { scene: "default", themes: ["midnight", "daylight"] },
  { scene: "custom", themes: ["custom"] },
];

// Every golden picture's scene, with its window size, for the comparison in
// Chromium. `error` is left out: today's save error shows under the top bar
// for every page, the native one on the page (docs/PARITY.md).
export const COMPARE_SCENES = [
  { scene: "default", themes: ["midnight", "daylight"], size: [1120, 760] },
  { scene: "compact", themes: ["midnight", "daylight"], size: [960, 660] },
  { scene: "narrow", themes: ["midnight", "daylight"], size: [860, 660] },
  { scene: "large", themes: ["midnight", "daylight"], size: [1320, 880] },
  { scene: "custom", themes: ["custom"], size: [1120, 760] },
];

// Opens Appearance on `page` (already loaded with the scenario); leaves
// nothing hovered and no caret in a field.
export async function stage(page, width, height) {
  await page.locator("nav.nav-list button.nav-item", { hasText: "Appearance" }).first().click();
  await page.locator(".theme-grid .theme-card").first().waitFor({ timeout: 15000 });
  await page.evaluate(() => document.fonts.ready);
  await page.mouse.move(width - 2, height - 2);
  await page.evaluate(() => document.activeElement && document.activeElement.blur && document.activeElement.blur());
  await page.waitForTimeout(900);
}

// Where the page's parts are, in CSS pixels.
export async function geometry(page) {
  return page.evaluate(() => {
    const box = (el) => {
      if (!el) return null;
      const r = el.getBoundingClientRect();
      return [r.x, r.y, r.width, r.height].map((v) => Math.round(v * 100) / 100);
    };
    const all = (s, root = document) => [...root.querySelectorAll(s)].map(box);
    const cards = [...document.querySelectorAll("main .panel-card")];
    const [themes, pill, size] = cards;
    return {
      themesCard: box(themes),
      pillCard: box(pill),
      sizeCard: box(size),
      themeCards: all(".theme-card"),
      customFields: all(".custom-theme-field"),
      colorInputs: all('main input[type="color"]'),
      pillRows: pill ? all(".settings-row", pill) : [],
      sizeHint: box(size && size.querySelector(".vocab-hint")),
      presets: all(".window-preset"),
      keep: box(size && size.querySelector(".ghost-button")),
    };
  });
}

// The regions whose differing pixels are counted, in CSS pixels.
export function regions(g, width, height) {
  const out = { whole: [0, 0, width, height], page: [190, 32, width - 190, height - 32] };
  if (g.themesCard) out.themesCard = g.themesCard;
  if (g.pillCard) out.pillCard = g.pillCard;
  if (g.sizeCard) out.sizeCard = g.sizeCard;
  if (g.themeCards && g.themeCards[0]) out.firstThemeCard = g.themeCards[0];
  return out;
}

// The boxes compared edge by edge, by name: today's (from `geometry`) and
// the native page's (from tests/appearance_pictures.rs, keyed by what a
// screen reader calls each part, or the kit component's name).
export function pairs(g, n) {
  const themeNames = ["Midnight", "Ocean", "Slate", "Emerald", "Violet", "Pewter", "Custom"];
  const presetNames = ["Compact 960 x 660", "Standard 1120 x 760", "Large 1320 x 880"];
  const out = {
    themesCard: [n["Color theme (Groupbox)"], g.themesCard],
    pillCard: [n["Pill colors (Groupbox)"], g.pillCard],
    sizeCard: [n["Window size (Groupbox)"], g.sizeCard],
    keep: [n["Keep the current size (Button)"], g.keep],
  };
  themeNames.forEach((name, i) => (out[`theme ${name}`] = [n[`${name} (RadioButton)`], g.themeCards[i]]));
  presetNames.forEach((name, i) => (out[`preset ${name.split(" ")[0]}`] = [n[`${name} (RadioButton)`], g.presets[i]]));
  ["Pill color", "Note pill color", "Pill background"].forEach((name, i) => (out[`row ${name}`] = [n[`PillSetting ${i}`], g.pillRows[i]]));
  (g.customFields || []).forEach((b, i) => (out[`custom field ${i}`] = [n[`CustomField ${i}`], b]));
  return out;
}
