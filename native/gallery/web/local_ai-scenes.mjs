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

// Where the page's parts are, in CSS pixels.
export async function geometry(page) {
  return page.evaluate(() => {
    const box = (el) => {
      if (!el) return null;
      const r = el.getBoundingClientRect();
      return [r.x, r.y, r.width, r.height].map((v) => Math.round(v * 100) / 100);
    };
    const all = (s, root = document) => (root ? [...root.querySelectorAll(s)].map(box) : []);
    const cards = [...document.querySelectorAll("main .panel-card")];
    const [server, powers, transform] = cards;
    const status = document.querySelector(".llm-status-card");
    return {
      serverCard: box(server),
      powersCard: box(powers),
      transformCard: box(transform),
      rows: all(".settings-row", server),
      switch: box(server && server.querySelector('[role="switch"], .toggle')),
      address: box(document.querySelector('input[aria-label="Local AI server address"]')),
      model: box(document.querySelector('input[aria-label="Local AI model"]')),
      prompt: box(document.querySelector('textarea[aria-label="Notes analysis prompt"]')),
      statusCard: box(status),
      test: box(status && status.querySelector("button")),
      statusPills: all(".pill", status),
      codes: all("code", status),
      featureRows: all(".feature-row"),
      featureBadges: all(".feature-row .pill"),
      transformKbd: box(transform && transform.querySelector("kbd")),
      transformIntro: box(transform && transform.querySelector(".transform-intro")),
      instruction: box(document.querySelector('textarea[aria-label="Transform instruction"]')),
      transformButton: box(transform && transform.querySelector(".primary-button")),
    };
  });
}
