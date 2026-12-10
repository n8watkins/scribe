// Today's GitHub backup page in the states the native proofs picture beside
// it (native/tests/github_backup_pictures.rs), for the capture of today's
// real app (frame-capture.mjs --github-backup).
//
// The fixture IPC (mock-ipc.js) answers the settings and the connection
// (`github` in the scenario: connected, disconnected or unconfigured); this
// file adds the answers it does not have, the same ones the native fixture
// engine gives (src/pages/github_backup/fixtures.rs): the sign-in's code (a
// poll that never answers, so the code stays up), "Sync now", and the last
// attempt at a fixed time, so both pages show the same words. Every value
// is invented: no account, code or token of anyone's. Each state is
// reached as a person reaches it.

// The scenes, in the order the native pictures draw them, the account each
// starts from, and the window size each is drawn at (the Compact size for
// `compact`, one column for `narrow`).
export const SCENES = [
  { scene: "connected", github: "connected" },
  { scene: "disconnected", github: "disconnected" },
  { scene: "unconfigured", github: "unconfigured" },
  { scene: "signing-in", github: "disconnected" },
  { scene: "synced", github: "connected" },
  { scene: "failed", github: "connected" },
  { scene: "nothing-selected", github: "connected" },
  { scene: "compact", github: "connected" },
  { scene: "narrow", github: "connected" },
];
// The scenes a window of one size draws (frame-capture.mjs draws at the
// size it is given).
export const WINDOW_SCENES = SCENES.filter((s) => s.scene !== "compact" && s.scene !== "narrow");
export const SIZES = { compact: [960, 660], narrow: [860, 660] };
export const sizeOf = (scene) => SIZES[scene] ?? [1120, 760];

// The native fixture's values (fixtures.rs).
const REPO = "n8watkins/scribe-notes";
const LAST_BACKUP = "2026-12-08T14:38:00Z";
const SYNCED_AT = "2026-12-08T14:40:00Z";
export const SYNC_FAILED = "GitHub returned 403 for n8watkins/scribe-notes.";
const BACKUP_FAILED = "GitHub returned 404 for n8watkins/scribe-notes. Install the Scribe Local Backup app on it.";

// Runs after mock-ipc.js: the commands it does not answer, in both of its
// ways (Tauri's internals in Chromium, `fetch` to ipc.localhost in today's
// real app). The scenario's `githubScene` is the scene.
export const EXTRA_MOCK = `(() => {
  const scenario = window.__SCRIBE_SCENARIO || {};
  const scene = scenario.githubScene || "connected";
  const connected = (scenario.github || "connected") === "connected";
  let synced = false;
  const attempt = (over) => Object.assign({
    completedAt: ${JSON.stringify(LAST_BACKUP)},
    outcome: "success",
    source: "automatic",
    repo: ${JSON.stringify(REPO)},
    syncedItems: 5,
    filesWritten: 6,
    errorCode: null,
    errorMessage: null,
  }, over);
  const answers = {
    github_device_start: () => ({ ok: {
      deviceCode: "invented-device-code",
      userCode: "WDJB-MJHT",
      verificationUri: "https://github.com/login/device",
      expiresInSecs: 900,
      intervalSecs: 5,
    } }),
    // The user never answers on GitHub's page.
    github_device_poll: () => ({ never: true }),
    github_device_cancel: () => ({ ok: null }),
    // A backup, failed or not, is recorded as the last attempt (as
    // \`record_sync_attempt\` does).
    github_sync_now: () => {
      synced = true;
      if (scene === "failed") return { error: { code: "github_sync_failed", message: ${JSON.stringify(SYNC_FAILED)} } };
      return { ok: { syncedNotes: 5, filesWritten: 6 } };
    },
    github_sync_activity: () => {
      if (!connected) return { ok: null };
      if (synced && scene === "failed") return { ok: attempt({ completedAt: ${JSON.stringify(SYNCED_AT)}, source: "manual", outcome: "error", syncedItems: 0, filesWritten: 0, errorCode: "github_sync_failed", errorMessage: ${JSON.stringify(SYNC_FAILED)} }) };
      if (synced) return { ok: attempt({ completedAt: ${JSON.stringify(SYNCED_AT)}, source: "manual" }) };
      if (scene === "failed") return { ok: attempt({ outcome: "error", syncedItems: 0, filesWritten: 0, errorCode: "github_backup_failed", errorMessage: ${JSON.stringify(BACKUP_FAILED)} }) };
      return { ok: attempt({}) };
    },
  };
  const answer = (cmd) => {
    const a = answers[cmd]();
    return a.never ? new Promise(() => {}) : Promise.resolve(a);
  };
  const internals = window.__TAURI_INTERNALS__;
  if (internals && internals.invoke && !scenario.realShell) {
    const invoke = internals.invoke;
    internals.invoke = async (cmd, args, options) => {
      if (cmd in answers) {
        const a = await answer(cmd);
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
      const a = await answer(cmd);
      (window.__SCRIBE_ANSWERED = window.__SCRIBE_ANSWERED || []).push(cmd);
      return new Response(JSON.stringify(a.error ? a.error : a.ok), {
        status: 200,
        headers: { "Content-Type": "application/json", "Tauri-Response": a.error ? "error" : "ok" },
      });
    }
    return fetch0(input, init);
  };
})();`;

