// Today's Home page (DashboardView) in the scenes the native page's golden
// pictures show (native/tests/home_pictures.rs), fed the answers the native
// fixture engine gives (native/src/pages/home/fixtures.rs): the same
// invented last transcript at the same time, the same settings, models,
// microphones, hotkeys and replacements. Used by frame-capture.mjs --home.
//
// The native `error` scene (a refused save's error line) has no capture:
// the fixture here cannot refuse a save in today's reply format.

// The native fixture's last transcript time (`fixtures::last_transcript`).
const LAST_AT = "2026-12-08T17:39:00.000Z";

// The native fixture's dictation words (`fixtures::LIVE_TEXT`).
export const LIVE_TEXT = "Remember to water the ferns on the balcony and";

const base = { homeLastAt: LAST_AT };

// Each scene: what the scenario adds to mock-ipc.js's defaults.
export const SCENES = {
  default: base,
  "no-model": { ...base, modelsDownloaded: false },
  fallback: { ...base, homeSettings: { selectedMicId: "usb-old" } },
  warnings: {
    ...base,
    failedHotkey: "toggleDictation",
    homeSettings: {
      gpuAcceleration: "off",
      incrementalTranscriptionEnabled: false,
      vocabularyPrompt: "Scribe ".repeat(70),
    },
    homeReplacements: {
      path: "C:\\Users\\you\\AppData\\Roaming\\com.natkins.scribe\\replacements.txt",
      rows: [
        { from: "new line", to: "\n" },
        { from: "my email", to: "me@example.com" },
        { from: "scribe app", to: "Scribe" },
        { from: "t hub", to: "T-Hub" },
      ],
      skippedLines: [7],
    },
  },
  dictating: { ...base, status: "Recording" },
  empty: { ...base, history: "empty" },
};

// Brings the page to the scene once it has loaded: the live words for
// `dictating`, no pointer over the window, the live dot's pulse stopped at
// the start of its loop, the fonts loaded.
export async function stage(page, scene, width, height) {
  await page.locator("main .status-grid").first().waitFor({ timeout: 30000 });
  if (scene === "dictating") {
    await page.evaluate((text) => {
      window.__SCRIBE_EMIT("scribe:partial-transcript", { sessionId: "s1", text, segments: 1, finalized: false });
    }, LIVE_TEXT);
    await page.locator("main .live-buffer-text:not(.is-placeholder)").first().waitFor({ timeout: 15000 });
  }
  if (scene === "warnings") {
    // The GPU cell's fix appears once the probe answered.
    await page.locator("main .setup-strip button", { hasText: "Turn on" }).first().waitFor({ timeout: 15000 });
  }
  await page.evaluate(() => document.fonts.ready);
  await page.mouse.move(width - 2, height - 2);
  // Settled, with no fixed wait: every transition that ends (a hover going
  // away) has ended, the looping ones are stopped at the start of their
  // loop, and two frames are drawn after that.
  await page.waitForFunction(
    () =>
      document
        .getAnimations()
        .every((a) => a.effect?.getComputedTiming().endTime === Infinity || a.playState !== "running"),
    null,
    { timeout: 15000 },
  );
  await page.evaluate(
    () =>
      new Promise((done) => {
        document.getAnimations().forEach((a) => {
          a.pause();
          a.currentTime = 0;
        });
        requestAnimationFrame(() => requestAnimationFrame(done));
      }),
  );
}

// Every box the Windows look compares (scripts/home.ps1 -Look), in one
// table: its name, which the native side's boxes also carry
// (native/tests/home_pictures.rs, `write_geometry`), today's element (the
// nth match of `selector`, then `inner` inside it), and the scenes that show
// it (`only`), or those that do not (`not`). How many boxes a scene
// compares is counted from here alone, and written beside its boxes.
const box = (name, selector, { nth = 0, inner = null, only = null, not = [] } = {}) => ({
  name,
  selector,
  nth,
  inner,
  only,
  not,
});
const many = (prefix, selector, count, options = {}) =>
  Array.from({ length: count }, (_, i) => box(`${prefix} ${i}`, selector, { ...options, nth: i }));

export const BOXES = [
  box("banner", "main .setup-banner", { only: ["no-model"] }),
  ...many("card", "main .status-card", 4),
  // The Microphone card's "Make this my microphone".
  box("quiet 1", "main .status-card-quiet", { only: ["fallback"] }),
  box("strip", "main .setup-strip"),
  ...many("cell", "main .setup-strip .setup-cell", 5),
  // "Turn on" under GPU and under Live transcription.
  box("fix 0", "main .setup-strip .setup-cell", { nth: 0, inner: ".setup-cell-quiet", only: ["warnings"] }),
  box("fix 4", "main .setup-strip .setup-cell", { nth: 4, inner: ".setup-cell-quiet", only: ["warnings"] }),
  box("stats", "main .stats-row"),
  ...many("stat", "main .stats-row > *", 6),
  box("buffer", "main .buffer-card"),
  box("text", "main .buffer-preview"),
  ...many("chip", "main .metadata-row span", 4, { not: ["empty", "dictating"] }),
  ...many("button", "main .buffer-card .button-row button", 3, { not: ["dictating"] }),
  box("hotkeys", "main .main-grid > .panel-card"),
  ...many("hotkey", "main .main-grid > .panel-card .hotkey-row", 6),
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
    const found = {};
    for (const b of wanted) {
      let el = document.querySelectorAll(b.selector)[b.nth] ?? null;
      if (el && b.inner) el = el.querySelector(b.inner);
      if (!el) continue;
      const r = el.getBoundingClientRect();
      found[b.name] = [r.x, r.y, r.width, r.height].map((v) => Math.round(v * 100) / 100);
    }
    return found;
  }, wanted);
  return { expected: wanted.length, boxes };
}
