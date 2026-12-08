// The update screens of today's app (Stage 5, docs/NATIVE-PHASE3.md) beside
// the native ones, state by state and theme by theme: the real frontend
// (app/) served by its own Vite with the repo's mocked IPC, in headless
// Chromium (muted, no window), fed the same engine state the native
// pictures were drawn from (`scenes.json`, written by `cargo test --test
// update_pictures` with SCRIBE_UPDATE_SCENES), drawn at the same size.
//
// Writes, under --out:
//   web/<scene>/<theme>.png           today's screen
//   side-by-side/<scene>-<theme>.png  today, the native screen, where they differ
//   report.json                       per picture: sizes, share of pixels that
//                                     differ by more than 24 of 255, and the
//                                     position check (geometry.js)
//   index.html                        the same as one page
//
// Usage: node update-compare.mjs --scenes <scenes.json> --native <folder>
//          --out <folder> [--themes midnight,daylight] [--port <n>]
//          [--only <scene>] [--panel-width]
// With --panel-width it only prints the Updates card's width at today's
// default window (what tests/update_pictures.rs draws the card at).
import { mkdirSync, readFileSync, writeFileSync, existsSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { spawn } from "node:child_process";
import { app, launch, nav } from "./frontend.mjs";

/** Vite on `port`, on the IPv4 loopback the pages are opened at (Vite's own
 * default is `localhost`, which a runner may resolve to IPv6 only). */
async function serve(port) {
  const vite = spawn(path.join(app, "node_modules/.bin/vite"), ["--host", "127.0.0.1", "--port", String(port), "--strictPort"], {
    cwd: app,
    stdio: "ignore",
  });
  for (let i = 0; i < 400; i++) {
    try {
      if ((await fetch(`http://127.0.0.1:${port}/`)).ok) return vite;
    } catch {}
    await new Promise((r) => setTimeout(r, 150));
  }
  vite.kill();
  throw new Error(`Vite did not answer on ${port}`);
}
import { openPairer } from "./pairs.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const args = process.argv.slice(2);
const arg = (flag) => (args.includes(flag) ? args[args.indexOf(flag) + 1] : undefined);
const SCENES = arg("--scenes");
const NATIVE = arg("--native");
const OUT = arg("--out");
const PORT = Number(arg("--port") ?? 4713);
const THEMES = (arg("--themes") ?? "midnight,ocean,slate,emerald,violet,daylight,custom").split(",");
const ONLY = arg("--only");
const WIDTH_ONLY = args.includes("--panel-width");
if (!WIDTH_ONLY && (!SCENES || !NATIVE || !OUT)) {
  throw new Error("usage: node update-compare.mjs --scenes <scenes.json> --native <folder> --out <folder> [--themes a,b] [--only <scene>]");
}
// The custom theme the gallery uses (native/gallery/src/lib.rs, CUSTOM).
const CUSTOM = { background: "#1a1410", surface: "#2a2018", accent: "#f59e0b", text: "#fef3c7", textMuted: "#d6b98c" };
const PAD = 10;
// Today's default window (app/src-tauri/tauri.conf.json), in CSS pixels.
const VIEW = { w: 1120, h: 760 };

const MOCK = readFileSync(path.join(here, "mock-ipc.js"), "utf8");
const INTER = readFileSync(path.join(here, "../fonts/Inter-VariableFont.ttf")).toString("base64");

// Answers the update commands from `window.__UPDATE` (a scene's state), over
// the mock's own answers for everything else.
const FEED = `
(() => {
  const U = window.__UPDATE;
  window.__SNAP = U.snapshotNow;
  const internals = window.__TAURI_INTERNALS__;
  const orig = internals.invoke;
  internals.invoke = async (cmd, a) => {
    switch (cmd) {
      case "update_state":
        return window.__SNAP;
      case "update_check":
        // The window's focus check is the engine's business; the card's own
        // button is the one that waits for an answer.
        if (a && a.background) return U.checked ?? { currentVersion: U.snapshot.currentVersion, latestVersion: U.snapshot.currentVersion, updateAvailable: false, releaseUrl: "https://github.com/n8watkins/scribe/releases" };
        if (U.error) throw { code: "", message: U.error };
        if (U.checking) return new Promise(() => {});
        return U.checked;
      case "update_install":
        return null;
      case "whats_new_pending":
        return U.whatsNewVersion;
      case "get_settings":
        return { ...(await orig(cmd, a)), ...U.settings };
      default:
        return orig(cmd, a);
    }
  };
})();`;

async function openPage(browser, scenario, update) {
  const context = await browser.newContext({ viewport: { width: VIEW.w, height: VIEW.h }, deviceScaleFactor: 1, locale: "en-US", timezoneId: "UTC" });
  const page = await context.newPage();
  page.on("pageerror", (e) => console.error("page error:", e.message));
  await page.addInitScript({ content: `window.__SCRIBE_SCENARIO=${JSON.stringify(scenario)};\nwindow.__UPDATE=${JSON.stringify(update)};\n${MOCK}\n${FEED}` });
  await page.goto(`http://127.0.0.1:${PORT}/`);
  await page.addStyleTag({ content: `@font-face { font-family: Inter; src: url(data:font/ttf;base64,${INTER}) format("truetype"); font-weight: 100 900; }` });
  await page.evaluate(() => document.fonts.ready);
  await page.waitForTimeout(700);
  return page;
}

/** What the page is fed to show a scene (`UpdateModel::describe`). */
function feed(state) {
  const idle = { kind: "idle" };
  return {
    snapshot: state.snapshot,
    // A click on Install happened while the engine was in this state.
    snapshotNow: state.clickedDuring ? { ...state.snapshot, activity: state.clickedDuring ?? idle } : state.snapshot,
    settings: state.settings,
    checked: state.checked,
    error: state.error,
    checking: state.checking,
    whatsNewVersion: state.whatsNewVersion ?? null,
  };
}

const CARD = 'article.panel-card[data-setting="Updates"]';

async function isolate(page, selector, hideInside) {
  await page.evaluate(
    ([sel, inside]) => {
      const el = document.querySelector(sel);
      el.setAttribute("data-kit-capture", "");
      const style = document.createElement("style");
      style.textContent = `html, body { background: var(--scribe-bg) !important; }
/* The card at its own height: in the page a grid row stretches it to the card beside it. */
article.panel-card { align-self: start !important; height: auto !important; }
body * { visibility: hidden !important; }
[data-kit-capture], [data-kit-capture] * { visibility: visible !important; }`;
      document.head.append(style);
    },
    [selector, hideInside ?? null],
  );
}

async function shootElement(page, selector, file) {
  await page.mouse.move(1, VIEW.h - 1);
  await isolate(page, selector);
  await page.waitForTimeout(300);
  const box = await page.locator("[data-kit-capture]").first().boundingBox();
  // The picture starts on the device pixel the box is painted from, as the
  // kit's capture does, with the same room around it as the native ones.
  const x = Math.round(box.x) - PAD;
  const y = Math.round(box.y) - PAD;
  await page.screenshot({
    path: file,
    clip: { x, y, width: Math.round(box.x + box.width) + PAD - x, height: Math.round(box.y + box.height) + PAD - y },
  });
  return box;
}

async function captureScene(browser, scene, theme, file) {
  const state = scene.state;
  const scenario = { theme, customTheme: CUSTOM, developer: false };
  const page = await openPage(browser, scenario, feed(state));
  try {
    if (scene.kind === "overlay") {
      // The logo's pulse and the bar's sweep, stopped at the instant the
      // native pictures are drawn at (625 ms into each loop).
      await page.addStyleTag({
        // Pinned by value rather than by a paused clock (a paused CSS
        // animation does not land on the same fraction as Slint's): the
        // pulse at 52% of its rise, the sweep halfway across.
        content: `.update-overlay-logo { animation: none !important; transform: scale(1.026) !important; opacity: 0.9616 !important; }
.update-overlay-progress-fill.is-indeterminate { animation: none !important; transform: translateX(100%) !important; }`,
      });
      await page.waitForTimeout(300);
      await page.screenshot({ path: file });
      return;
    }
    if (scene.kind === "banner") {
      await page.locator(".whats-new-banner").waitFor({ timeout: 5000 });
      await shootElement(page, ".whats-new-banner", file);
      return;
    }
    await nav(page, "General");
    const card = page.locator(CARD);
    await card.waitFor({ timeout: 5000 });
    if (state.checked || state.error || state.checking) {
      await card.getByRole("button", { name: "Check for updates", exact: true }).click();
      await page.waitForTimeout(400);
    }
    if (state.clickedDuring) {
      await card.getByRole("button", { name: /^Install v/ }).click();
      await page.waitForTimeout(200);
      await page.evaluate((snapshot) => {
        window.__SNAP = snapshot;
        window.__SCRIBE_EMIT("scribe:update-state", snapshot);
      }, state.snapshot);
      await page.waitForTimeout(400);
    }
    const box = await shootElement(page, CARD, file);
    return box;
  } finally {
    await page.context().close();
  }
}

const vite = await serve(PORT);
const browser = await launch();
try {
  if (WIDTH_ONLY) {
    const page = await openPage(browser, { theme: "midnight", customTheme: CUSTOM }, feed({ snapshot: JSON.parse(readFileSync(SCENES, "utf8"))[0].state.snapshot, settings: {} }));
    await nav(page, "General");
    const box = await page.locator(CARD).boundingBox();
    console.log(JSON.stringify(box));
  } else {
    const scenes = JSON.parse(readFileSync(SCENES, "utf8")).filter((s) => !ONLY || s.name === ONLY);
    mkdirSync(path.join(OUT, "side-by-side"), { recursive: true });
    const { pair, close } = await openPairer(browser, { encode: false });
    const compose = await browser.newPage();
    const report = {};
    const failures = [];
    for (const scene of scenes) {
      report[scene.name] = {};
      for (const theme of THEMES) {
        const web = path.join(OUT, "web", scene.name, `${theme}.png`);
        mkdirSync(path.dirname(web), { recursive: true });
        try {
          await captureScene(browser, scene, theme, web);
        } catch (error) {
          failures.push(`${scene.name} ${theme}: ${error.message}`);
          continue;
        }
        const native = path.join(NATIVE, scene.name, `${theme}.png`);
        if (!existsSync(native)) {
          failures.push(`${scene.name} ${theme}: no native picture at ${native}`);
          continue;
        }
        const p = await pair(web, native);
        report[scene.name][theme] = p.diff;
        // Today, native, and where they differ (red), at 1x.
        const data = await compose.evaluate(
          async ([a, b]) => {
            const load = async (src) => {
              const img = new Image();
              img.src = src;
              await img.decode();
              return img;
            };
            const [wa, sb] = [await load(a), await load(b)];
            const gap = 12;
            const w = Math.max(wa.width, sb.width);
            const h = Math.max(wa.height, sb.height);
            const c = document.createElement("canvas");
            c.width = w * 3 + gap * 2;
            c.height = h + 20;
            const g = c.getContext("2d");
            g.fillStyle = "#808080";
            g.fillRect(0, 0, c.width, c.height);
            g.font = "12px sans-serif";
            g.fillStyle = "#fff";
            g.fillText("Today", 2, 13);
            g.fillText("Native", w + gap + 2, 13);
            g.fillText("Where they differ", 2 * (w + gap) + 2, 13);
            g.drawImage(wa, 0, 20);
            g.drawImage(sb, w + gap, 20);
            const read = (img) => {
              const t = document.createElement("canvas");
              t.width = w;
              t.height = h;
              const x = t.getContext("2d");
              x.drawImage(img, 0, 0);
              return x.getImageData(0, 0, w, h);
            };
            const [da, db] = [read(wa), read(sb)];
            const out = g.createImageData(w, h);
            for (let i = 0; i < da.data.length; i += 4) {
              const off = Math.abs(da.data[i] - db.data[i]) > 24 || Math.abs(da.data[i + 1] - db.data[i + 1]) > 24 || Math.abs(da.data[i + 2] - db.data[i + 2]) > 24;
              out.data[i] = off ? 255 : da.data[i] / 3 + 100;
              out.data[i + 1] = off ? 0 : da.data[i + 1] / 3 + 100;
              out.data[i + 2] = off ? 0 : da.data[i + 2] / 3 + 100;
              out.data[i + 3] = 255;
            }
            g.putImageData(out, 2 * (w + gap), 20);
            return c.toDataURL("image/png");
          },
          [`data:image/png;base64,${readFileSync(web).toString("base64")}`, `data:image/png;base64,${readFileSync(native).toString("base64")}`],
        );
        writeFileSync(path.join(OUT, "side-by-side", `${scene.name}-${theme}.png`), Buffer.from(data.split(",")[1], "base64"));
      }
    }
    await close();
    writeFileSync(path.join(OUT, "report.json"), JSON.stringify({ failures, report }, null, 2));
    // The page: one row per scene in the first theme asked for, the other
    // themes' shares beside it.
    const esc = (s) => String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;");
    const rows = scenes.map((scene) => {
      const cells = THEMES.map((t) => {
        const d = report[scene.name][t];
        if (!d) return `<td>missing</td>`;
        const same = d.web[0] === d.slint[0] && d.web[1] === d.slint[1];
        return `<td>${(d.share * 100).toFixed(1)}%${same ? "" : ` <b>size ${d.web.join("x")} vs ${d.slint.join("x")}</b>`}</td>`;
      }).join("");
      const d0 = report[scene.name][THEMES[0]];
      return `<tr><td>${esc(scene.name)}</td>${cells}<td>${esc((d0?.position ?? []).join("; ") || "all edges match")}</td></tr>
<tr><td colspan="${THEMES.length + 2}"><img src="side-by-side/${scene.name}-${THEMES[0]}.png" style="max-width:100%"></td></tr>`;
    });
    writeFileSync(
      path.join(OUT, "index.html"),
      `<!doctype html><meta charset="utf-8"><title>Update screens: today and native</title><style>body{font:14px system-ui;margin:20px}td,th{padding:4px 10px;border-bottom:1px solid #ccc;text-align:left;vertical-align:top}</style>
<h1>Update screens: today and native</h1><p>Share of pixels that differ by more than 24 of 255 in a channel, per theme (${THEMES.join(", ")}). Fonts: Inter on both sides.</p>
<table><tr><th>Scene</th>${THEMES.map((t) => `<th>${t}</th>`).join("")}<th>Position check (${THEMES[0]})</th></tr>${rows.join("")}</table>
${failures.length ? `<h2>Not compared</h2><pre>${esc(failures.join("\n"))}</pre>` : ""}`,
    );
    if (failures.length) {
      console.error(failures.join("\n"));
      process.exitCode = 1;
    }
  }
} finally {
  await browser.close();
  vite.kill();
}
