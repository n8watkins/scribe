// node --test .github/scripts/native-ci.test.mjs
import assert from "node:assert/strict";
import { test } from "node:test";
import { readFileSync } from "node:fs";
import { appDependencies, classify, decide, docsOnly, extraMissing, isNightly, NIGHTLY_EXTRAS, pagePatterns, problems, touchesNative } from "./native-ci.mjs";

const pages = ["history", "words"];
const run = (files) => classify(files, { pages });

test("the end-to-end runner and its fixtures run every native check, and the app's", () => {
  for (const f of ["app/e2e/windows/run.py", "app/src-tauri/tests/fixtures/jfk.wav"]) {
    const r = run([f]);
    assert.equal(r.shared, true, f);
    assert.equal(r.app, true, f);
    assert.deepEqual(r.sharedBy, [f]);
    assert.equal(touchesNative(f), true, f);
  }
});

test("every scenario the native end-to-end run skips or knows is a method of the runner", () => {
  const source = readFileSync(new URL("../../app/e2e/windows/run.py", import.meta.url), "utf8");
  const methods = new Set([...source.matchAll(/^    def ([a-z_0-9]+)\(/gm)].map((m) => m[1]));
  // NATIVE_KNOWN may be empty (`{}`): no native fault is known.
  for (const [table, mayBeEmpty] of [["NATIVE_SKIPS", false], ["NATIVE_KNOWN", true]]) {
    const block = source.match(new RegExp(`^${table}\\b[^\\n]*\\{(?:\\}$|\\n([\\s\\S]*?)^\\})`, "m"));
    assert.ok(block, `${table} is in run.py`);
    const keys = [...(block[1] ?? "").matchAll(/^    "([a-z_0-9]+)":/gm)].map((m) => m[1]);
    if (!mayBeEmpty) assert.ok(keys.length > 0, `${table} lists scenarios`);
    for (const key of keys) assert.ok(methods.has(key), `${table} names ${key}, which is no method of the runner`);
  }
});

test("the native end-to-end run's default hotkeys are still the ones scribe-core ships on Windows", () => {
  const source = readFileSync(new URL("../../app/e2e/windows/run.py", import.meta.url), "utf8");
  const settings = readFileSync(new URL("../../crates/scribe-core/src/settings.rs", import.meta.url), "utf8");
  const table = (name) => {
    const block = source.match(new RegExp(`^${name} = \\{\\n([\\s\\S]*?)^\\}`, "m"));
    assert.ok(block, `${name} is in run.py`);
    return Object.fromEntries([...block[1].matchAll(/^    "([A-Za-z]+)": "([^"]+)",$/gm)].map((m) => [m[1], m[2]]));
  };
  // The dictation binds per system: Windows' are the ones under
  // `not(any(linux, macos))`.
  const binds = (name) => {
    const m = settings.match(new RegExp(`#\\[cfg\\(not\\(any\\(target_os = "linux", target_os = "macos"\\)\\)\\)\\]\\nconst ${name}: \\(&str, &str, TriggerEdge\\) =\\s*\\(\\s*"([^"]+)",\\s*"([^"]+)",\\s*TriggerEdge::(\\w+),?\\s*\\);`));
    assert.ok(m, `${name} for Windows is in settings.rs`);
    return { holdToTalk: m[1], toggleDictation: m[2], toggleDictationTrigger: m[3].toLowerCase() };
  };
  for (const [name, dictation] of [["SHIPPED_HOTKEYS", "DEFAULT_DICTATION_BINDS"], ["DEV_HOTKEYS", "DEV_DICTATION_BINDS"]]) {
    const t = table(name);
    const own = binds(dictation);
    for (const [key, value] of Object.entries(own)) assert.equal(t[key], value, `${name}.${key}`);
    assert.ok(Object.keys(t).length >= 11, `${name} lists every binding and trigger`);
    for (const [key, value] of Object.entries(t)) {
      if (key.endsWith("Trigger") || key in own) continue;
      assert.ok(settings.includes(`"${value}"`), `${name}.${key} is ${value}, which settings.rs no longer has`);
    }
  }
});

test("a page's own files run that page only, and skip the app's jobs", () => {
  for (const f of [
    "native/ui/pages/history.slint",
    "native/ui/pages/history/row.slint",
    "native/src/pages/history.rs",
    "native/src/pages/history/model.rs",
    "native/src/bin/scribe-history-fixtures.rs",
    "native/tests/history.rs",
    "native/tests/history_pictures.rs",
    "native/tests/history-goldens/filled/midnight.png",
    "native/scripts/history.ps1",
  ]) {
    const r = run([f]);
    assert.equal(r.shared, false, f);
    assert.deepEqual(r.pages, ["history"], f);
    assert.equal(r.app, false, f);
    assert.equal(r.rustAudit, false, f);
  }
});

test("two pages' files run both pages", () => {
  const r = run(["native/ui/pages/history.slint", "native/src/pages/words/model.rs"]);
  assert.equal(r.shared, false);
  assert.deepEqual(r.pages, ["history", "words"]);
});

test("shared native code runs every page and every shared check", () => {
  for (const f of [
    "native/ui/pages/host.slint",
    "native/src/pages.rs",
    "native/src/window.rs",
    "native/ui/shell.slint",
    "native/Cargo.toml",
    "native/scripts/proof-kit.ps1",
    // The memory over round trips: a shared proof, not a page's.
    "native/scripts/round_trips.ps1",
    "native/src/heap.rs",
    "native/gallery/src/lib.rs",
    "native/ui/kit/buttons.slint",
    "native/ui/frame/frame.slint",
    "native/tests/window.rs",
    // A name that only starts like a page's.
    "native/src/pages/historyx.rs",
  ]) {
    const r = run([f]);
    assert.equal(r.shared, true, f);
    assert.deepEqual(r.pages, pages, f);
    assert.equal(r.app, false, f);
  }
});

test("the lock runs the Rust audit, not the app's other jobs", () => {
  const r = run(["native/Cargo.lock"]);
  assert.equal(r.app, false);
  assert.equal(r.rustAudit, true);
  assert.equal(r.shared, true);
  assert.equal(run(["native/web-demo/Cargo.lock"]).rustAudit, true);
});

test("Markdown under native/ and the native docs run no proof and skip the app", () => {
  const r = run(["native/README.md", "docs/NATIVE-PHASE3.md", "docs/PARITY.md"]);
  assert.equal(r.shared, false);
  assert.deepEqual(r.pages, []);
  assert.equal(r.app, false);
});

const documents = ["README.md", "FAQ.md", "AGENTS.md", "RELEASING.md", "SECURITY.md", "native/README.md", "docs/BETA.md", "docs/assessment-2026-10/README.md"];

test("a pull request of documents only runs neither the app's jobs nor the native ones", () => {
  for (const files of [...documents.map((f) => [f]), documents]) {
    for (const draft of [false, true]) {
      const r = decide("pull_request", { files, pages, draft });
      const { app, native, rustAudit, shared } = r;
      assert.deepEqual({ app, native, rustAudit, shared, pages: r.pages, full: r.full }, { app: false, native: false, rustAudit: false, shared: false, pages: [], full: false }, files.join());
    }
  }
});

test("a file that code reads is never documents only, alone or among documents", () => {
  for (const f of [
    "CHANGELOG.md", // the app and the native About and update pages
    "docs/MICROPHONE-OFF.md", // a scribe-core test
    "docs/media/slint/MadeWithSlint-logo-dark.svg", // the native About page
    "app/README.md",
    "app/src-tauri/resources/models/README.md", // shipped, and a test reads it
    "native/tests/about-data/changelog-0.20.0.md",
    "docs/README.md.png",
    "xdocs/BETA.md",
    "native/ui/pages/history.slint",
    ".github/workflows/ci.yml",
  ]) {
    for (const files of [[f], [...documents, f]]) {
      assert.equal(docsOnly(files), false, f);
      assert.equal(decide("pull_request", { files, pages }).native, true, f);
      assert.equal(decide("pull_request", { files, pages, draft: true }).native, true, f);
    }
  }
  for (const f of ["CHANGELOG.md", "docs/MICROPHONE-OFF.md", "docs/media/slint/MadeWithSlint-logo-dark.svg"]) assert.equal(run([f]).app, true, f);
});

test("an unknown list, main, the nightly run and a manual one run the native jobs whatever the files", () => {
  for (const files of [null, []]) {
    assert.equal(docsOnly(files), false);
    assert.equal(decide("pull_request", { files, pages }).native, true);
  }
  for (const event of ["push", "schedule", "workflow_dispatch"]) {
    const r = decide(event, { files: event === "push" ? documents : null, pages });
    assert.equal(r.native, true, event);
    assert.equal(r.app, true, event);
  }
});

// A string pin: the three jobs that otherwise always run go by `native`, and
// run when the `changes` job itself failed.
test("the native shell's own jobs go by the native output", () => {
  const workflow = readFileSync(new URL("../workflows/native-proofs.yml", import.meta.url), "utf8");
  assert.ok(workflow.includes("\n      native: ${{ steps.changes.outputs.native }}\n"));
  for (const job of ["shell", "build", "gallery"]) {
    const from = workflow.slice(workflow.indexOf(`\n  ${job}:\n`) + 1);
    const text = from.slice(0, from.indexOf("\n    steps:\n"));
    assert.ok(text.includes("\n    needs: changes\n"), job);
    assert.ok(text.includes("\n    if: ${{ !cancelled() && (needs.changes.result != 'success' || needs.changes.outputs.native == 'true') }}\n"), job);
  }
});

test("anything outside native/ runs the app's jobs", () => {
  for (const f of ["app/src/App.tsx", "crates/scribe-core/src/lib.rs", "Cargo.lock", "docs/MICROPHONE-OFF.md", "README.md", ".github/workflows/ci.yml"]) {
    const r = run(["native/ui/pages/history.slint", f]);
    assert.equal(r.app, true, f);
    assert.equal(r.rustAudit, true, f);
    assert.deepEqual(r.pages, ["history"], f);
  }
  // crates/ alone: the native shell's jobs, which always run, cover it on a
  // pull request; the proofs ran on it before neither.
  const crates = run(["crates/scribe-core/src/lib.rs"]);
  assert.equal(crates.shared, false);
  assert.deepEqual(crates.pages, []);
});

test("the workflow and this script run everything", () => {
  for (const f of [".github/workflows/native-proofs.yml", ".github/scripts/native-ci.mjs"]) {
    const r = run([f]);
    assert.equal(r.shared, true, f);
    assert.deepEqual(r.pages, pages, f);
  }
  assert.equal(run([".github/workflows/native-proofs.yml"]).app, false);
  assert.equal(run([".github/scripts/native-ci.mjs"]).app, true);
});

test("an unknown or empty file list runs everything", () => {
  for (const files of [null, []]) {
    const r = run(files);
    assert.equal(r.full, true);
    assert.equal(r.app, true);
    assert.equal(r.shared, true);
    assert.deepEqual(r.pages, pages);
  }
  assert.equal(classify(["native/README.md"], { pages, full: true }).shared, true);
});

test("main runs every native check on native, engine and workflow changes", () => {
  assert.equal(touchesNative("native/ui/pages/history.slint"), true);
  assert.equal(touchesNative("crates/scribe-core/src/lib.rs"), true);
  assert.equal(touchesNative(".github/workflows/native-proofs.yml"), true);
  assert.equal(touchesNative("app/src/App.tsx"), false);
  assert.equal(touchesNative("docs/NATIVE-PHASE3.md"), false);
});

test("the nightly run and a manual one do everything, with the long repeats", () => {
  for (const event of ["schedule", "workflow_dispatch"]) {
    const r = decide(event, { files: null, pages });
    assert.equal(r.full, true, event);
    assert.equal(r.shared, true, event);
    assert.deepEqual(r.pages, pages, event);
    assert.equal(isNightly(event), true, event);
  }
  for (const event of ["pull_request", "push"]) assert.equal(isNightly(event), false, event);
});

// The checks a report holds, from the ones the two scripts write.
const report = (...checks) => ({ checks: checks.map(([id, result = "pass"]) => ({ id, result })) });

test("a report shows whether the long repeat ran", () => {
  assert.equal(extraMissing("reader", report(["round-trips"], ["round-trips-reader"]), pages), null);
  // A failed repeat ran: the job itself fails.
  assert.equal(extraMissing("reader", report(["round-trips-reader", "fail"]), pages), null);
  for (const r of [report(["round-trips"]), report(["round-trips-reader", "not-run"]), {}]) assert.ok(extraMissing("reader", r, pages));
  const drawn = pages.map((p) => [`drawn-${p}-hc`]);
  assert.equal(extraMissing("contrast", report(...drawn), pages), null);
  assert.match(extraMissing("contrast", report(...drawn.slice(1), [`contrast-${pages[0]}`, "nightly"]), pages), /of/);
  // A pull request's round: one page, the rest left to the nightly run.
  assert.ok(extraMissing("contrast", report(["drawn-history-hc"], ["contrast-pages"]), pages));
  assert.ok(extraMissing("contrast", report(...drawn), []));
  assert.throws(() => extraMissing("other", report(), pages));
});

test("a nightly run fails unless both long repeats are shown to have run", () => {
  const needs = (reader, contrast) => ({
    memory: { result: "success", outputs: { reader } },
    stage6: { result: "success", outputs: { contrast } },
  });
  assert.deepEqual(problems(needs("true", "true"), { full: true, nightly: true }), []);
  assert.equal(problems(needs("false", "true"), { full: true, nightly: true }).length, 1);
  assert.equal(problems(needs("true", undefined), { full: true, nightly: true }).length, 1);
  assert.equal(problems({}, { full: true, nightly: true }).length, 2);
  assert.deepEqual(problems(needs("false", "false"), { full: true }), []);
});

// String pins: the jobs hand on what `result` reads.
test("the workflow's two jobs say whether their repeat ran", () => {
  const workflow = readFileSync(new URL("../workflows/native-proofs.yml", import.meta.url), "utf8");
  for (const [job, { output }] of Object.entries(NIGHTLY_EXTRAS)) {
    const from = workflow.slice(workflow.indexOf(`\n  ${job}:\n`) + 1);
    const text = from.slice(0, from.search(/\n  [a-z0-9-]+:\n/));
    assert.ok(text.includes(`${output}: \${{ steps.extra.outputs.${output} }}`), job);
    assert.ok(text.includes(`native-ci.mjs extra ${output} proofs-`), job);
  }
  assert.match(workflow, /needs: \[changes, .*memory.*stage6.*\]\n    if: \$\{\{ always\(\) \}\}/);
});

test("a push to main runs every native check when it touches one, else none", () => {
  const native = decide("push", { files: ["crates/scribe-core/src/lib.rs"], pages });
  assert.equal(native.shared, true);
  assert.deepEqual(native.pages, pages);
  assert.equal(decide("push", { files: null, pages }).shared, true);
  const other = decide("push", { files: ["README.md"], pages });
  assert.equal(other.shared, false);
  assert.deepEqual(other.pages, []);
  assert.equal(other.app, true);
});

test("a draft pull request runs no proof, and a ready one what its files need", () => {
  const files = ["native/ui/kit/buttons.slint"];
  const draft = decide("pull_request", { files, pages, draft: true });
  assert.equal(draft.shared, false);
  assert.deepEqual(draft.pages, []);
  assert.equal(decide("pull_request", { files, pages }).shared, true);
  assert.deepEqual(decide("pull_request", { files: ["native/src/pages/words/model.rs"], pages }).pages, ["words"]);
});

test("page names are taken literally", () => {
  assert.equal(pagePatterns("a.b").some((re) => re.test("native/scripts/aXb.ps1")), false);
});

// The changed files of real pull requests (2026-12-08), without the files of
// the ended comparisons with the Tauri app, and the pages their workflow
// lists.
const realPages = ["history", "general", "appearance", "microphone", "about"];
const goldens = (page, scenes) => scenes.flatMap((s) => [`native/tests/${page}-goldens/${s}-daylight.png`, `native/tests/${page}-goldens/${s}-midnight.png`]);
const pageFiles = (page) => [
  `native/src/pages/${page}.rs`,
  ...["engine", "fixtures", "model", "show", "tests"].map((m) => `native/src/pages/${page}/${m}.rs`),
  `native/tests/${page}.rs`,
  `native/tests/${page}_pictures.rs`,
  `native/ui/pages/${page}.slint`,
  `native/scripts/${page}.ps1`,
];
// #235: the General page's proof on Windows.
const pr235 = [
  "native/scripts/general.ps1",
  "native/src/window.rs",
  "native/tests/general.rs",
  "native/tests/general_pictures.rs",
];
// #236: the About page, with new kit icons and changes to buttons and nav.
const pr236 = [
  ".github/workflows/native-proofs.yml",
  "docs/PARITY.md",
  "native/gallery/web/icons.mjs",
  "native/src/pages.rs",
  "native/src/window.rs",
  ...pageFiles("about"),
  ...goldens("about", ["compact-details", "compact-releases", "copied", "details", "error", "features", "releases", "setup"]),
  "native/ui/kit/README.md",
  "native/ui/kit/base.slint",
  "native/ui/kit/buttons.slint",
  ...["arrow-up-right", "clipboard-copy", "clock", "replace", "scroll-text", "sticky-note"].map((i) => `native/ui/kit/icons/${i}.svg`),
  "native/ui/kit/nav.slint",
  "native/ui/pages/host.slint",
  "native/ui/shell.slint",
];
// #233: the Microphone page, with a new dependency and kit changes.
const pr233 = [
  ".github/workflows/native-proofs.yml",
  "docs/PARITY.md",
  "native/Cargo.lock",
  "native/Cargo.toml",
  "native/src/pages.rs",
  "native/src/window.rs",
  ...pageFiles("microphone"),
  ...goldens("microphone", ["advanced", "blocked", "compact", "default", "error", "fallback", "narrow", "testing"]),
  "native/ui/kit/README.md",
  "native/ui/kit/layout.slint",
  "native/ui/kit/select.slint",
  "native/ui/kit/status.slint",
  "native/ui/pages/host.slint",
  "native/ui/shell.slint",
];
// #232: the Appearance page, which also changes the frame.
const pr232 = [
  ".github/workflows/native-proofs.yml",
  "docs/PARITY.md",
  "native/gallery/web/icons.mjs",
  "native/src/pages.rs",
  "native/src/window.rs",
  ...pageFiles("appearance"),
  ...goldens("appearance", ["compact", "default", "error", "large", "narrow"]),
  "native/tests/appearance-goldens/custom-custom.png",
  "native/ui/frame/frame.slint",
  "native/ui/kit/README.md",
  "native/ui/kit/base.slint",
  "native/ui/kit/color.slint",
  "native/ui/kit/fields.slint",
  "native/ui/kit/icons/maximize-2.svg",
  "native/ui/kit/layout.slint",
  "native/ui/kit/nav.slint",
  "native/ui/pages/host.slint",
  "native/ui/shell.slint",
];
const realRun = (files, pageList = null) => classify(files, { pages: realPages, pageList });
const isKitFrameOrCargo = (f) => /^native\/(ui\/kit\/|ui\/frame\/|Cargo\.)/.test(f);

test("a page with its registration lines runs that page only (#235)", () => {
  const r = realRun(pr235);
  assert.equal(r.shared, false);
  assert.deepEqual(r.pages, ["general"]);
  assert.equal(r.app, false);
});

test("a new page listed in the workflow, with its registration and no kit change, runs that page only", () => {
  // #236 as it would be with its kit changes landed first.
  const files = pr236.filter((f) => !isKitFrameOrCargo(f));
  const r = realRun(files, { added: ["about"], removed: [] });
  assert.equal(r.shared, false);
  assert.deepEqual(r.pages, ["about"]);
  // The same files with the workflow changed beyond its list: everything.
  assert.equal(realRun(files, null).shared, true);
});

test("a page that changes the kit, the frame or the Cargo files runs everything (#232, #233, #236)", () => {
  const list = (page) => ({ added: [page], removed: [] });
  for (const [n, files, page] of [[232, pr232, "appearance"], [233, pr233, "microphone"], [236, pr236, "about"]]) {
    const r = realRun(files, list(page));
    assert.equal(r.shared, true, `#${n}`);
    assert.deepEqual(r.pages, realPages, `#${n}`);
  }
  // Any one of those files is enough.
  const base = pr236.filter((f) => !isKitFrameOrCargo(f));
  for (const f of ["native/ui/kit/base.slint", "native/ui/kit/icons/clock.svg", "native/ui/frame/frame.slint", "native/Cargo.toml", "native/Cargo.lock"]) {
    const r = realRun([...base, f], list("about"));
    assert.equal(r.shared, true, f);
    assert.deepEqual(r.sharedBy, [f], f);
  }
});

test("registration files without a page's own files run everything", () => {
  const registration = ["native/ui/pages/host.slint", "native/ui/shell.slint", "native/src/pages.rs", "native/src/window.rs", "native/gallery/web/icons.mjs"];
  assert.equal(realRun(registration).shared, true);
  for (const f of registration) assert.equal(realRun([f]).shared, true, f);
  // ...and with Markdown or the native docs only beside them.
  assert.equal(realRun(["native/src/window.rs", "native/README.md", "docs/PARITY.md"]).shared, true);
});

test("a name added to the page list runs that page; a removed one runs everything", () => {
  const added = realRun([".github/workflows/native-proofs.yml"], { added: ["about"], removed: [] });
  assert.equal(added.shared, false);
  assert.deepEqual(added.pages, ["about"]);
  assert.equal(realRun([".github/workflows/native-proofs.yml", ...pageFiles("about")], { added: [], removed: ["words"] }).shared, true);
  // The script beside a list-only workflow change still steers everything.
  assert.equal(realRun([".github/workflows/native-proofs.yml", ".github/scripts/native-ci.mjs"], { added: ["about"], removed: [] }).shared, true);
});

test("the page list change is read from the workflow's text", async () => {
  const { pageListChange } = await import("./native-ci.mjs");
  const wf = (pages, extra = "") => `name: Native proofs\n\nenv:\n  # The pages.\n  NATIVE_PAGES: |\n${pages.map((p) => `    ${p}\n`).join("")}\n  SAVE_CACHE: x\n\njobs:\n  shell:\n    runs-on: windows-latest${extra}\n`;
  assert.deepEqual(pageListChange(wf(["history", "general"]), wf(["history", "general", "about"])), { added: ["about"], removed: [] });
  assert.deepEqual(pageListChange(wf(["history", "general"]), wf(["history"])), { added: [], removed: ["general"] });
  assert.deepEqual(pageListChange(wf(["history"]), wf(["history", "about"]).replace(/\n/g, "\r\n")), { added: ["about"], removed: [] });
  assert.equal(pageListChange(wf(["history"]), wf(["history", "about"], "\n    timeout-minutes: 5")), null);
  assert.equal(pageListChange(wf(["history"]), wf(["history"]).replace("SAVE_CACHE: x", "SAVE_CACHE: y")), null);
  assert.equal(pageListChange("name: x\n", wf(["history"])), null);
});

test("the result check fails on a failed, cancelled or, on a full run, skipped job", async () => {
  const { problems } = await import("./native-ci.mjs");
  const ok = { shell: { result: "success" }, page: { result: "skipped" } };
  assert.deepEqual(problems(ok, { full: false }), []);
  assert.deepEqual(problems(ok, { full: true }), ["page did not run on a full run"]);
  assert.deepEqual(problems({ window: { result: "failure" }, frame: { result: "cancelled" } }, { full: false }), ["window failure", "frame cancelled"]);
});

test("the app's tauri build runs when its dependencies change", () => {
  for (const f of ["app/package.json", "app/package-lock.json", "Cargo.lock", "Cargo.toml", "app/src-tauri/Cargo.toml", "app/src-tauri/tauri.conf.json", "crates/scribe-core/Cargo.toml", ".github/workflows/ci.yml"]) {
    assert.equal(appDependencies(["README.md", f]), true, f);
  }
  for (const f of ["package.json", "package-lock.json", "native/Cargo.lock", "cli/Cargo.lock", "integrations/mcp-server/package-lock.json", "app/src/App.tsx"]) {
    assert.equal(appDependencies([f]), false, f);
  }
  // A manual run, and a list that could not be read.
  assert.equal(appDependencies(null), true);
});
