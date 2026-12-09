// Today's Local AI page in the states the native pictures show
// (native/tests/local_ai_pictures.rs, `pages::local_ai::fixtures::scene`),
// for the capture of today's real app (frame-capture.mjs, `--local-ai`) and
// a comparison in headless Chromium. The fixture IPC (mock-ipc.js) answers
// `llm_status` as the native fixture engine does: two models, or "not
// running" with "Connection refused (os error 10061)".

// The scenes today's app can show from the fixture IPC, with the scenario
// each needs and whether Test connection is pressed. `empty` (a server with
// no model loaded) and `error` (a refused save, which today shows above
// every page) are native pictures only.
export const SCENES = [
  { scene: "on", scenario: { analysisEnabled: true, llmReachable: true }, test: false },
  { scene: "off", scenario: { analysisEnabled: false, llmReachable: true }, test: false },
  { scene: "connected", scenario: { analysisEnabled: true, llmReachable: true }, test: true },
  { scene: "down", scenario: { analysisEnabled: true, llmReachable: false }, test: true },
];

// The scenes the Windows look pictures, and the themes each is drawn in.
export const LOOK_SCENES = SCENES.map(({ scene }) => ({ scene, themes: ["midnight", "daylight"] }));

// Opens Local AI on `page` (already loaded with the scene's scenario),
// presses Test connection when the scene asks and waits for its answer;
// leaves nothing hovered and no caret in a field.
export async function stage(page, scene, width, height) {
  await page.locator("nav.nav-list button.nav-item", { hasText: "Local AI" }).first().click();
  await page.locator(".llm-status-card").first().waitFor({ timeout: 15000 });
  if (scene.test) {
    await page.locator(".llm-status-card button", { hasText: "Test connection" }).click();
    await page.locator(".llm-status-card .pill").first().waitFor({ timeout: 15000 });
  }
  await page.evaluate(() => document.fonts.ready);
  await page.mouse.move(width - 2, height - 2);
  await page.evaluate(() => document.activeElement && document.activeElement.blur && document.activeElement.blur());
  await page.waitForTimeout(900);
}

// Every box the Windows look compares (scripts/local_ai.ps1 -Look), in one
// table: its name, which the native side's boxes also carry
// (native/tests/local_ai_pictures.rs, `write_geometry`), today's element
// (the nth match of `selector` inside the nth `main .panel-card` when
// `card` is given, else in the document), and the scenes that show it
// (`only`), or those that do not (`not`). How many boxes a scene compares
// is counted from here alone, and written beside its boxes.
const box = (name, selector, { card = null, nth = 0, only = null, not = [] } = {}) => ({
  name,
  selector,
  card,
  nth,
  only,
  not,
});
const many = (prefix, selector, count, options = {}) =>
  Array.from({ length: count }, (_, i) => box(`${prefix} ${i}`, selector, { ...options, nth: i }));

export const BOXES = [
  box("card 0", null, { card: 0 }),
  box("card 1", null, { card: 1 }),
  box("card 2", null, { card: 2, not: ["off"] }),
  ...many("row", ".settings-row", 4, { card: 0 }),
  box("switch", '[role="switch"], .toggle', { card: 0 }),
  box("address", 'input[aria-label="Local AI server address"]'),
  box("model", 'input[aria-label="Local AI model"]'),
  box("prompt", 'textarea[aria-label="Notes analysis prompt"]'),
  box("status", ".llm-status-card"),
  box("test", ".llm-status-card button"),
  // "Connected" or "Not running", then the listed models.
  box("pill 0", ".llm-status-card .pill", { only: ["connected", "down"] }),
  ...many("pill", ".llm-status-card .pill", 3, { only: ["connected"] }).slice(1),
  ...many("code", ".llm-status-card code", 2, { only: ["down"] }),
  ...many("feature", ".feature-row", 2),
  ...many("feature badge", ".feature-row .pill", 2),
  box("kbd", "kbd", { card: 2, not: ["off"] }),
  box("intro", ".transform-intro", { card: 2, not: ["off"] }),
  box("instruction", 'textarea[aria-label="Transform instruction"]', { not: ["off"] }),
  box("transform button", ".primary-button", { card: 2, not: ["off"] }),
];

// Whether `scene` shows the box `b`.
export function shows(b, scene) {
  return (b.only ? b.only.includes(scene) : true) && !b.not.includes(scene);
}

// The boxes of `scene` that today's page has, in CSS pixels, by name, and
// how many the table says the scene shows (`expected`): a box the page does
// not draw is left out here and counted missing by the look.
export async function geometry(page, scene) {
  const wanted = BOXES.filter((b) => shows(b, scene));
  const boxes = await page.evaluate((wanted) => {
    const cards = [...document.querySelectorAll("main .panel-card")];
    const found = {};
    for (const b of wanted) {
      const root = b.card === null ? document : cards[b.card];
      if (!root) continue;
      const el = b.selector === null ? root : (root.querySelectorAll(b.selector)[b.nth] ?? null);
      if (!el) continue;
      const r = el.getBoundingClientRect();
      found[b.name] = [r.x, r.y, r.width, r.height].map((v) => Math.round(v * 100) / 100);
    }
    return found;
  }, wanted);
  return { expected: wanted.length, boxes };
}
