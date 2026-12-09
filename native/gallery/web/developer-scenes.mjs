// Today's Developer page in the states the native pictures show
// (native/tests/developer_pictures.rs), for the capture of today's real app
// (frame-capture.mjs --developer).
//
// The scenes, the themes each is drawn in, and what the fixture answers:
// `default` in Scribe Dev (both cards), `loaded` after "Load production
// defaults" with every "More" opened, `stable` in a stable build (the
// resolution card alone).
export const LOOK_SCENES = [
  { scene: "default", themes: ["midnight", "daylight"], appName: "Scribe Dev" },
  { scene: "loaded", themes: ["midnight"], appName: "Scribe Dev" },
  { scene: "stable", themes: ["midnight"], appName: "Scribe" },
];

// Opens Developer on `page` (already loaded with a scenario that has
// `developer: true`) and plays the scene; leaves nothing hovered and no
// focus ring.
export async function stage(page, scene, width, height) {
  await page.locator("nav.nav-list button.nav-item", { hasText: "Developer" }).first().click();
  await page.locator("main .panel-card").first().waitFor({ timeout: 15000 });
  if (scene !== "stable") {
    await page.locator("main .panel-card", { hasText: "Developer hotkeys" }).waitFor({ timeout: 15000 });
  }
  if (scene === "loaded") {
    await page.locator("main .secondary-button", { hasText: "Load production defaults" }).click();
    await page.locator("main .vocab-hint", { hasText: "Loaded your production binds." }).waitFor({ timeout: 15000 });
    for (let i = 0; i < 3; i++) await page.locator("main .setting-more").first().click();
  }
  // The outer size arrives after the first paint.
  await page.locator("main .setting-control strong", { hasText: " x " }).nth(1).waitFor({ timeout: 15000 });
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
    const [resolution, hotkeys] = [...document.querySelectorAll("main .panel-card")];
    return {
      resolutionCard: box(resolution),
      hotkeysCard: box(hotkeys),
      rows: all("main .settings-row"),
      values: all("main .setting-control strong"),
      mores: all("main .setting-more"),
      hint: box(resolution && resolution.querySelector(".vocab-hint")),
      load: box(hotkeys && hotkeys.querySelector(".secondary-button")),
      notice: box(hotkeys && hotkeys.querySelector(".vocab-hint")),
      texts: [...document.querySelectorAll("main .setting-control strong")].map((el) => el.textContent),
    };
  });
}
