// Today's Words page in the states the native proofs picture beside it
// (native/scripts/words.ps1 -Look, native/tests/words_pictures.rs), for the
// capture of today's real app (frame-capture.mjs --words) and the
// comparison in headless Chromium (words-compare.mjs).
//
// The page is fed the native fixtures (`scribe-words-fixtures`): each
// scene's settings and replacements.txt. mock-ipc.js answers the settings
// and nothing about replacements, so `answerWords` below goes in front of
// it: it keeps the scene's settings (`get_settings`, `patch_settings`) and
// replacements (`get_replacements`, `add_replacements`,
// `remove_replacement`, `open_replacements_file`). Each state is then
// reached as a person reaches it.

// The scenes, in the order the native proofs draw them.
export const SCENES = ["default", "busy", "parakeet", "paste", "format", "compact", "narrow"];
// The scenes the Windows look pictures, at its own window sizes (the
// golden pictures' `compact` and `narrow` are `default` at other sizes).
export const LOOK_SCENES = ["default", "busy", "parakeet", "paste", "format"];

/** The fixture of `scene` from the fixtures file. */
export function sceneOf(fixtures, scene) {
  const found = fixtures.scenes.find((s) => s.name === scene);
  if (!found) throw new Error(`No Words scene ${scene} in the fixtures`);
  return found;
}

/** The script that answers the page's commands for `fixture`, to run after
 * mock-ipc.js. In today's real app (`realShell`) it answers on `fetch`, as
 * the mock does; in a plain browser on the mock's `invoke`. */
export function answerWords(fixture) {
  return `(() => {
  const F = ${JSON.stringify({ settings: fixture.settings, replacements: fixture.replacements })};
  let settings = null;
  let info = F.replacements;
  const heard = (row) => row.from.trim().toLowerCase();
  const ours = async (cmd, args, original) => {
    if (cmd === "get_settings") {
      if (!settings) settings = Object.assign({}, await original(), F.settings);
      return settings;
    }
    if (cmd === "patch_settings" || cmd === "update_settings") {
      if (!settings) settings = Object.assign({}, await original(), F.settings);
      Object.assign(settings, args.patch || args.settings || {});
      return settings;
    }
    if (cmd === "get_replacements") return info;
    if (cmd === "add_replacements") {
      let added = 0, duplicates = 0;
      const rows = info.rows.slice();
      for (const row of args.rows || []) {
        if (rows.some((r) => heard(r) === heard(row))) duplicates++;
        else { rows.push(row); added++; }
      }
      info = Object.assign({}, info, { rows });
      return { added, duplicates, info };
    }
    if (cmd === "remove_replacement") {
      const i = info.rows.findIndex((r) => heard(r) === heard(args.row) && r.to.trim() === args.row.to.trim());
      const rows = info.rows.slice();
      if (i >= 0) rows.splice(i, 1);
      info = Object.assign({}, info, { rows });
      return info;
    }
    if (cmd === "open_replacements_file" || cmd === "open_release_page") return null;
    return undefined;
  };
  const S = window.__SCRIBE_SCENARIO || {};
  if (S.realShell) {
    const before = window.fetch.bind(window);
    window.fetch = async (input, init) => {
      const url = typeof input === "string" ? input : (input && input.url) || String(input);
      let target = null;
      try { target = new URL(url, location.href); } catch (e) {}
      if (!target || target.hostname !== "ipc.localhost") return before(input, init);
      const cmd = decodeURIComponent(target.pathname.slice(1));
      let args = {};
      try { if (init && typeof init.body === "string") args = JSON.parse(init.body); } catch (e) {}
      const original = async () => (await before(input, init)).json();
      const result = await ours(cmd, args, original);
      if (result === undefined) return before(input, init);
      return new Response(JSON.stringify(result === null ? null : result), {
        status: 200,
        headers: { "Content-Type": "application/json", "Tauri-Response": "ok" },
      });
    };
  } else {
    const internals = window.__TAURI_INTERNALS__;
    const before = internals.invoke;
    internals.invoke = async (cmd, args) => {
      const result = await ours(cmd, args || {}, () => before(cmd, args));
      return result === undefined ? before(cmd, args) : result;
    };
  }
})();`;
}

// Opens Words on `page` (already loaded with the scenario and the script
// above) and brings it to the fixture's state; leaves nothing hovered and no
// caret in a field.
export async function stage(page, fixture, width, height) {
  await page.locator("nav.nav-list button.nav-item", { hasText: "Words" }).first().click();
  await page.locator(".replacements-summary strong").first().waitFor({ timeout: 15000 });
  await page.waitForFunction(() => document.querySelector(".replacements-summary strong")?.textContent !== "...", null, { timeout: 15000 });
  if (fixture.advanced) await page.locator(".advanced-disclosure > summary").click();
  if (fixture.paste !== null && fixture.paste !== undefined) {
    await page.getByRole("button", { name: "Paste a list" }).click();
    await page.locator(".replacement-paste textarea").fill(fixture.paste);
  }
  if (fixture.format) {
    await page.getByRole("button", { name: "Format" }).click();
    await page.locator(".modal-panel").waitFor({ timeout: 15000 });
  }
  await page.evaluate(() => document.fonts.ready);
  await page.mouse.move(width - 2, height - 2);
  // The dialog keeps the focus its Close button took; elsewhere the native
  // pictures set their state without the keyboard.
  if (!fixture.format) await page.evaluate(() => document.activeElement && document.activeElement.blur && document.activeElement.blur());
  await page.waitForTimeout(900);
}

