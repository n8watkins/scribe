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

// Where the page's parts are, in CSS pixels.
export async function geometry(page) {
  return page.evaluate(() => {
    const box = (el) => {
      if (!el) return null;
      const r = el.getBoundingClientRect();
      return [r.x, r.y, r.width, r.height].map((v) => Math.round(v * 100) / 100);
    };
    const all = (sel) => [...document.querySelectorAll(sel)].map(box);
    return {
      banner: box(document.querySelector("main .setup-banner")),
      cards: all("main .status-card"),
      strip: box(document.querySelector("main .setup-strip")),
      cells: all("main .setup-strip .setup-cell"),
      stats: box(document.querySelector("main .stats-row")),
      statItems: all("main .stats-row > *"),
      buffer: box(document.querySelector("main .buffer-card")),
      text: box(document.querySelector("main .buffer-preview")),
      chips: all("main .metadata-row span"),
      buttons: all("main .buffer-card .button-row button"),
      hotkeys: box(document.querySelector("main .main-grid > .panel-card")),
      hotkeyRows: all("main .main-grid > .panel-card .hotkey-row"),
    };
  });
}
