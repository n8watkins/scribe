// Today's Transcribe a file page in the states the native golden pictures
// show (native/tests/transcribe_pictures.rs), for the capture of today's
// real app (frame-capture.mjs --transcribe) and a later comparison.
//
// The invented path, text and time are the native fixture engine's
// (native/src/pages/transcribe/fixtures.rs); a unit test there checks that
// this file carries the same ones.

export const PATH = String.raw`C:\Users\you\Videos\meeting.mp4`;
export const TEXT = "Thanks everyone for joining. First item: the kite festival moves to Saturday, so we need the banners printed by Thursday. Second item: Priya will bring the spare string and the repair kit. Last item: the picnic tables are booked from ten until two, and the park asks us to leave the lawn as we found it.";
export const LATENCY_MS = 3200;
export const FFMPEG = "This file format needs ffmpeg to decode. Install ffmpeg and add it to PATH, or provide a WAV, MP3, FLAC, or OGG file.";

// The scenes, as the native pictures name them: what the fixture backend
// answers (`transcribe` in mock-ipc.js) and the themes each is drawn in.
export const SCENES = [
  { scene: "default", answer: "done", themes: ["midnight", "daylight"] },
  { scene: "busy", answer: "busy", themes: ["midnight", "daylight"] },
  { scene: "done", answer: "done", themes: ["midnight", "daylight"] },
  { scene: "saved", answer: "done", themes: ["midnight", "daylight"] },
  { scene: "error", answer: "error", themes: ["midnight", "daylight"] },
];

// What mock-ipc.js is told for `scene`.
export function scenario(scene) {
  const found = SCENES.find((s) => s.scene === scene);
  if (!found) throw new Error(`No Transcribe a file scene ${scene}`);
  return {
    transcribe: found.answer,
    transcribeText: TEXT,
    transcribeLatencyMs: LATENCY_MS,
    transcribeError: { code: "ffmpeg_required", message: FFMPEG },
  };
}

// Opens the page on `page` (already loaded with the scenario) and brings it
// to `scene`; leaves nothing hovered and no caret in a field.
export async function stage(page, scene, width, height) {
  await page.locator("nav.nav-list button.nav-item", { hasText: "Transcribe a file" }).first().click();
  const card = page.locator(".file-transcribe-card");
  await card.waitFor({ timeout: 15000 });
  if (scene === "error") {
    // The fixture's refusal (mock-ipc.js throws) must reach the page as the
    // backend's: Tauri's IPC rejects a reply whose `Tauri-Response` is not
    // "ok", but a fetch that throws makes it fall back to postMessage, which
    // the real backend answers. Until mock-ipc.js answers a thrown command
    // that way itself (#233, #235), this scene does.
    await page.evaluate(() => {
      const answered = window.fetch;
      window.fetch = async (input, init) => {
        try {
          return await answered(input, init);
        } catch (refusal) {
          const url = new URL(typeof input === "string" ? input : (input.url ?? String(input)), location.href);
          if (url.hostname !== "ipc.localhost") throw refusal;
          return new Response(JSON.stringify(refusal), {
            status: 200,
            headers: { "Content-Type": "application/json", "Tauri-Response": "error" },
          });
        }
      };
    });
  }
  if (scene !== "default") {
    await card.locator("input").fill(PATH);
    await card.locator(".primary-button").click();
    const ready = { busy: "p.muted >> nth=1", done: ".transcribe-file-result", saved: ".transcribe-file-result", error: ".inline-error" }[scene];
    await card.locator(ready).waitFor({ timeout: 15000 });
  }
  if (scene === "saved") {
    // The web view's clipboard needs the focus a driven window may not
    // have; the picture is of the page after a Copy that worked.
    await page.evaluate(() => {
      navigator.clipboard.writeText = async () => {};
    });
    await card.locator(".button-row .secondary-button").nth(0).click();
    await card.locator(".button-row .secondary-button").nth(1).click();
    await card.locator("p.muted", { hasText: "Saved to" }).waitFor({ timeout: 15000 });
  }
  await page.evaluate(() => document.fonts.ready);
  await page.mouse.move(width - 2, height - 2);
  await page.evaluate(() => document.activeElement && document.activeElement.blur && document.activeElement.blur());
  // A still page, without a guessed wait: every transition and animation
  // at its end (an endless one at its start), then two frames drawn.
  await page.evaluate(async () => {
    for (const animation of document.getAnimations()) {
      const { iterations } = animation.effect?.getComputedTiming() ?? {};
      if (iterations === Infinity) {
        animation.pause();
        animation.currentTime = 0;
      } else {
        animation.finish();
      }
    }
    await new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done)));
  });
}

// Where the page's parts are, in CSS pixels.
export async function geometry(page) {
  return page.evaluate(() => {
    const box = (el) => {
      if (!el) return null;
      const r = el.getBoundingClientRect();
      return [r.x, r.y, r.width, r.height].map((v) => Math.round(v * 100) / 100);
    };
    const card = document.querySelector(".file-transcribe-card");
    if (!card) return null;
    const muted = [...card.querySelectorAll("p.muted")];
    const buttons = [...card.querySelectorAll(".button-row .secondary-button")];
    return {
      card: box(card),
      heading: box(card.querySelector(".section-heading h2")),
      done: box(card.querySelector(".section-heading .pill")),
      description: box(muted[0]),
      field: box(card.querySelector(".toolbar-row input")),
      transcribe: box(card.querySelector(".toolbar-row .primary-button")),
      busy: box(muted.find((p) => p.textContent.startsWith("Transcribing."))),
      error: box(card.querySelector(".inline-error")),
      result: box(card.querySelector(".transcribe-file-result")),
      copy: box(buttons[0]),
      save: box(buttons[1]),
      saved: box(muted.find((p) => p.textContent.startsWith("Saved to"))),
    };
  });
}
