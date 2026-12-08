// Today's controls, captured from the real frontend: app/ served by its own
// Vite with the repo's mocked IPC, in headless Chromium (muted, no window),
// each control on the page that uses it, in each state the gallery draws,
// in every theme. Writes `<out>/<control>/<state>-<theme>.png` and
// `<out>/backdrops.json` (the color behind each control, for the gallery's
// comparison render).
//
// Usage: node capture.mjs --out <folder> [--scale 2] [--theme midnight] [--only <control>]
//          [--port <n>] [--cdp http://127.0.0.1:9222]
//
// With --cdp the controls come from today's real app instead: Scribe's own
// exe on Windows, its WebView2 reached through the debugging port of a test
// build (frontend.mjs, `attachApp`), drawn in the fonts Windows has. It
// then also writes `<out>/fonts.json`: the font families WebView2 drew and
// their ascent and descent, for the gallery to draw the kit in the same
// (`scribe-native-gallery --fonts`), and a control that cannot be captured
// is listed in `<out>/failures.json` instead of ending the run.
import { mkdirSync, writeFileSync, readFileSync, existsSync } from "node:fs";
import path from "node:path";
import { attach, attachApp, drawnFont, forceState, launch, nav, openApp, serve } from "./frontend.mjs";

const args = process.argv.slice(2);
const arg = (flag) => (args.includes(flag) ? args[args.indexOf(flag) + 1] : undefined);
const OUT = arg("--out");
if (!OUT) throw new Error("usage: node capture.mjs --out <folder> [--scale 2] [--theme <name>] [--only <control>]");
const SCALE = Number(arg("--scale") ?? 1);
const CDP = arg("--cdp");
const PORT = Number(arg("--port") ?? 4712);
// The padding around a control, as the gallery's cells have (`pad`).
const PAD = 10;
const THEMES = ["midnight", "ocean", "slate", "emerald", "violet", "daylight", "custom"];
// The custom theme the gallery uses (src/lib.rs, `CUSTOM`).
const CUSTOM = { background: "#1a1410", surface: "#2a2018", accent: "#f59e0b", text: "#fef3c7", textMuted: "#d6b98c" };

import { CONTROLS } from "./controls.mjs";

async function prepare(page, spec) {
  await nav(page, spec.page);
  if (spec.before) await spec.before(page);
  let loc = page.locator(spec.sel);
  if (spec.text) loc = loc.filter({ hasText: spec.text });
  loc = loc.first();
  await loc.scrollIntoViewIfNeeded();
  // Pin the element: a state can change what the selector matches.
  await loc.evaluate((el) => el.setAttribute("data-kit-capture", ""));
  loc = page.locator("[data-kit-capture]");
  // The control alone over the page: every other element is hidden (its
  // box stays, so nothing moves), so a picture holds no sliver of a
  // neighbor and the kit's picture, drawn alone, shows the same thing.
  // The page itself is its theme color, flat: its two glows would make the
  // surround differ with the control's place on the page, which the kit
  // cannot copy. `hideInside` hides parts of the control too (the list behind a scroll
  // bar).
  await page.evaluate((inside) => {
    const style = document.createElement("style");
    style.id = "kit-capture-style";
    style.textContent = `html, body { background: var(--scribe-bg) !important; }
body * { visibility: hidden !important; }
[data-kit-capture], [data-kit-capture] * { visibility: visible !important; }
${inside ? `[data-kit-capture] ${inside} { visibility: hidden !important; }` : ""}`;
    document.head.append(style);
  }, spec.hideInside ?? null);
  await page.mouse.move(1, 679);
  await page.waitForTimeout(250);
  return loc;
}

async function shoot(page, box, spec, file) {
  const top = spec.top ?? 0;
  await page.waitForTimeout(260);
  // The picture starts on the device pixel the control's box is painted
  // from, minus the padding. A box often sits at a fraction of a device
  // pixel (always possible at 150%); Chromium paints it from the nearest
  // whole one, and the kit's picture has its control exactly `PAD` in. Without
  // this the two pictures would be framed up to a pixel apart.
  const snap = (v) => Math.round(v * SCALE) / SCALE;
  const x = snap(box.x) - PAD;
  const y = snap(box.y) - PAD - top;
  await page.screenshot({
    path: file,
    clip: { x, y, width: snap(box.x + box.width) + PAD - x, height: snap(box.y + box.height) + PAD - y },
  });
}

