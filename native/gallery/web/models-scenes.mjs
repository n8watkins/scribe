// Today's Models and language page in the states the native proof pictures
// (native/scripts/models.ps1 -Look) and the golden pictures show
// (native/tests/models_pictures.rs), for the capture of today's real app
// (frame-capture.mjs --models).
//
// The mock's engine status is the native fixture's (`engine_status` in
// native/src/pages/models/fixtures.rs): Small English Q5_1 loaded and kept
// loaded, 412 MB of RAM, 808 MB of graphics memory, a 1.4 s load.
// `parakeet` and `downloading` are not pictured today: the mock's catalog
// has no Parakeet and sends no download progress (docs/PARITY.md).

const MB = 1024 * 1024;
const MEMORY = { ramBytes: 412 * MB, gpuBytes: 808 * MB, commitBytes: 1288490189 };

export function engineStatus(modelId) {
  return {
    engine: "whisper",
    modelId,
    modelName: modelId,
    state: "loaded",
    memory: MEMORY,
    keepLoaded: true,
    measured: { loadMs: 1400, memory: MEMORY },
  };
}

// The scenes and the model in use. Each is drawn at the capture's own
// window size (1120 x 760 at 100 and 125 percent, 960 x 660 at 150, the
// Compact size), except `narrow`, at its `size` (860 x 660: one column).
export const SCENES = [
  { scene: "default", model: "small.en-q5_1" },
  { scene: "catalog", model: "small.en-q5_1" },
  { scene: "delete", model: "small.en-q5_1" },
  { scene: "suggestion", model: "base.en" },
  { scene: "narrow", model: "small.en-q5_1", size: [860, 660] },
];

export const THEMES = ["midnight", "daylight"];

// The scenes whose boxes the Windows look compares (`geometry` below).
export const GEOMETRY_SCENES = ["default", "catalog"];

// Opens Models and language on `page` (already loaded with the scenario)
// and stages `scene`; leaves nothing hovered and no focus ring.
export async function stage(page, scene, width, height) {
  await page.locator("nav.nav-list button.nav-item", { hasText: "Models" }).first().click();
  await page.locator(".accordion-toggle").first().waitFor({ timeout: 15000 });
  // The GPU probe answers: "Detected: ...".
  await page.getByText("Detected:").first().waitFor({ timeout: 15000 });
  if (scene === "catalog" || scene === "delete") {
    await page.locator(".accordion-toggle").first().click();
    await page.locator(".model-row").first().waitFor({ timeout: 15000 });
  }
  if (scene === "delete") {
    await page.locator(".model-row", { hasText: "Base English" }).getByRole("button", { name: "Delete model" }).click();
    await page.getByRole("dialog").waitFor({ timeout: 15000 });
  }
  await page.evaluate(() => document.fonts.ready);
  await page.mouse.move(width - 2, height - 2);
  if (scene !== "delete") {
    await page.evaluate(() => document.activeElement && document.activeElement.blur && document.activeElement.blur());
  }
  await page.waitForTimeout(900);
}

// Where the page's parts are, in CSS pixels: the four cards, the Models
// card's two buttons and two summary tiles, the catalog's toggle, the
// setting rows by their label, and the catalog's rows by the model's name.
export async function geometry(page) {
  return page.evaluate(() => {
    const box = (el) => {
      if (!el) return null;
      const r = el.getBoundingClientRect();
      return [r.x, r.y, r.width, r.height].map((v) => Math.round(v * 100) / 100);
    };
    const cards = [...document.querySelectorAll("main article.panel-card")];
    // Each card is named by its `data-setting` (its title).
    const titled = (title) => cards.find((c) => c.dataset.setting === title) ?? null;
    const models = titled("Models");
    const button = (root, name) =>
      root ? [...root.querySelectorAll("button")].find((b) => (b.textContent ?? "").trim() === name) ?? null : null;
    const rows = {};
    for (const row of document.querySelectorAll("main .settings-row")) {
      const label = row.dataset.setting;
      if (label && !(label in rows)) rows[label] = box(row);
    }
    return {
      cards: {
        models: box(models),
        catalog: box(cards.find((c) => c.querySelector(".accordion-toggle")) ?? null),
        language: box(titled("Language")),
        gpu: box(titled("GPU acceleration")),
      },
      refresh: box(button(models, "Refresh")),
      openFolder: box(button(models, "Open models folder")),
      tiles: [...(models?.querySelectorAll(".models-summary-item") ?? [])].map(box),
      toggle: box(document.querySelector("main .accordion-toggle")),
      // The catalog's own scrolling box: a row outside it is out of view.
      scroll: box(document.querySelector("main .model-scroll")),
      rows,
      languageSelect: box(document.querySelector('main .settings-row[data-setting="Language"] select')),
      gpuSelect: box(titled("GPU acceleration")?.querySelector("select") ?? null),
      // The GPU card's "Detected: ..." words: from where the text starts
      // (after the icon in the same paragraph) to the paragraph's end, over
      // the paragraph's line boxes (a Range's height is the font's, not the
      // lines').
      detected: (() => {
        const p = titled("GPU acceleration")?.querySelector("p.muted");
        const text = p ? [...p.childNodes].find((n) => n.nodeType === Node.TEXT_NODE && n.textContent.trim()) : null;
        if (!text) return null;
        const range = document.createRange();
        range.selectNodeContents(text);
        const left = range.getBoundingClientRect().x;
        const r = p.getBoundingClientRect();
        return [left, r.y, r.right - left, r.height].map((v) => Math.round(v * 100) / 100);
      })(),
      // The catalog's first line ("Downloads go to ...").
      hint: box(document.querySelector("main .vocab-hint")),
      // The catalog's "Show" filter (its card has no `data-setting`).
      showSelect: box(cards.find((c) => c.querySelector(".accordion-toggle"))?.querySelector("select") ?? null),
      // The active model's "Active" pill in its row.
      activePill: box(document.querySelector("main .model-row .pill.selected")),
      modelRows: [...document.querySelectorAll("main .model-row")].map((row) => ({
        // The name is the first text in its `strong` ("Recommended" follows).
        name: (row.querySelector(".model-row-main strong")?.childNodes[0]?.textContent ?? "").trim(),
        box: box(row),
      })),
    };
  });
}
