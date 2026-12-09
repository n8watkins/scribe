// Today's Your data page in the states the native proofs picture beside it
// (native/scripts/your_data.ps1 -Look, native/tests/your_data_pictures.rs),
// for the capture of today's real app (frame-capture.mjs --your-data) and
// the comparison in headless Chromium (your_data-compare.mjs).
//
// The fixture IPC (mock-ipc.js) answers the folders and settings; this file
// adds the answers it does not have, the same ones the native fixture
// engine gives (src/pages/your_data/fixtures.rs): the save and open
// dialogs' choices and a folder that cannot be opened. Each state is
// reached as a person reaches it.

// The scenes, in the order the native proofs draw them, and the window
// size each is drawn at (the Compact size for `compact`, one column for
// `narrow`).
export const SCENES = ["default", "history-off", "error", "exported", "restore", "restore-replace", "clear", "compact", "narrow"];
// The scenes whose boxes are measured against today's. `restore-replace`
// is pictured only: today's check box takes the `input` rule's full width
// and 28 px height (App.css), which the native dialog does not copy.
export const MEASURED = SCENES.filter((s) => s !== "restore-replace");
// The scenes the Windows look draws, each at that run's window size (1120 x
// 760 at 100 and 125 percent, the Compact 960 x 660 at 150).
export const WINDOW_SCENES = SCENES.filter((s) => s !== "compact" && s !== "narrow");
export const SIZES = { compact: [960, 660], narrow: [860, 660] };
export const sizeOf = (scene) => SIZES[scene] ?? [1120, 760];

const BACKUP = {
  path: "C:\\Users\\you\\Documents\\scribe-export-2026-12-01.json",
  fileName: "scribe-export-2026-12-01.json",
  total: 12,
  notes: 3,
  dictations: 9,
  conflicts: 2,
  audioPathsRemoved: 0,
  metadataCorrected: 0,
  fingerprint: "fixture-fingerprint",
};
export const OPEN_FAILED = "Could not open folder C:\\Users\\you\\AppData\\Roaming\\com.natkins.scribe. Access is denied. (os error 5)";

// Runs after mock-ipc.js: the commands it does not answer, in both of its
// ways (Tauri's internals in Chromium, `fetch` to ipc.localhost in today's
// real app).
export const EXTRA_MOCK = `(() => {
  const answers = {
    export_transcripts: () => ({ ok: "C:\\\\Users\\\\you\\\\Documents\\\\scribe-export-2026-12-08.md" }),
    // \`restore\` picks a backup with nothing already here, \`restore-replace\`
    // one with two transcripts already here (the stage sets which).
    preview_transcript_import: () => ({ ok: Object.assign(${JSON.stringify(BACKUP)}, { conflicts: window.__SCRIBE_BACKUP_CONFLICTS ?? 2 }) }),
    restore_transcript_import: () => ({ ok: { imported: 10, skipped: 2, replaced: 0 } }),
    open_data_folder: () => ({ error: { code: "open_folder_failed", message: ${JSON.stringify(OPEN_FAILED)} } }),
    clear_last_transcript: () => ({ ok: null }),
    clear_transcript_history: () => ({ ok: null }),
  };
  const internals = window.__TAURI_INTERNALS__;
  if (internals && internals.invoke && !(window.__SCRIBE_SCENARIO || {}).realShell) {
    const invoke = internals.invoke;
    internals.invoke = async (cmd, args, options) => {
      if (cmd in answers) {
        const a = answers[cmd]();
        if (a.error) throw a.error;
        return a.ok;
      }
      return invoke(cmd, args, options);
    };
  }
  const fetch0 = window.fetch.bind(window);
  window.fetch = async (input, init) => {
    const url = typeof input === "string" ? input : (input && input.url) || String(input);
    let target = null;
    try { target = new URL(url, location.href); } catch (e) {}
    const cmd = target && target.hostname === "ipc.localhost" ? decodeURIComponent(target.pathname.slice(1)) : null;
    if (cmd && cmd in answers) {
      const a = answers[cmd]();
      (window.__SCRIBE_ANSWERED = window.__SCRIBE_ANSWERED || []).push(cmd);
      return new Response(JSON.stringify(a.error ? a.error : a.ok), {
        status: 200,
        headers: { "Content-Type": "application/json", "Tauri-Response": a.error ? "error" : "ok" },
      });
    }
    return fetch0(input, init);
  };
})();`;