// One open app per scenario, shared by the controls that leave the page as
// they found it; a control with a `before` (which changes the page) gets
// its page closed after it.
const pages = new Map();
// The real app has one page: it is reloaded when the scenario changes.
const live = { key: null, page: null };

async function pageFor(browser, scenario) {
  const key = JSON.stringify(scenario);
  if (CDP) {
    if (live.key !== key) {
      live.key = null;
      live.page = await attachApp(browser, scenario, SCALE);
      live.key = key;
    }
    return live.page;
  }
  if (!pages.has(key)) pages.set(key, await openApp(browser, PORT, scenario, SCALE));
  return pages.get(key);
}

// The page is not as it was found: the next control gets a fresh one.
async function discard(scenario, page) {
  if (CDP) {
    live.key = null;
    return;
  }
  pages.delete(JSON.stringify(scenario));
  await page.context().close();
}

async function captureControl(browser, name, spec, theme) {
  const scenario = { developer: true, theme, customTheme: CUSTOM, ...(spec.scenario ?? {}) };
  const page = await pageFor(browser, scenario);
  const results = {};
  try {
    const loc = await prepare(page, spec);
    for (const state of spec.states) {
      const file = path.join(OUT, name, `${state}-${theme}.png`);
      mkdirSync(path.dirname(file), { recursive: true });
      let undo = null;
      const target = spec.poke ? loc.locator(spec.poke).first() : loc;
      if (spec.set?.[state]) undo = await spec.set[state](page, loc);
      // The box at rest in this state, before a hover lifts it.
      const whole = await loc.boundingBox();
      if (!whole) throw new Error(`${name}: ${spec.sel} has no box on ${spec.page}`);
      const box = spec.clip ? spec.clip(whole) : whole;
      let unforce = null;
      const hovering = state === "hover" || state.endsWith("-hover");
      if (CDP && !spec.hoverAt && (hovering || state === "pressed" || state.startsWith("focused"))) {
        // The real app: its window takes the pointer and the keys from the
        // runner's desktop, so the states are put on the element itself
        // (frontend.mjs, `forceState`). A field reached by Tab has its text
        // selected, so the same is done here.
        if (state.startsWith("focused")) {
          const focusOn = spec.focus ? loc.locator(spec.focus).first() : loc;
          await focusOn.focus();
          await focusOn.evaluate((el) => {
            if (el instanceof HTMLInputElement && ["text", "search", "url", ""].includes(el.type)) el.select();
          });
          unforce = await forceState(page, focusOn, ["focus", "focus-visible"]);
        } else {
          unforce = await forceState(page, target, state === "pressed" ? ["hover", "active"] : ["hover"]);
        }
      } else if (hovering) {
        if (spec.hoverAt) {
          const at = spec.hoverAt(whole);
          await page.mouse.move(at.x, at.y);
        } else {
          await target.hover();
        }
      } else if (state === "pressed") {
        await target.hover();
        await page.mouse.down();
      } else if (state.startsWith("focused")) {
        // Focus it, then leave and come back with the keyboard, so it is
        // reached as by Tab (a text field then selects its text, as a
        // real Tab does) and shows `:focus-visible`.
        await (spec.focus ? loc.locator(spec.focus).first() : loc).focus();
        await page.keyboard.press("Shift+Tab");
        await page.keyboard.press("Tab");
      }
      await shoot(page, box, spec, file);
      // Put everything back for the next state.
      if (unforce) await unforce();
      await page.mouse.move(1, 679);
      await page.mouse.up();
      await page.evaluate(() => document.activeElement?.blur?.());
      if (undo) await undo();
      await page.waitForTimeout(200);
      results[state] = file;
    }
    await loc.evaluate((el) => el.removeAttribute("data-kit-capture"));
    await page.evaluate(() => document.getElementById("kit-capture-style")?.remove());
  } catch (e) {
    await discard(scenario, page);
    throw e;
  }
  if (spec.before) await discard(scenario, page);
  return results;
}