// Where the page's parts are, in CSS pixels, by the names the native
// geometry uses (tests/words_pictures.rs), and the text styles.
export async function geometry(page) {
  return page.evaluate(() => {
    const box = (el) => {
      if (!el) return null;
      const r = el.getBoundingClientRect();
      return [r.x, r.y, r.width, r.height].map((v) => Math.round(v * 100) / 100);
    };
    const q = (s, root = document) => root.querySelector(s);
    const all = (s, root = document) => [...root.querySelectorAll(s)];
    const byText = (root, selector, text) => all(selector, root || document).find((e) => e.textContent.trim() === text);
    const cards = all(".view article.panel-card");
    const custom = cards.find((c) => c.getAttribute("data-setting") === "Custom words");
    const filler = cards.find((c) => c.getAttribute("data-setting") === "Filler words");
    const repl = cards.find((c) => c.getAttribute("data-setting") === "Replacements");
    const rows = filler ? all(".settings-row", filler) : [];
    const pick = (el) => {
      if (!el) return null;
      const s = getComputedStyle(el);
      return { color: s.color, fontSize: s.fontSize, fontWeight: s.fontWeight, lineHeight: s.lineHeight, fontFamily: s.fontFamily };
    };
    return {
      grid: box(q(".view .split-grid")),
      customCard: box(custom),
      fillerCard: box(filler),
      replacementsCard: box(repl),
      customHint: box(custom && (q(".vocab-hint", custom) || q(".custom-words-unused", custom))),
      customWords: box(custom && q(".custom-words-box textarea", custom)),
      counter: box(custom && q(".custom-words-count", custom)),
      customWarning: box(custom && q(".hint-warning", custom)),
      sentence: box(custom && byText(custom, "button", "Write it as a sentence")),
      keepFits: box(custom && byText(custom, "button", "Keep what fits")),
      changeModel: box(custom && byText(custom, "button", "Change model")),
      removeRow: box(rows[0]),
      removeToggle: box(rows[0] && q(".toggle, [role=switch]", rows[0])),
      fillerRow: box(rows[1]),
      fillerWords: box(rows[1] && q("textarea", rows[1])),
      advanced: box(filler && q(".advanced-disclosure", filler)),
      advancedSummary: box(filler && q(".advanced-disclosure > summary", filler)),
      pauseRow: box(rows[2]),
      pauseInput: box(rows[2] && q("input", rows[2])),
      replacementsHint: box(repl && q(".vocab-hint", repl)),
      summary: box(repl && q(".replacements-summary", repl)),
      openFile: box(repl && byText(repl, "button", "Open file")),
      copyAll: box(repl && (byText(repl, "button", "Copy all") || byText(repl, "button", "Copied"))),
      format: box(repl && byText(repl, "button", "Format")),
      skipped: box(repl && q(".hint-warning", repl)),
      heard: box(repl && q('input[aria-label="Heard"]', repl)),
      written: box(repl && q('input[aria-label="Written"]', repl)),
      add: box(repl && q(".replacements-add button", repl)),
      search: box(repl && q(".replacements-search", repl)),
      list: box(repl && q(".replacements-list", repl)),
      rows: repl ? all(".replacements-list li", repl).slice(0, 5).map(box) : [],
      pasteList: box(repl && byText(repl, "button", "Paste a list")),
      importFile: box(repl && q(".replacements-file", repl)),
      pasteBox: box(repl && q(".replacement-paste textarea", repl)),
      preview: box(repl && q(".replacement-preview", repl)),
      dialog: box(q(".modal-panel")),
      styles: {
        hint: pick(custom && q(".vocab-hint", custom)),
        counter: pick(custom && q(".custom-words-count", custom)),
        summary: pick(repl && q(".replacements-summary", repl)),
        from: pick(repl && q(".replacements-from", repl)),
        to: pick(repl && q(".replacements-to", repl)),
      },
    };
  });
}

// The regions whose differing pixels are counted, in CSS pixels, from
// today's geometry of the scene: the whole window, the page, and its parts.
export function regions(g, width, height) {
  const out = { whole: [0, 0, width, height] };
  // The frame's sidebar is 190 px; the page is what is right of it and
  // under the 32 px title bar.
  out.page = [190, 32, width - 190, height - 32];
  for (const k of ["customCard", "fillerCard", "replacementsCard", "list", "preview", "dialog"]) if (g[k]) out[k] = g[k];
  return out;
}
