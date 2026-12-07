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
  const where = process.env.PLAYWRIGHT ?? "/home/natkins/.npm-global/lib/node_modules/playwright";
  return require(where);
}

/** Starts Vite on `port` and resolves once it answers. */
export async function serve(port) {
  const vite = spawn(path.join(app, "node_modules/.bin/vite"), ["--port", String(port), "--strictPort"], {
    cwd: app,
    stdio: "ignore",
  });
  for (let i = 0; i < 200; i++) {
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
  return chromium.launch({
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