// Opens Your data on `page` (already loaded with the scenario) and brings
// it to `scene`; leaves nothing hovered and no caret in a field.
export async function stage(page, scene, width, height) {
  await page.locator("nav.nav-list button.nav-item", { hasText: "Your data" }).first().click();
  const view = page.locator(".data-grid");
  await view.waitFor({ timeout: 15000 });
  await page.locator(".local-data-row").first().waitFor({ timeout: 15000 });
  if (scene === "history-off") {
    await page.locator('.data-grid button.toggle[aria-label="Keep history"]').click();
    await page.locator(".setting-blocked").first().waitFor({ timeout: 15000 });
  }
  if (scene === "error") {
    await page.locator('button[aria-label="Open data"]').click();
    await page.locator(".device-panel .inline-error").waitFor({ timeout: 15000 });
  }
  if (scene === "exported") {
    await page.locator(".data-grid button", { hasText: "Export…" }).click();
    await page.locator(".sync-status-line").waitFor({ timeout: 15000 });
  }
  if (scene === "restore" || scene === "restore-replace") {
    await page.evaluate((n) => {
      window.__SCRIBE_BACKUP_CONFLICTS = n;
    }, scene === "restore" ? 0 : 2);
    await page.locator(".data-grid button", { hasText: "Choose backup…" }).click();
    await page.locator(".modal-panel").waitFor({ timeout: 15000 });
  }
  if (scene === "clear") {
    await page.locator(".data-grid button", { hasText: "All history" }).click();
    await page.locator(".modal-panel").waitFor({ timeout: 15000 });
  }
  await page.evaluate(() => document.fonts.ready);
  await page.mouse.move(width - 2, height - 2);
  // A dialog keeps the focus its confirm button took; elsewhere the native
  // pictures set their state without the keyboard.
  if (!["restore", "restore-replace", "clear"].includes(scene)) {
    await page.evaluate(() => document.activeElement && document.activeElement.blur && document.activeElement.blur());
  }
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
    const q = (s) => document.querySelector(s);
    const all = (s) => [...document.querySelectorAll(s)];
    const cards = all(".data-grid > article");
    const byText = (sel, text) => all(sel).find((e) => e.textContent.trim().startsWith(text)) || null;
    const rows = all(".data-grid .settings-row");
    return {
      cards: cards.map(box),
      settingRows: rows.map(box),
      switches: all(".data-grid button.toggle").map(box),
      selects: all(".data-grid select").map(box),
      folderRows: all(".local-data-row").map(box),
      folderButtons: all(".local-data-row .icon-button").map(box),
      deleteRow: box(q(".device-delete")),
      lastTranscript: box(byText(".data-delete-actions button", "Last transcript")),
      allHistory: box(byText(".data-delete-actions button", "All history")),
      dataError: box(q(".device-panel .inline-error")),
      hints: all(".data-grid .vocab-hint:not(.sync-status-line)").map(box),
      exportRows: all(".data-grid .export-row").map(box),
      exportButton: box(byText(".data-grid button", "Export")),
      chooseButton: box(byText(".data-grid button", "Choose backup")),
      status: box(q(".sync-status-line")),
      dialog: box(q(".modal-panel")),
      dialogParts: q(".modal-panel") && {
        preview: box(q(".sync-import-preview")),
        cells: all(".sync-import-preview span").map(box),
        replace: box(q(".sync-replace-option")),
        check: box(q(".sync-replace-option input")),
        actions: all(".modal-actions button").map(box),
      },
    };
  });
}

// The regions whose differing pixels are counted, in CSS pixels, from
// today's geometry of the scene: the whole window, the page, and its cards.
export function regions(g, width, height) {
  const out = { whole: [0, 0, width, height] };
  // The frame's sidebar is 190 px; the page is what is right of it and
  // under the 32 px title bar.
  out.page = [190, 32, width - 190, height - 32];
  const names = ["history", "device", "export", "restore"];
  (g.cards || []).forEach((c, i) => {
    if (c) out[names[i] ?? `card${i}`] = c;
  });
  if (g.dialog) out.dialog = g.dialog;
  return out;
}