// The color behind a control: in its first state's picture, the pixel 3 px
// left of its top-left corner and 3 px down (inside the padding, clear of
// neighbors further than that), read in the page with a canvas.
async function backdrops(browser, files) {
  const page = await browser.newPage();
  const out = {};
  for (const [key, { file, top }] of Object.entries(files)) {
    const data = readFileSync(file).toString("base64");
    out[key] = await page.evaluate(async ([src, x, y]) => {
      const img = new Image();
      img.src = src;
      await img.decode();
      const c = document.createElement("canvas");
      c.width = img.width;
      c.height = img.height;
      const g = c.getContext("2d");
      g.drawImage(img, 0, 0);
      const [r, gr, b] = g.getImageData(x, y, 1, 1).data;
      return [r, gr, b];
    }, [`data:image/png;base64,${data}`, Math.round((PAD - 3) * SCALE), Math.round((PAD + top + 3) * SCALE)]);
  }
  await page.close();
  return out;
}

const only = arg("--only")?.split(",");
const themes = arg("--theme") ? [arg("--theme")] : THEMES;
const vite = CDP ? null : await serve(PORT);
const browser = CDP ? await attach(CDP) : await launch();
// Reading pixels back needs a page of our own; the app's WebView2 is not
// asked to open one.
const reader = CDP ? await launch() : browser;
const failures = [];
try {
  mkdirSync(OUT, { recursive: true });
  if (CDP) {
    // What WebView2 really drew the interface and the key caps in.
    const page = await pageFor(browser, { developer: true, theme: themes[0], customTheme: CUSTOM });
    await nav(page, "Home");
    const ui = await drawnFont(page, "nav.nav-list button.nav-item");
    const mono = await drawnFont(page, "main kbd");
    const families = (font, more) => [...new Set([...font.platform.map((f) => f.family), ...more])];
    const fonts = {
      ui: { ...ui, families: families(ui, ["Segoe UI Variable Text", "Segoe UI Variable", "Segoe UI"]) },
      mono: { ...mono, families: families(mono, ["Consolas"]) },
      userAgent: await page.evaluate(() => navigator.userAgent),
      url: page.url(),
    };
    writeFileSync(path.join(OUT, "fonts.json"), JSON.stringify(fonts, null, 1));
    console.log(`Interface font ${JSON.stringify(ui.platform)}, ascent ${ui.ascent} and descent ${ui.descent} of 2048; key caps ${JSON.stringify(mono.platform)}`);
  }
  const rests = {};
  for (const theme of themes) {
    for (const [name, spec] of Object.entries(CONTROLS)) {
      if (only && !only.includes(name)) continue;
      let shots;
      try {
        shots = await captureControl(browser, name, spec, theme);
      } catch (e) {
        // On the real app one control that cannot be reached must not cost
        // the run's other pictures.
        if (!CDP) throw e;
        failures.push({ control: name, theme, error: String(e.message ?? e).split("\n")[0] });
        console.error(`${theme} ${name}: NOT CAPTURED: ${e.message}`);
        continue;
      }
      for (const state of spec.states) rests[`${name}/${state}-${theme}`] = { file: shots[spec.states[0]], top: spec.top ?? 0 };
      console.log(`${theme} ${name}: ${Object.keys(shots).length} states`);
    }
  }
  const file = path.join(OUT, "backdrops.json");
  const known = existsSync(file) ? JSON.parse(readFileSync(file, "utf8")) : {};
  writeFileSync(file, JSON.stringify({ ...known, ...(await backdrops(reader, rests)) }, null, 1));
  if (CDP) {
    // As the backdrops: a run per theme adds to the same folder.
    const failed = path.join(OUT, "failures.json");
    const earlier = existsSync(failed) ? JSON.parse(readFileSync(failed, "utf8")) : [];
    writeFileSync(failed, JSON.stringify([...earlier, ...failures], null, 1));
  }
} finally {
  if (reader !== browser) await reader.close();
  // Attached to the real app, this only disconnects.
  await browser.close();
  vite?.kill();
}
