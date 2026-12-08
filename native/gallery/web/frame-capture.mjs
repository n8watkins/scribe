// Today's main window frame, for the Stage 3 comparison with the native
// one (native/scripts/frame.ps1 -Look). Scribe's real exe on Windows, its
// WebView2 reached through the debugging port of a test build, the
// backend's answers the fixture's (mock-ipc.js), laid out at the size the
// native window is shown at, in every theme:
//
//   <out>/<theme>-full.png   the window as it is, Home page and all;
//   <out>/<theme>.png        the same with the page's own content hidden
//                            (its box stays): the frame alone, which is
//                            what the native window draws until Stage 4;
//   <out>/geometry.json      where the frame's parts are, in CSS pixels.
//
// Usage: node frame-capture.mjs --cdp http://127.0.0.1:9222 --out <folder>
//          --width 1120 --height 760 [--scale 1]
import { mkdirSync, writeFileSync, readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { attach } from "./frontend.mjs";

const args = process.argv.slice(2);
const arg = (flag) => (args.includes(flag) ? args[args.indexOf(flag) + 1] : undefined);
const CDP = arg("--cdp");
const OUT = arg("--out");
const WIDTH = Number(arg("--width") ?? 1120);
const HEIGHT = Number(arg("--height") ?? 760);
const SCALE = Number(arg("--scale") ?? 1);
if (!CDP || !OUT) throw new Error("usage: node frame-capture.mjs --cdp <url> --out <folder> [--width 1120] [--height 760] [--scale 1]");
mkdirSync(OUT, { recursive: true });

const here = path.dirname(fileURLToPath(import.meta.url));
const MOCK = readFileSync(path.join(here, "mock-ipc.js"), "utf8");
const THEMES = ["midnight", "ocean", "slate", "emerald", "violet", "daylight", "custom"];
// The custom theme the gallery and the native proof use.
const CUSTOM = { background: "#1a1410", surface: "#2a2018", accent: "#f59e0b", text: "#fef3c7", textMuted: "#d6b98c" };

const browser = await attach(CDP);
const context = browser.contexts()[0];
if (!context) throw new Error("The app's WebView2 has no browser context");
let page;
for (let i = 0; i < 60 && !page; i++) {
  page = context.pages().find((p) => !p.url().includes("view=pill") && /^https?:\/\/tauri\.localhost\//.test(p.url()));
  if (!page) await new Promise((r) => setTimeout(r, 500));
}
if (!page) throw new Error(`No page is Scribe's main window: ${context.pages().map((p) => p.url()).join(", ")}`);
const cdp = await context.newCDPSession(page);
await cdp.send("Page.enable");
await cdp.send("Emulation.setDeviceMetricsOverride", { width: WIDTH, height: HEIGHT, deviceScaleFactor: 0, mobile: false });

const geometry = {};
let script = null;
for (const theme of THEMES) {
  if (script) await cdp.send("Page.removeScriptToEvaluateOnNewDocument", { identifier: script });
  const scenario = { theme, customTheme: CUSTOM, developer: false, status: "Idle", realShell: true };
  const source = `window.__SCRIBE_SCENARIO=${JSON.stringify(scenario)};\n${MOCK}`;
  script = (await cdp.send("Page.addScriptToEvaluateOnNewDocument", { source })).identifier;
  await page.reload();
  await page.locator("nav.nav-list button.nav-item").first().waitFor({ timeout: 30000 });
  await page.evaluate(() => document.fonts.ready);
  // No pointer over the window: nothing hovered.
  await page.mouse.move(WIDTH - 2, HEIGHT - 2);
  await page.waitForTimeout(900);
  const seen = await page.evaluate(() => ({
    answered: (window.__SCRIBE_ANSWERED || []).length,
    theme: document.documentElement.getAttribute("data-theme"),
    scale: window.devicePixelRatio,
    size: [window.innerWidth, window.innerHeight],
  }));
  if (!seen.answered) throw new Error(`The fixture answered no command: ${JSON.stringify(seen)}`);
  if (seen.theme !== theme) throw new Error(`The page shows ${seen.theme}, not ${theme}`);
  if (Math.abs(seen.scale - SCALE) > 0.001) throw new Error(`The app draws at ${seen.scale * 100}%, not ${SCALE * 100}%`);
  if (seen.size[0] !== WIDTH || seen.size[1] !== HEIGHT) throw new Error(`The page is ${seen.size.join(" x ")}, not ${WIDTH} x ${HEIGHT}`);
  await page.screenshot({ path: path.join(OUT, `${theme}-full.png`) });
  // The frame alone: the page's content, the toasts and the error line
  // hidden, their boxes kept so nothing moves.
  await page.evaluate(() => {
    const style = document.createElement("style");
    style.id = "frame-only";
    style.textContent = `.view, .view *, .toast-stack, .toast-stack *, .inline-error, .inline-error * { visibility: hidden !important; }`;
    document.head.append(style);
  });
  await page.waitForTimeout(300);
  await page.screenshot({ path: path.join(OUT, `${theme}.png`) });
  if (theme === "midnight") {
    Object.assign(
      geometry,
      await page.evaluate(() => {
        const box = (el) => {
          if (!el) return null;
          const r = el.getBoundingClientRect();
          return [r.x, r.y, r.width, r.height].map((v) => Math.round(v * 100) / 100);
        };
        return {
          titlebar: box(document.querySelector(".titlebar")),
          brand: box(document.querySelector(".titlebar-brand")),
          mark: box(document.querySelector(".titlebar-mark")),
          windowButtons: [...document.querySelectorAll(".win-ctl")].map((b) => ({ label: b.getAttribute("aria-label"), box: box(b) })),
          sidebar: box(document.querySelector(".sidebar")),
          search: box(document.querySelector(".settings-search-field")),
          groups: [...document.querySelectorAll(".nav-group-label")].map((g) => ({ label: g.textContent, box: box(g) })),
          entries: [...document.querySelectorAll(".nav-item")].map((b) => ({ label: b.textContent.trim(), box: box(b) })),
          heading: box(document.querySelector(".topbar h1")),
          start: box(document.querySelector(".topbar-actions .primary-button")),
          font: getComputedStyle(document.querySelector(".nav-item")).fontFamily,
          // The text's look as today's draws it, for the comparison with
          // what the Slint frame asks for.
          styles: (() => {
            const pick = (el, pseudo) => {
              if (!el) return null;
              const s = getComputedStyle(el, pseudo);
              return { color: s.color, fontSize: s.fontSize, fontWeight: s.fontWeight, letterSpacing: s.letterSpacing, fontFamily: s.fontFamily, textTransform: s.textTransform, lineHeight: s.lineHeight };
            };
            return {
              entry: pick(document.querySelector(".nav-item:not(.active)")),
              activeEntry: pick(document.querySelector(".nav-item.active")),
              groupHeading: pick(document.querySelector(".nav-group-label")),
              searchPlaceholder: pick(document.querySelector(".settings-search-field input"), "::placeholder"),
              searchKey: pick(document.querySelector(".settings-search-field kbd")),
              heading: pick(document.querySelector(".topbar h1")),
              brand: pick(document.querySelector(".titlebar-brand")),
            };
          })(),
          // Each entry's text run: the box of its text node, in CSS pixels.
          textRuns: [...document.querySelectorAll(".nav-item")].map((b) => {
            const node = [...b.childNodes].find((n) => n.nodeType === 3 && n.textContent.trim());
            if (!node) return null;
            const range = document.createRange();
            range.selectNodeContents(node);
            const r = range.getBoundingClientRect();
            return { label: node.textContent.trim(), box: [r.x, r.y, r.width, r.height].map((v) => Math.round(v * 100) / 100) };
          }),
        };
      }),
    );
  }
  console.log(`today's frame, ${theme}: ${WIDTH} x ${HEIGHT} at ${SCALE * 100}%`);
}
writeFileSync(path.join(OUT, "geometry.json"), JSON.stringify(geometry, null, 2));
await browser.close().catch(() => {});
