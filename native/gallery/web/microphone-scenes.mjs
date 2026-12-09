// Today's Microphone page in the states the native proofs picture beside it
// (native/scripts/microphone.ps1 -Look, native/tests/microphone_pictures.rs),
// for the capture of today's real app (frame-capture.mjs --microphone) and
// the comparison in headless Chromium (microphone-compare.mjs).
//
// The page is fed the native fixture's devices and settings (mock-ipc.js
// has the same two devices and the engine's defaults); each state is
// reached as a person reaches it.

// The scenes, in the order the native proofs draw them, and the window
// size each is drawn at in the comparisons (the Windows look draws every
// scene at the size it is given).
export const SCENES = [
  { name: "default", size: [1120, 760] },
  { name: "advanced", size: [1120, 760] },
  { name: "blocked", size: [1120, 760] },
  { name: "fallback", size: [1120, 760] },
  { name: "error", size: [1120, 760] },
  { name: "testing", size: [1120, 760] },
  { name: "compact", size: [960, 660] },
  { name: "narrow", size: [860, 660] },
];

// What the native fixture's `failing` scene says (fixtures::LIST_FAILURE).
const LIST_FAILURE = "Scribe could not list the input devices.";

// The levels the `testing` scene's recording sends, oldest first (the
// microphone's RMS): tests/microphone_pictures.rs `LEVELS`.
export const LEVELS = [0.01, 0.022, 0.035, 0.05, 0.065, 0.04, 0.028, 0.055, 0.07, 0.045, 0.03, 0.06, 0.048, 0.025, 0.043];

// What the scenario adds for a scene (mock-ipc.js).
export function scenarioFor(scene) {
  if (scene === "fallback") return { selectedMicId: "gone" };
  if (scene === "error") return { micsFail: LIST_FAILURE };
  if (scene === "testing") return { holdRecord: true };
  return {};
}

// Opens Microphone on `page` (already loaded with the scenario) and brings
// it to `scene`; leaves nothing hovered and no focus.
export async function stage(page, scene, width, height) {
  await page.locator("nav.nav-list button.nav-item", { hasText: "Microphone" }).first().click();
  const input = page.locator('article[data-setting="Microphone"]');
  await input.waitFor({ timeout: 15000 });
  const badge = scene === "error" ? "Needs attention" : "Ready";
  await input.locator(".pill", { hasText: badge }).waitFor({ timeout: 15000 });
  if (scene === "advanced" || scene === "blocked") {
    if (scene === "blocked") {
      for (const name of ["Live transcription", "Auto-stop on silence"]) {
        await page.locator(`button.toggle[aria-label="${name}"]`).click();
        await page.waitForFunction((n) => {
          const b = document.querySelector(`button.toggle[aria-label="${n}"]`);
          return b && !b.classList.contains("is-on") && !b.disabled;
        }, name, { timeout: 15000 });
      }
    }
    await page.locator("details.advanced-disclosure > summary").click();
  }
  if (scene === "testing") {
    await input.locator(".button-row .primary-button").click();
    await input.locator(".button-row .primary-button", { hasText: "Testing..." }).waitFor({ timeout: 15000 });
    await page.evaluate((levels) => {
      for (const rms of levels) window.__SCRIBE_EMIT("audio://level", { sessionId: "fixture", level: rms / 0.07, peak: rms / 0.07, rms });
    }, LEVELS);
    // The bars ease to where the levels put them.
    await page.waitForTimeout(2500);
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
    const input = document.querySelector('article[data-setting="Microphone"]');
    const recording = document.querySelector('article[data-setting="Recording"]');
    const q = (root, s) => (root ? root.querySelector(s) : null);
    const rows = recording ? [...recording.querySelectorAll(".settings-row")] : [];
    return {
      input: box(input),
      recording: box(recording),
      heading: box(q(input, ".section-heading h2")),
      badge: box(q(input, ".section-heading .pill")),
      name: box(q(input, ".audio-input-name")),
      fallback: box(q(input, ".audio-input-fallback")),
      inlineError: box(q(input, ".inline-error")),
      waveform: box(q(input, ".recording-visual")),
      meter: box(q(input, ".meter")),
      label: box(q(input, ".control-grid label")),
      select: box(q(input, "select.microphone-select")),
      record: box(q(input, ".button-row .primary-button")),
      play: box(q(input, ".button-row .secondary-button")),
      recordingHeading: box(q(recording, ".section-heading h2")),
      rows: rows.map((r) => ({ label: r.getAttribute("data-setting"), box: box(r) })),
      toggles: rows.map((r) => box(r.querySelector("button.toggle"))),
      fields: rows.map((r) => box(r.querySelector(".duration-field input"))),
      summary: box(q(recording, "details.advanced-disclosure > summary")),
      disclosure: box(q(recording, "details.advanced-disclosure")),
    };
  });
}

// The regions whose differing pixels are counted, in CSS pixels.
export function regions(g, width, height) {
  const out = { whole: [0, 0, width, height] };
  out.page = [190, 32, width - 190, height - 32];
  if (g.input) out.input = g.input;
  if (g.recording) out.recording = g.recording;
  return out;
}

// The boxes compared edge by edge with the native page's
// (`<scene>-geometry*.json` from tests/microphone_pictures.rs), by the
// native key: [native key, today's box].
export function pairs(g, n) {
  const out = [
    ["input", n["Input (Groupbox)"], g.input],
    ["recording", n["Recording (Groupbox)"], g.recording],
    ["badge", n["InputBadge 0"], g.badge],
    ["meter", n["Microphone level (ProgressIndicator)"], g.meter],
    ["select", n["Microphone (Combobox)"], g.select],
    ["record", n["Record test (Button)"] ?? n["Testing... (Button)"], g.record],
    ["play", n["Play test (Button)"], g.play],
    ["summary", n["Advanced timing (Button)"], g.summary],
  ];
  const rowNames = ["Silence trim", "Auto-stop on silence", "Live transcription", "Auto-stop pause (ms)", "Split on pause", "Pause before splitting (ms)", "Longest phrase (ms)", "Shortest recording (ms)", "Silence stops any recording after (ms)", "Hard stop (ms)"];
  for (const name of rowNames) {
    const today = (g.rows || []).find((r) => r.label === name);
    out.push([`row ${name}`, n[`${name} (Groupbox)`], today && today.box]);
  }
  const switches = [["Silence trim", 0], ["Auto-stop on silence", 1], ["Live transcription", 2], ["Split on pause", 4]];
  for (const [name, i] of switches) out.push([`switch ${name}`, n[`${name} (Switch)`], g.toggles && g.toggles[i]]);
  for (let i = 0; i < 6; i++) {
    const todayFields = (g.fields || []).filter(Boolean);
    out.push([`field ${i}`, n[`TextField ${i}`], todayFields[i]]);
  }
  return out.filter(([, a, b]) => a && b);
}
