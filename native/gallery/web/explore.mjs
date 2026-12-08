// A survey for the kit's authors: which controls each page of today's
// frontend has, how many and how large. Usage: node explore.mjs
import { launch, nav, openApp, serve } from "./frontend.mjs";

const PORT = 4711;
const PAGES = ["Home", "History", "Transcribe a file", "Dictation", "Words", "Microphone", "Models & language", "Hotkeys", "Local AI", "GitHub backup", "Your data", "Appearance", "General", "Developer", "About"];
const SELECTORS = [".primary-button", ".secondary-button", ".ghost-button", ".compact-action", ".secondary-button.danger", ".icon-button", ".text-button", ".setting-more", ".toggle", "input[type=text]", "input:not([type])", "input[type=number]", "textarea", "select", "input[type=checkbox]", "input[type=radio]", ".segmented-control", ".settings-row", ".history-row", ".device-row", ".model-row", ".panel-card", ".settings-tab", ".search-field", "input[type=color]", "input[type=date]", "input[type=file]", ".progress-track", ".meter", ".pill", "kbd", ".inline-error", ".error-panel", ".pending-panel", ".empty-state", "details", ".theme-card", ".status-dot", ".accordion-toggle", ".replacement-remove", ".choice-row", ".replacements-search", ".hotkeys-bind", ".toast-notice", "code", "[role=progressbar]"];

const vite = await serve(PORT);
const browser = await launch();
try {
  const page = await openApp(browser, PORT, { developer: true });
  for (const name of PAGES) {
    await nav(page, name);
    const found = await page.evaluate((sels) => sels.map((s) => {
      const els = [...document.querySelectorAll(`main ${s}`)];
      if (!els.length) return null;
      const r = els[0].getBoundingClientRect();
      return `${s} x${els.length} first ${Math.round(r.width)}x${Math.round(r.height)} "${(els[0].innerText || els[0].value || "").slice(0, 40).replace(/\n/g, " | ")}"`;
    }).filter(Boolean), SELECTORS);
    console.log(`== ${name}\n  ${found.join("\n  ")}`);
  }
  console.log("unmocked:", (await page.evaluate(() => [...(window.__SCRIBE_UNMOCKED || [])])).join(", "));
} finally {
  await browser.close();
  vite.kill();
}
