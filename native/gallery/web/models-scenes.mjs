// Today's Models and language page in the states the native golden pictures
// show (native/tests/models_pictures.rs), for the capture of today's real
// app (frame-capture.mjs --models).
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

// The scenes, the window size each is drawn at, and the model in use.
export const SCENES = [
  { scene: "default", size: [1120, 760], model: "small.en-q5_1" },
  { scene: "catalog", size: [1120, 760], model: "small.en-q5_1" },
  { scene: "delete", size: [1120, 760], model: "small.en-q5_1" },
  { scene: "suggestion", size: [1120, 760], model: "base.en" },
  { scene: "compact", size: [960, 660], model: "small.en-q5_1" },
  { scene: "narrow", size: [860, 660], model: "small.en-q5_1" },
];

export const THEMES = ["midnight", "daylight"];

// Opens Models and language on `page` (already loaded with the scenario)
// and stages `scene`; leaves nothing hovered and no focus ring.
export async function stage(page, scene, width, height) {
  await page.locator("nav.nav-list button.nav-item", { hasText: "Models" }).first().click();
  await page.locator(".accordion-toggle").first().waitFor({ timeout: 15000 });
  // The GPU probe answers: "Detected: ...".
  await page.getByText("Detected:").first().waitFor({ timeout: 15000 });
  if (scene === "catalog" || scene === "compact" || scene === "delete") {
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
