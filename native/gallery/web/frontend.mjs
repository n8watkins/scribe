// Today's frontend (app/) served by its own Vite on a port of this lane's
// range, with the repo's mocked Tauri IPC, in headless Chromium: muted, no
// window on screen. Shared by the survey and the capture.
import { spawn } from "node:child_process";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";
import { fileURLToPath } from "node:url";

const require = createRequire(import.meta.url);
const here = path.dirname(fileURLToPath(import.meta.url));
export const app = path.resolve(here, "../../../app");
const MOCK = readFileSync(path.join(here, "mock-ipc.js"), "utf8");
// Inter, the font the golden pictures use, under the family name the CSS
// asks for first, so both sides draw the same glyphs.
const INTER = readFileSync(path.join(here, "../fonts/Inter-VariableFont.ttf")).toString("base64");

function playwright() {
  // On CI the "Install Playwright" step sets it; there, no fallback to the
  // developer machine's global install, so a failed install says so.
  if (!process.env.PLAYWRIGHT && process.env.CI) {
    throw new Error("PLAYWRIGHT is not set: the step that installs Playwright did not finish");
  }
  const where = process.env.PLAYWRIGHT ?? "/home/natkins/.npm-global/lib/node_modules/playwright";
  return require(where);
}

/** Starts Vite on `port` and resolves once it answers. */
export async function serve(port) {
  // On the address the pages are opened at: where `localhost` is IPv6
  // first, Vite's default would not answer on 127.0.0.1.
  const vite = spawn(path.join(app, "node_modules/.bin/vite"), ["--port", String(port), "--strictPort", "--host", "127.0.0.1"], {
    cwd: app,
    stdio: "ignore",
  });
  // A first start on a runner bundles the app's dependencies: up to 90 s.
  for (let i = 0; i < 600; i++) {
    try {
      const res = await fetch(`http://127.0.0.1:${port}/`);
      if (res.ok) return vite;
    } catch {}
    await new Promise((r) => setTimeout(r, 150));
  }
  vite.kill();
  throw new Error(`Vite did not answer on ${port}`);
}

export async function launch() {
  const { chromium } = playwright();
  // Playwright hides scroll bars by default; today's are part of the look.
  // PLAYWRIGHT_CHANNEL=msedge uses the Edge a Windows runner has, so no
  // browser is downloaded there.
  return chromium.launch({
    channel: process.env.PLAYWRIGHT_CHANNEL || undefined,
    headless: true,
    args: ["--mute-audio", "--font-render-hinting=none", "--disable-lcd-text"],
    ignoreDefaultArgs: ["--hide-scrollbars"],
  });
}

/** A page of the app in `scenario` (mock-ipc.js), at 960 x 680. */
export async function openApp(browser, port, scenario = {}, scale = 1) {
  const context = await browser.newContext({ viewport: { width: 960, height: 680 }, deviceScaleFactor: scale });
  const page = await context.newPage();
  page.on("pageerror", (e) => console.error("page error:", e.message));
  await page.addInitScript({ content: `window.__SCRIBE_SCENARIO=${JSON.stringify(scenario)};\n${MOCK}` });
  await page.goto(`http://127.0.0.1:${port}/`);
  await page.addStyleTag({
    content: `@font-face { font-family: Inter; src: url(data:font/ttf;base64,${INTER}) format("truetype"); font-weight: 100 900; }`,
  });
  await page.evaluate(() => document.fonts.ready);
  await page.waitForTimeout(800);
  return page;
}

/** Opens a sidebar page by its label. */
export async function nav(page, label) {
  await page.locator("nav.nav-list button.nav-item", { hasText: label }).first().click();
  await page.mouse.move(1, 679);
  await page.waitForTimeout(300);
}

// ---- today's real app ----
// Scribe's own exe on Windows, its WebView2 reached through the debugging
// port a test build opens (app/e2e/windows/webview_debug_config.py). The
// page is the app's real, built frontend in the app's real window, drawn by
// WebView2 with the fonts Windows has; only the backend's answers are the
// fixture's (mock-ipc.js, `realShell`), so every control and state exists.