// Opens GitHub backup on `page` (already loaded with the scenario) and
// brings it to `scene`; leaves nothing hovered and no caret in a field.
export async function stage(page, scene, width, height) {
  await page.locator("nav.nav-list button.nav-item", { hasText: "GitHub backup" }).first().click();
  await page.locator(".sync-destination-head").first().waitFor({ timeout: 15000 });
  if (scene === "connected" || scene === "compact" || scene === "narrow" || scene === "synced" || scene === "failed" || scene === "nothing-selected") {
    await page.locator(".sync-health-grid").waitFor({ timeout: 15000 });
  }
  if (scene === "signing-in") {
    await page.locator("button", { hasText: "Connect GitHub" }).click();
    await page.locator(".sync-device-flow").waitFor({ timeout: 15000 });
  }
  if (scene === "synced" || scene === "failed") {
    await page.locator("button", { hasText: "Sync now" }).click();
    await page.locator(".sync-status-line").first().waitFor({ timeout: 15000 });
  }
  if (scene === "nothing-selected") {
    await page.locator('button.toggle[aria-label="Back up notes"]').click();
    await page.locator("text=Choose at least one backup type to run a manual backup.").waitFor({ timeout: 15000 });
  }
  await page.evaluate(() => document.fonts.ready);
  await page.mouse.move(width - 2, height - 2);
  await page.evaluate(() => document.activeElement && document.activeElement.blur && document.activeElement.blur());
  await page.waitForTimeout(900);
}

// The boxes the Windows look compares, by name, as the native page names
// them (tests/github_backup_pictures.rs, `write_geometry`): a selector, which
// of the elements it finds (`nth`), and an element inside it (`inner`, its
// own `nth`). `only` and `not` name the scenes that have the box; each
// scene's count is what the table says it shows, so a box that is missing
// on one side is counted missing, not dropped.
const connectedScenes = ["connected", "synced", "failed", "nothing-selected"];
const box = (name, selector, over = {}) => ({ name, selector, nth: 0, innerNth: 0, only: null, not: [], ...over });
export const BOXES = [
  box("connection", "main .panel-card", { nth: 0 }),
  box("what", "main .panel-card", { nth: 1, only: connectedScenes }),
  box("status", "main .panel-card", { nth: 2, only: connectedScenes }),
  box("head", "main .sync-destination-head"),
  box("chip", "main .sync-destination-icon"),
  box("state", "main .sync-destination-state .pill"),
  box("dot", "main .sync-destination-state .status-dot", { only: connectedScenes }),
  // "This build isn't configured" and the line above Connect GitHub.
  box("hint", "main .panel-card", { nth: 0, inner: "p.vocab-hint", only: ["disconnected", "unconfigured"] }),
  box("connect", "main .panel-card", { nth: 0, inner: ".primary-button", only: ["disconnected"] }),
  box("flow", "main .sync-device-flow", { only: ["signing-in"] }),
  box("code", "main .sync-device-flow .pill", { only: ["signing-in"] }),
  box("cancel", "main .sync-device-flow .secondary-button", { only: ["signing-in"] }),
  box("account", "main .panel-card", { nth: 0, inner: ".settings-row", only: connectedScenes }),
  box("disconnect", "main .panel-card", { nth: 0, inner: ".secondary-button", only: connectedScenes }),
  box("repository", "main .panel-card", { nth: 1, inner: ".settings-row", innerNth: 0, only: connectedScenes }),
  box("repo field", 'main input[aria-label="GitHub repository"]', { only: connectedScenes }),
  box("notes row", "main .panel-card", { nth: 1, inner: ".settings-row", innerNth: 1, only: connectedScenes }),
  box("notes switch", 'main button.toggle[aria-label="Back up notes"]', { only: connectedScenes }),
  box("transcripts row", "main .panel-card", { nth: 1, inner: ".settings-row", innerNth: 2, only: connectedScenes }),
  box("transcripts switch", 'main button.toggle[aria-label="Back up all transcripts"]', { only: connectedScenes }),
  box("sync", "main .panel-card", { nth: 1, inner: ".secondary-button", only: connectedScenes }),
  box("what hint", "main .panel-card", { nth: 1, inner: ".sync-inline-hint", only: ["nothing-selected"] }),
  box("health 0", "main .sync-health-item", { nth: 0, only: connectedScenes }),
  box("health 1", "main .sync-health-item", { nth: 1, only: connectedScenes }),
  box("health 2", "main .sync-health-item", { nth: 2, only: connectedScenes }),
  box("persisted error", "main .sync-persisted-error", { only: ["failed"] }),
  box("status hint", "main .panel-card", { nth: 2, inner: ".sync-inline-hint", only: connectedScenes }),
  box("line 0", "main .sync-status-line", { nth: 0, only: ["synced", "failed"] }),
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
      if (el && b.inner) el = el.querySelectorAll(b.inner)[b.innerNth] ?? null;
      if (!el) continue;
      const r = el.getBoundingClientRect();
      found[b.name] = [r.x, r.y, r.width, r.height].map((v) => Math.round(v * 100) / 100);
    }
    return found;
  }, wanted);
  return { expected: wanted.length, boxes };
}
