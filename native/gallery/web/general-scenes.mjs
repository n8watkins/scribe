// Today's General page in the states the native proofs picture beside it
// (native/scripts/general.ps1 -Look, native/tests/general_pictures.rs), for
// the capture of today's real app (frame-capture.mjs) and the comparison in
// headless Chromium (general-boxes.mjs).
//
// Each state is reached as a person reaches it, on the fixture IPC
// (mock-ipc.js) with the update engine's states the native proofs show.

// The scenes, in the order the native proofs draw them.
export const SCENES = ["default", "update", "error", "compact", "narrow"];

// The error the refused save gives, on both sides.
export const ERROR = "Could not change launch at startup.";

// The window size of `scene` when the look's own size is `width` x
// `height`: `compact` is the Compact window, `narrow` one column.
export function sizeOf(scene, width, height) {
  if (scene === "compact") return [960, 660];
  if (scene === "narrow") return [860, 660];
  return [width, height];
}

// What the scenario adds for `scene`: the update on offer, or a refused
// save. `states` is `scribe-update-proof --states`.
export function scenarioFor(scene, states) {
  const out = {};
  if (scene === "update") {
    if (!states?.states?.available) throw new Error("No engine state 'available' in the update states");
    out.updateState = states.states.available;
  }
  if (scene === "error") out.failPatch = ERROR;
  return out;
}

// Opens General on `page` (already loaded with the scenario) and brings it
// to `scene`; leaves nothing hovered and no focus on a control.
export async function stage(page, scene, width, height) {
  await page.locator("nav.nav-list button.nav-item", { hasText: "General" }).first().click();
  await page.locator(".view-general .general-grid").first().waitFor({ timeout: 15000 });
  if (scene === "update") await page.locator(".view-general .about-update-notes").first().waitFor({ timeout: 15000 });
  if (scene === "error") {
    await page.locator('.view-general button.toggle[aria-label="Launch at startup"]').click();
    await page.locator(".inline-error").first().waitFor({ timeout: 15000 });
  }
  await page.evaluate(() => document.fonts.ready);
  await page.mouse.move(width - 2, height - 2);
  await page.evaluate(() => document.activeElement && document.activeElement.blur && document.activeElement.blur());
  await page.waitForTimeout(900);
}

// The switches of the "App" card, in today's order.
export const SWITCHES = ["Launch at startup", "Minimize to tray", "Open Scribe hotkey hides it", "Notifications", "Sounds", "Developer settings"];

// Where the page's parts are, in CSS pixels.
export async function geometry(page) {
  return page.evaluate((switches) => {
    const box = (el) => {
      if (!el) return null;
      const r = el.getBoundingClientRect();
      return [r.x, r.y, r.width, r.height].map((v) => Math.round(v * 100) / 100);
    };
    const q = (s) => document.querySelector(s);
    const cards = document.querySelectorAll(".view-general .general-grid > article");
    const button = (text) => [...document.querySelectorAll(".view-general .about-block-actions button")].find((b) => b.textContent.trim().startsWith(text));
    const rows = {};
    const toggles = {};
    for (const label of switches) {
      rows[label] = box(cards[0]?.querySelector(`.settings-row[data-setting="${label}"]`));
      toggles[label] = box(cards[0]?.querySelector(`button.toggle[aria-label="${label}"]`));
    }
    return {
      grid: box(q(".view-general .general-grid")),
      app: box(cards[0]),
      updates: box(cards[1]),
      rows,
      toggles,
      block: box(q(".view-general .updates-block")),
      notes: box(q(".view-general .about-update-notes")),
      install: box(button("Install v") || button("Download v")),
      check: box(button("Check for updates")),
      releases: box(button("View releases")),
      autoCheck: box(q('.view-general button.toggle[aria-label="Automatically check for updates"]')),
      autoInstall: box(q('.view-general button.toggle[aria-label="Install updates automatically"]')),
      error: box(q(".inline-error")),
      refresh: box(q(".inline-error button")),
    };
  }, SWITCHES);
}

// How many boxes each scene compares: the two cards, the six rows and their
// switches, Check for updates, View releases and the two update switches;
// with an update on offer also Install and the notes box, with the error
// line also the line and its Refresh.
export const EXPECTED = { default: 18, update: 20, error: 20, compact: 18, narrow: 18 };

// Today's boxes that are measured but have no native box to compare with.
export const UNPAIRED = {
  grid: "today's two-card grid, a layout box with no accessible node natively; its edges are the cards'",
  block: "today's updates block inside the card, a layout box with no accessible node natively; its edges are its buttons' and the notes'",
};

// Today's box (from `geometry`) and the native one (by the name
// `write_geometry` in native/tests/general_pictures.rs gives it) for each
// part. A part today's scene does not show is left out (`leftOut` says
// which and why).
export function pairs(g, n) {
  const out = allPairs(g, n);
  for (const k of Object.keys(out)) if (!out[k][0]) delete out[k];
  return out;
}

// Every box not compared in a scene, with the reason.
export function leftOut(g) {
  const out = Object.entries(allPairs(g, {}))
    .filter(([, [t]]) => !t)
    .map(([k]) => `${k}: not shown in this scene`);
  for (const [k, why] of Object.entries(UNPAIRED)) out.push(`${k}: ${why}`);
  return out;
}

function allPairs(g, n) {
  const out = {
    appCard: [g.app, n["App (Groupbox)"]],
    updatesCard: [g.updates, n["Updates (Groupbox)"]],
    notes: [g.notes, n["Release notes (Groupbox)"]],
    install: [g.install, n["install (Button)"]],
    checkForUpdates: [g.check, n["Check for updates (Button)"]],
    viewReleases: [g.releases, n["View releases (Button)"]],
    autoCheck: [g.autoCheck, n["Automatically check for updates (Switch)"]],
    autoInstall: [g.autoInstall, n["Install updates automatically (Switch)"]],
    errorLine: [g.error, n["error line"]],
    refresh: [g.refresh, n["Refresh (Button)"]],
  };
  for (const label of SWITCHES) {
    out[`row ${label}`] = [g.rows?.[label], n[`${label} (Groupbox)`]];
    out[`switch ${label}`] = [g.toggles?.[label], n[`${label} (Switch)`]];
  }
  return out;
}

// How far apart two boxes are, edge by edge (left, top, right, bottom), in
// device pixels.
export function apart(t, n, scale) {
  if (!t || !n) return null;
  const edges = (b) => [b[0], b[1], b[0] + b[2], b[1] + b[3]];
  const [a, b] = [edges(t), edges(n)];
  return a.map((v, i) => Math.round((b[i] - v) * scale * 100) / 100);
}