/** Connects to the running app's WebView2. */
export async function attach(cdpUrl) {
  const { chromium } = playwright();
  let last;
  for (let i = 0; i < 60; i++) {
    try {
      return await chromium.connectOverCDP(cdpUrl);
    } catch (e) {
      last = e;
      await new Promise((r) => setTimeout(r, 1000));
    }
  }
  throw new Error(`No WebView2 answered on ${cdpUrl}: ${last?.message}`);
}

const attached = new WeakMap();

/**
 * The app's main window as a page in `scenario`, laid out at 960 x 680 CSS
 * pixels and drawn at `scale` device pixels each, whatever the size of the
 * window on the runner's screen. Reloads the page with the scenario; the
 * same page serves every scenario in turn.
 */
export async function attachApp(browser, scenario = {}, scale = 1) {
  const context = browser.contexts()[0];
  if (!context) throw new Error("The app's WebView2 has no browser context");
  let page;
  for (let i = 0; i < 60 && !page; i++) {
    // The pill is a second page of the same browser.
    page = context.pages().find((p) => !p.url().includes("view=pill") && /^https?:\/\/tauri\.localhost\//.test(p.url()));
    if (!page) await new Promise((r) => setTimeout(r, 500));
  }
  if (!page) throw new Error(`No page is Scribe's main window: ${context.pages().map((p) => p.url()).join(", ")}`);
  let state = attached.get(page);
  if (!state) {
    state = { cdp: await context.newCDPSession(page), script: null };
    // A session's scripts for new documents run only while its Page domain
    // is enabled.
    await state.cdp.send("Page.enable");
    attached.set(page, state);
    page.on("pageerror", (e) => console.error("page error:", e.message));
  }
  const { cdp } = state;
  // The layout's size only. The scale is never emulated (0 keeps the real
  // one): a real window's WebView2 keeps drawing at its own scale whatever
  // is asked here, so the pictures came out at 100%. The app must already
  // be drawing at `scale`: 1 on the runner's display, or a build started
  // with `--force-device-scale-factor` for another.
  await cdp.send("Emulation.setDeviceMetricsOverride", { width: 960, height: 680, deviceScaleFactor: 0, mobile: false });
  // `:focus` and its ring are drawn although the window is not the one in
  // front on the runner's desktop.
  await cdp.send("Emulation.setFocusEmulationEnabled", { enabled: true });
  if (state.script) await cdp.send("Page.removeScriptToEvaluateOnNewDocument", { identifier: state.script });
  const source = `window.__SCRIBE_SCENARIO=${JSON.stringify({ ...scenario, realShell: true })};\n${MOCK}`;
  state.script = (await cdp.send("Page.addScriptToEvaluateOnNewDocument", { source })).identifier;
  await page.reload();
  await page.locator("nav.nav-list button.nav-item").first().waitFor({ timeout: 30000 });
  await page.evaluate(() => document.fonts.ready);
  await page.waitForTimeout(800);
  const seen = await page.evaluate(() => ({
    answered: (window.__SCRIBE_ANSWERED || []).length,
    scenario: typeof window.__SCRIBE_SCENARIO,
    fetch: String(window.fetch).slice(0, 60),
    internals: Object.keys(window.__TAURI_INTERNALS__ || {}).join(","),
    url: location.href,
    scale: window.devicePixelRatio,
    size: [window.innerWidth, window.innerHeight],
  }));
  if (!seen.answered) throw new Error(`The fixture answered no command in the real app, so its page is talking to the real backend: ${JSON.stringify(seen)}`);
  if (Math.abs(seen.scale - scale) > 0.001) throw new Error(`The app draws at ${seen.scale * 100}%, not the ${scale * 100}% asked for: its pictures would be the wrong size`);
  if (seen.size[0] !== 960 || seen.size[1] !== 680) throw new Error(`The page is laid out at ${seen.size.join(" x ")}, not 960 x 680`);
  return page;
}

/**
 * The fonts WebView2 really drew `selector`'s text in (the platform's names
 * for them), and the ascent and descent it uses for that element's font, in
 * units of 2048 to the em (the canvas measures them at 2048 px).
 */
export async function drawnFont(page, selector) {
  const cdp = attached.get(page)?.cdp ?? (await page.context().newCDPSession(page));
  // The element that holds the text itself: the fonts are reported for an
  // element's own text.
  const marked = await page.evaluate((sel) => {
    const root = document.querySelector(sel);
    if (!root) return false;
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    for (let n = walker.nextNode(); n; n = walker.nextNode()) {
      if (!n.textContent.trim()) continue;
      document.querySelectorAll("[data-font-probe]").forEach((e) => e.removeAttribute("data-font-probe"));
      n.parentElement.setAttribute("data-font-probe", "");
      return true;
    }
    return false;
  }, selector);
  if (!marked) throw new Error(`No text in ${selector}`);
  await cdp.send("DOM.enable");
  await cdp.send("CSS.enable");
  const { root } = await cdp.send("DOM.getDocument", { depth: 0 });
  const { nodeId } = await cdp.send("DOM.querySelector", { nodeId: root.nodeId, selector: "[data-font-probe]" });
  if (!nodeId) throw new Error(`No element matches ${selector}`);
  const { fonts } = await cdp.send("CSS.getPlatformFontsForNode", { nodeId });
  const measured = await page.evaluate(() => {
    const style = getComputedStyle(document.querySelector("[data-font-probe]"));
    const g = document.createElement("canvas").getContext("2d");
    g.font = `${style.fontStyle} ${style.fontWeight} 2048px ${style.fontFamily}`;
    const m = g.measureText("Hxg");
    return { css: style.fontFamily, weight: style.fontWeight, size: style.fontSize, ascent: m.fontBoundingBoxAscent, descent: m.fontBoundingBoxDescent };
  });
  // How wide the gallery's probe text is in each of those families here, at
  // 40 px, by weight (`FontProbe` in ui/gallery.slint). Slint finding the
  // same width at 400 is how the gallery knows it drew the same font, also
  // when that font is the one it falls back to; 760 as wide as 700 says
  // the family has fixed weights and the nearest one is drawn.
  const probe = await page.evaluate((families) => {
    const g = document.createElement("canvas").getContext("2d");
    const out = {};
    for (const family of families) {
      out[family] = {};
      for (const weight of [400, 650, 700, 750, 760, 780, 800]) {
        g.font = `${weight} 40px "${family}"`;
        out[family][weight] = g.measureText("Handgloves 0123 Qq").width;
      }
    }
    return out;
  }, [...new Set(fonts.map((f) => f.familyName))]);
  return { ...measured, units: 2048, probe, platform: fonts.map((f) => ({ family: f.familyName, postScriptName: f.postScriptName, glyphs: f.glyphCount })) };
}

/**
 * Puts an element of the real app into `:hover`, `:active`, `:focus` or
 * `:focus-visible` the way DevTools' "force state" does, and returns the
 * undo. A real window takes its pointer and keys from the desktop, where
 * the capture has neither: a pointer moved or a key pressed through the
 * debugger does not reliably reach a window that is not in front (the first
 * Windows run drew no focus ring and no tooltip on today's side).
 */
export async function forceState(page, locator, classes) {
  const cdp = attached.get(page)?.cdp;
  if (!cdp) throw new Error("forceState is for a page of the real app");
  await cdp.send("DOM.enable");
  await cdp.send("CSS.enable");
  await locator.evaluate((el) => el.setAttribute("data-kit-force", ""));
  const { root } = await cdp.send("DOM.getDocument", { depth: 0 });
  const { nodeId } = await cdp.send("DOM.querySelector", { nodeId: root.nodeId, selector: "[data-kit-force]" });
  await locator.evaluate((el) => el.removeAttribute("data-kit-force"));
  if (!nodeId) throw new Error("The element to put in a state was not found");
  await cdp.send("CSS.forcePseudoState", { nodeId, forcedPseudoClasses: classes });
  return () => cdp.send("CSS.forcePseudoState", { nodeId, forcedPseudoClasses: [] });
}
