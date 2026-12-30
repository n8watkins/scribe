// node --test .github/scripts/native-ci.test.mjs
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { test } from "node:test";
import { mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { appDependencies, classify, decide, docsOnly, draftSkippers, extraMissing, isDraft, isNightly, JOBS, leftOutAsDraft, mergedPull, NIGHTLY_EXTRAS, pageGroups, pageListChange, pagePatterns, problems, pullProblems, RESULT, touchesNative, wholeList } from "./native-ci.mjs";

const pages = ["history", "words"];
const run = (files) => classify(files, { pages });

const workflowText = (file) => readFileSync(new URL(`../workflows/${file}`, import.meta.url), "utf8").replace(/\r\n/g, "\n");
/** A workflow's jobs, each name with its text. */
function jobsOf(file) {
  const text = workflowText(file);
  const jobs = text.slice(text.indexOf("\njobs:\n") + "\njobs:".length).split(/\n(?=  [\w-]+:\n)/).filter((job) => /^  [\w-]+:\n/.test(job));
  return Object.fromEntries(jobs.map((job) => [job.trim().split(":")[0], job]));
}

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
  // Paste last audio and Paste last note get theirs at the first start
  // (give_new_keys in hotkeys.rs).
  const hotkeys = readFileSync(new URL("../../crates/scribe-core/src/hotkeys.rs", import.meta.url), "utf8");
  const given = (letter, dev) => {
    const keys = dev ? "Ctrl+Alt+Shift+" : "Ctrl+Alt+";
    assert.ok(hotkeys.includes(`format!("${keys}{key}")`) && hotkeys.includes(`, "${letter}", b'${letter}'),`), `${keys}${letter} is in hotkeys.rs`);
    return `${keys}${letter}`;
  };
  for (const [name, dictation] of [["SHIPPED_HOTKEYS", "DEFAULT_DICTATION_BINDS"], ["DEV_HOTKEYS", "DEV_DICTATION_BINDS"]]) {
    const t = table(name);
    const dev = name === "DEV_HOTKEYS";
    const own = { ...binds(dictation), pasteLastAudio: given("A", dev), pasteLastNote: given("Q", dev) };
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

test("the web demo's own files add no proof to those the other files ask for", () => {
  const demo = "native/web-demo/src/data.rs";
  assert.deepEqual(run([demo, "native/src/pages/words/model.rs"]).pages, ["words"]);
  assert.equal(run([demo, "native/ui/kit/buttons.slint"]).shared, true);
  assert.equal(touchesNative(demo), false);
  assert.equal(touchesNative("native/web-demo.rs"), true);
});

const documents = ["README.md", "FAQ.md", "AGENTS.md", "RELEASING.md", "SECURITY.md", "native/README.md", "docs/BETA.md", "docs/assessment-2026-10/README.md"];

test("a pull request of documents only runs neither the app's jobs nor the native ones", () => {
  for (const files of [...documents.map((f) => [f]), documents]) {
    for (const draft of [false, true]) {
      const { app, rustAudit, shared, pages: own, jobs } = decide("pull_request", { files, pages, draft });
      assert.deepEqual({ app, rustAudit, shared, own, jobs }, { app: false, rustAudit: false, shared: false, own: [], jobs: [] }, files.join());
    }
  }
});

test("the Android app and the cloud connector start none of the PC app's jobs", () => {
  for (const files of [
    ["android/app/build.gradle.kts", ".github/workflows/android.yml"],
    ["connector/src/index.ts", "connector/package-lock.json", ".github/workflows/connector.yml", "docs/PHONE-CONNECTOR.md"],
  ]) {
    const { app, native, rustAudit, jobs } = decide("pull_request", { files, pages });
    assert.deepEqual({ app, native, rustAudit, jobs }, { app: false, native: false, rustAudit: false, jobs: [] }, files.join());
    assert.equal(decide("pull_request", { files: [...files, "crates/scribe-core/src/lib.rs"], pages }).app, true);
  }
  assert.equal(docsOnly(["xconnector/src/index.ts"]), false);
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

test("an unknown list, main, the nightly run and a manual one run the app's jobs whatever the files", () => {
  for (const files of [null, []]) {
    assert.equal(docsOnly(files), false);
    assert.equal(decide("pull_request", { files, pages }).app, true);
  }
  assert.equal(decide("push", { files: documents, pages }).app, true);
  for (const event of ["schedule", "workflow_dispatch"]) assert.equal(decide(event, { pages }).app, true, event);
});

// The table in native/README.md, "How the native checks run".
const shellJobs = ["shell", "gallery"];
const engineJobs = ["dictation", "e2e-native"];
const proofJobs = [...shellJobs, "build", "window", "frame", "page", "stage6", ...engineJobs];
const changed = {
  documents,
  shared: ["native/ui/kit/buttons.slint"],
  page: ["native/src/pages/words/model.rs"],
  engine: ["crates/scribe-core/src/lib.rs"],
  pageAndEngine: ["native/src/pages/words/model.rs", "crates/scribe-core/src/lib.rs"],
  engineNotes: ["crates/scribe-core/NOTES.md"],
  app: ["app/src/App.tsx"],
  webDemo: ["native/web-demo/Cargo.lock", "native/web-demo/src/lib.rs"],
  unknown: null,
  none: [],
};
/** The pull request a push came from. */
const pull = { number: 372, head: "80efd731" };

test("the jobs of a run go by its event and its files, and a push's by its pull request first", () => {
  const all = [...proofJobs, "memory"];
  for (const [event, files, options, jobs, quick = true] of [
    ["pull_request", "documents", { draft: true }, []],
    ["pull_request", "shared", { draft: true }, shellJobs],
    ["pull_request", "unknown", { draft: true }, shellJobs],
    ["pull_request", "documents", {}, []],
    ["pull_request", "shared", {}, proofJobs],
    ["pull_request", "unknown", {}, proofJobs],
    ["pull_request", "page", {}, [...shellJobs, "build", "page", "stage6"]],
    ["pull_request", "engine", {}, [...shellJobs, "build", ...engineJobs]],
    ["pull_request", "pageAndEngine", {}, [...shellJobs, "build", "page", "stage6", ...engineJobs]],
    ["pull_request", "engineNotes", {}, [...shellJobs, "build"]],
    ["pull_request", "app", {}, [...shellJobs, "build"]],
    ["pull_request", "webDemo", {}, [...shellJobs, "build"]],
    ...Object.keys(changed).map((files) => ["push", files, { pull }, shellJobs]),
    // No pull request proved these.
    ["push", "documents", {}, shellJobs],
    ["push", "engineNotes", {}, shellJobs],
    ["push", "app", {}, shellJobs],
    ["push", "webDemo", {}, shellJobs],
    ["push", "shared", {}, proofJobs],
    ["push", "page", {}, proofJobs],
    ["push", "engine", {}, proofJobs],
    ["push", "unknown", {}, proofJobs],
    ["push", "none", {}, proofJobs],
    ["workflow_dispatch", "unknown", { inputs: { quick: "true" } }, proofJobs],
    ["workflow_dispatch", "unknown", { inputs: { quick: "false" } }, all, false],
    ["workflow_dispatch", "unknown", {}, all, false],
    ["schedule", "unknown", {}, all, false],
  ]) {
    const what = `${event}, ${files}, ${JSON.stringify(options)}`;
    const r = decide(event, { files: changed[files], pages, ...options });
    assert.deepEqual([...r.jobs].sort(), [...jobs].sort(), what);
    assert.equal(r.quick, quick, what);
    assert.equal(r.draft, options.draft === true && jobs.length > 0, what);
    // A page job has pages to run, and Stage 6 every page or those.
    assert.equal(r.pages.length > 0, jobs.includes("page"), what);
    assert.equal(r.shared, jobs.includes("window"), what);
    if (r.shared) assert.deepEqual(r.pages, pages, what);
  }
});

test("each job goes by its own name on the run's list, and the last one waits for all of them", () => {
  const { changes, result, ...jobs } = jobsOf("native-proofs.yml");
  assert.deepEqual(Object.keys(jobs).sort(), [...JOBS].sort());
  for (const [job, text] of Object.entries(jobs)) {
    const listed = `contains(needs.changes.outputs.jobs, '"${job}"')`;
    // The shell's two run when the `changes` job itself failed, too.
    const rule = shellJobs.includes(job) ? `!cancelled() && (needs.changes.result != 'success' || ${listed})` : listed;
    assert.ok(text.includes(`\n    if: \${{ ${rule} }}\n`), job);
  }
  assert.ok(result.includes("\n    if: ${{ always() }}\n"));
  assert.deepEqual(result.match(/\n    needs: \[(.+)\]\n/)[1].split(", ").sort(), ["changes", ...JOBS].sort());
  // The last job reads `pull` from its results, not in an expression.
  for (const name of ["pull", ...[...workflowText("native-proofs.yml").matchAll(/needs\.changes\.outputs\.(\w+)/g)].map((m) => m[1])]) {
    assert.ok(changes.includes(`\n      ${name}: \${{ steps.changes.outputs.${name} }}\n`), name);
  }
});

test("only a round that proves a commit for main has the name main looks for, and main's has the time to wait for it", () => {
  const { result } = jobsOf("native-proofs.yml");
  // The expression means the same in JavaScript.
  const name = new Function("needs", "github", `return ${result.match(/\n    name: \$\{\{ (.+) \}\}\n/)[1]}`);
  const named = (base_ref, draft, changes = "success") => name({ changes: { result: changes, outputs: { draft } } }, { base_ref });
  assert.equal(named("main", "false"), RESULT);
  assert.equal(named("", "false"), RESULT);
  // The rules could not be worked out: a failure, as before.
  assert.equal(named("main", undefined, "failure"), RESULT);
  assert.equal(named("main", "true"), `${RESULT} (draft, no proofs)`);
  assert.equal(named("feat/kit", "false"), `${RESULT} (not against main)`);
  assert.equal(named("main", undefined, "cancelled"), `${RESULT} (canceled)`);
  assert.ok(Number(result.match(/\n    timeout-minutes: (\d+)\n/)[1]) > 60);
});

test("the tests with a main of their own run after a failed test too, but not when nextest did not start", () => {
  const { shell } = jobsOf("native-proofs.yml");
  assert.match(shell, /\n        id: nextest\n.*\n        run: cargo nextest run /);
  assert.match(shell, /- name: Run the tests with a main of their own\n        if: \$\{\{ !cancelled\(\) && steps\.nextest\.outcome != 'skipped' \}\}\n        run: cargo test .*--no-fail-fast /);
});

test("the updater runs nightly too, and no two schedules are the same", () => {
  const starts = readdirSync(new URL("../workflows/", import.meta.url)).flatMap((file) => [...workflowText(file).matchAll(/\n    - cron: "([^"]+)"/g)].map((m) => [m[1], file]));
  assert.ok(starts.some(([, file]) => file === "native-updater.yml"));
  assert.equal(new Set(starts.map(([time]) => time)).size, starts.length, JSON.stringify(starts));
});

test("the quick build has the profile whose cache it starts from, set before the cache is looked up", () => {
  const profile = (text) => Object.fromEntries([...text.matchAll(/(CARGO_PROFILE_\w+)(?:: "|=)(\w+)/g)].map((m) => [m[1], m[2]]));
  // The updater's run on main saves that cache; the installer reads it too.
  const expected = profile(workflowText("native-updater.yml"));
  assert.equal(Object.keys(expected).length, 2);
  assert.deepEqual(profile(workflowText("native-installer.yml")), expected);
  const jobs = jobsOf("native-proofs.yml");
  for (const job of ["build", "dictation"]) {
    assert.deepEqual(profile(jobs[job]), expected, job);
    assert.ok(jobs[job].indexOf("CARGO_PROFILE_") < jobs[job].indexOf("uses: Swatinem/rust-cache"), job);
  }
});

test("the pages share a few machines, each page on one of them and in its job's name", () => {
  const list = workflowText("native-proofs.yml").match(/\n  NATIVE_PAGES: \|\n((?:    \w+\n)+)/)[1].trim().split(/\s+/);
  const groups = pageGroups(list);
  assert.ok(groups.length <= Math.ceil(list.length / 4), `${groups.length} machines for ${list.length} pages`);
  assert.deepEqual(groups.flatMap((g) => g.pages.split(",")).sort(), [...list].sort());
  assert.deepEqual(groups.map((g) => g.n), groups.map((_, i) => i + 1));
  for (const g of groups) assert.equal(g.name, `pages ${g.pages.split(",").join(", ")}`);
  assert.deepEqual(pageGroups(["history"]), [{ n: 1, name: "history page", pages: "history" }]);
  // A page nobody has measured yet.
  assert.deepEqual(pageGroups(["new_page"]).map((g) => g.pages), ["new_page"]);
  assert.deepEqual(pageGroups([]), []);
});

test("anything outside native/ runs the app's jobs", () => {
  for (const f of ["app/src/App.tsx", "crates/scribe-core/src/lib.rs", "Cargo.lock", "docs/MICROPHONE-OFF.md", "README.md", ".github/workflows/ci.yml"]) {
    const r = run(["native/ui/pages/history.slint", f]);
    assert.equal(r.app, true, f);
    assert.equal(r.rustAudit, true, f);
    assert.deepEqual(r.pages, ["history"], f);
  }
  // crates/ alone asks for no page's proof, and of the shared ones only for
  // the two on the real speech engine (`decide`).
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
    assert.equal(r.app, true);
    assert.equal(r.rustAudit, true);
    assert.equal(r.shared, true);
    assert.deepEqual(r.pages, pages);
  }
});

test("the native shell is built from native/ and crates/, and its proofs read the workflow", () => {
  for (const f of ["native/ui/pages/history.slint", "crates/scribe-core/src/lib.rs", ".github/workflows/native-proofs.yml"]) assert.equal(touchesNative(f), true, f);
  for (const f of ["app/src/App.tsx", "docs/NATIVE-PHASE3.md", "native/README.md", "crates/scribe-core/NOTES.md"]) assert.equal(touchesNative(f), false, f);
});

test("the nightly run and a manual one do the long repeats, unless the manual one is quick", () => {
  assert.equal(isNightly("schedule"), true);
  // GitHub hands a manual run's inputs on as text, and none as null.
  for (const [inputs, nightly] of [[undefined, true], [null, true], [{}, true], [{ quick: "false" }, true], [{ quick: false }, true], [{ quick: "true" }, false], [{ quick: true }, false]]) {
    assert.equal(isNightly("workflow_dispatch", { inputs }), nightly, JSON.stringify(inputs));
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

/** The results `result` reads: `jobs` is the run's list, and each of its jobs passed unless `others` says otherwise. */
const needsOf = (jobs, others = {}, outputs = {}) => ({
  changes: { result: "success", outputs: { jobs: JSON.stringify(jobs), ...outputs } },
  ...Object.fromEntries(JOBS.map((job) => [job, { result: jobs.includes(job) ? "success" : "skipped", outputs: {} }])),
  ...others,
});

test("a nightly run fails unless both long repeats are shown to have run", () => {
  const needs = (reader, contrast) => needsOf(JOBS, {
    memory: { result: "success", outputs: { reader } },
    stage6: { result: "success", outputs: { contrast } },
  });
  assert.deepEqual(problems(needs("true", "true"), { nightly: true }), []);
  assert.equal(problems(needs("false", "true"), { nightly: true }).length, 1);
  assert.equal(problems(needs("true", undefined), { nightly: true }).length, 1);
  assert.equal(problems(needsOf([]), { nightly: true }).length, 2);
  assert.deepEqual(problems(needs("false", "false")), []);
});

// String pins: the jobs hand on what `result` reads.
test("the workflow's two jobs say whether their repeat ran", () => {
  const jobs = jobsOf("native-proofs.yml");
  for (const [job, { output }] of Object.entries(NIGHTLY_EXTRAS)) {
    assert.ok(jobs[job].includes(`${output}: \${{ steps.extra.outputs.${output} }}`), job);
    assert.ok(jobs[job].includes(`native-ci.mjs extra ${output} proofs-`), job);
  }
});

test("a run is a draft's only when the event and GitHub both say so", (t) => {
  // Its `::warning::` would become one of this run's own.
  t.mock.method(console, "log", () => {});
  const event = (draft) => ({ pull_request: { number: 1, draft } });
  const unasked = () => assert.fail("asked GitHub");
  assert.equal(isDraft(event(true), () => true), true);
  assert.equal(isDraft(event(true), () => false), false);
  assert.equal(isDraft(event(true), () => { throw new Error("HTTP 502"); }), false);
  assert.equal(isDraft(event(false), unasked), false);
  assert.equal(isDraft({}, unasked), false);
});

// The checks on #364's last commit (2026-12-24), as GitHub listed them. The
// run for "Ready for review" was cancelled by the one for a push of the same
// seconds, whose event still said draft: all green, and no proof ran.
const checks364 = [
  { conclusion: "cancelled", id: 159667741089, name: "Windows end-to-end" },
  { conclusion: "cancelled", id: 159667741095, name: "Native installer over the old releases (Windows)" },
  { conclusion: "cancelled", id: 159667741205, name: "Native app's updater (Windows)" },
  { conclusion: "success", id: 159667754597, name: "Native app's updater (Windows)" },
  { conclusion: "success", id: 159667754953, name: "Native installer over the old releases (Windows)" },
  { conclusion: "skipped", id: 159667809654, name: "Windows end-to-end" },
  { conclusion: "success", id: 159682726863, name: "Native checks" },
];

test("a ready pull request lacks what a run left out because it took it for a draft", () => {
  const skippers = ["Windows end-to-end", "Native installer over the old releases (Windows)", "Native app's updater (Windows)", "Installer upgrade"];
  const seen = leftOutAsDraft({ ranAsDraft: true, skippers, checks: checks364 });
  assert.equal(seen.length, 2);
  assert.match(seen[0], /this run left its proofs out/);
  assert.match(seen[1], /"Windows end-to-end" was skipped/);
  // The newest check of a name counts: a run after the skipped one, still going.
  const later = [{ conclusion: null, id: 159690000000, name: "Windows end-to-end" }, ...checks364];
  assert.deepEqual(leftOutAsDraft({ ranAsDraft: false, skippers, checks: later }), []);
  assert.deepEqual(leftOutAsDraft({ ranAsDraft: false, skippers: [], checks: checks364 }), []);
});

/** Stands in for GitHub: one of these answers per question, the last one from then on. An Error is thrown. */
const answering = (...answers) => () => {
  const answer = answers.length > 1 ? answers.shift() : answers[0];
  if (answer instanceof Error) throw answer;
  return answer;
};
const noAnswer = new Error("HTTP 502");

test("a push's pull request is the merged one with that very commit, asked for again while GitHub names none", (t) => {
  t.mock.method(console, "log", () => {});
  const merged = { number: 372, merged_at: "2026-12-24T22:47:52Z", merge_commit_sha: "df821c2b", head: { sha: "80efd731" } };
  // Others that hold the commit: one still open, one merged elsewhere, and one
  // whose own head was pushed to main.
  const others = [{ ...merged, number: 1, merged_at: null }, { ...merged, number: 2, merge_commit_sha: "bfc559c0" }, { ...merged, number: 3, head: { sha: "df821c2b" } }];
  for (const [answers, found, pauses] of [
    [[[...others, merged]], pull, 0],
    [[[], noAnswer, [merged]], pull, 2],
    [[[]], null, 2],
    [[others], null, 2],
    [[noAnswer], null, 2],
  ]) {
    const pause = t.mock.fn();
    assert.deepEqual(mergedPull("df821c2b", answering(...answers), pause), found);
    assert.equal(pause.mock.callCount(), pauses);
  }
});

test("main's commit is proved by the newest result on its pull request's head, waited for up to an hour", (t) => {
  t.mock.method(console, "log", () => {});
  const check = (id, conclusion, name = RESULT) => ({ id, name, conclusion });
  const draft = check(9, "success", `${RESULT} (draft, no proofs)`);
  for (const [what, answers, found, pauses] of [
    ["passed", [[check(1, "success")]], null, 0],
    // A round that a newer one cancelled leaves a failure on the same commit.
    ["passed in a newer round", [[check(2, "success"), check(1, "failure")]], null, 0],
    ["failed in a newer round", [[check(1, "success"), check(2, "failure")]], /ended with failure/, 0],
    ["not there, then under way, then no answer, then passed", [[], [check(1, null)], noAnswer, [check(1, "success")]], null, 3],
    ["under way, then failed", [[check(1, null)], [check(1, "failure")]], /ended with failure/, 1],
    ...["cancelled", "skipped", "neutral", "timed_out"].map((other) => [other, [[check(1, other)]], new RegExp(`ended with ${other}`), 0]),
    ["never there", [[]], /is not there yet/, 60],
    ["only a draft's", [[draft]], /is not there yet/, 60],
    ["never ended", [[check(1, null)]], /has not ended/, 60],
    ["never an answer", [noAnswer], /could not be read \(HTTP 502\)/, 60],
  ]) {
    const pause = t.mock.fn();
    const seen = pullProblems(pull, answering(...answers), { pause });
    assert.equal(seen.length, found ? 1 : 0, what);
    assert.equal(pause.mock.callCount(), pauses, what);
    if (!found) continue;
    assert.match(seen[0], found, what);
    assert.match(seen[0], /pull request #372 .*: fix it, or run the proofs on main by hand with gh workflow run native-proofs\.yml -R n8watkins\/scribe --ref main -f quick=true$/, what);
  }
});

test("a file list shorter than GitHub's own count, or as long as it can get, is not known", (t) => {
  t.mock.method(console, "log", () => {});
  const listed = [["native/src/pages/words/new.rs", "native/src/pages/words/old.rs"], ["README.md"]];
  assert.deepEqual(wholeList(listed, 2), ["native/src/pages/words/new.rs", "native/src/pages/words/old.rs", "README.md"]);
  // Three names, but two files of three.
  assert.equal(wholeList(listed, 3), null);
  assert.equal(wholeList(Array(3000).fill(["README.md"]), 3000), null);
});

test("every job that skips a draft is one the last check looks up", () => {
  const found = {};
  for (const file of readdirSync(new URL("../workflows/", import.meta.url))) {
    const text = workflowText(file);
    // Only the two gates below run on a draft alone.
    const rules = (text.match(/^    if: .*\bdraft\b.*$/gm) ?? []).filter((rule) => !rule.includes("draft == true"));
    const names = draftSkippers(text);
    assert.equal(names.length, rules.length, file);
    if (names.length) found[file] = names;
  }
  assert.deepEqual(found["native-installer.yml"], ["Native installer over the old releases (Windows)"]);
  assert.deepEqual(found["native-updater.yml"], ["Native app's updater (Windows)"]);
  assert.ok(found["e2e-windows.yml"] && found["updater.yml"] && found["installer-upgrade.yml"], JSON.stringify(found));
});

test("the native installer and updater ask GitHub whether the pull request is still a draft", () => {
  for (const file of ["native-installer.yml", "native-updater.yml"]) {
    const { draft, ...jobs } = jobsOf(file);
    assert.ok(draft.includes("\n    if: ${{ github.event.pull_request.draft == true }}\n"), file);
    assert.ok(draft.includes("\n      pull-requests: read"), file);
    assert.ok(draft.includes("\n      draft: ${{ steps.draft.outputs.draft }}\n"), file);
    assert.ok(draft.includes("run: node .github/scripts/native-ci.mjs draft"), file);
    assert.equal(Object.keys(jobs).length, 1, file);
    for (const text of Object.values(jobs)) {
      assert.ok(text.includes("\n    needs: draft\n    if: ${{ !cancelled() && needs.draft.outputs.draft != 'true' }}\n"), file);
    }
  }
});

/**
 * One command of the script, run as the workflows run it, with a `gh` that
 * answers from `answers`: a part of its arguments, and what it prints. It
 * fails for anything else, as GitHub does when it cannot answer.
 */
function command(name, { event = "pull_request", payload = {}, needs, answers = {} }) {
  const dir = mkdtempSync(join(tmpdir(), "native-ci-"));
  try {
    writeFileSync(join(dir, "event.json"), JSON.stringify(payload));
    writeFileSync(join(dir, "gh"), `#!${process.execPath}
const args = process.argv.slice(2).join(" ");
const found = Object.entries(${JSON.stringify(answers)}).find(([part]) => args.includes(part));
if (!found) { console.error("HTTP 502: " + args); process.exit(1); }
console.log(found[1]);
`, { mode: 0o755 });
    const { status, stdout, stderr } = spawnSync(process.execPath, [fileURLToPath(new URL("./native-ci.mjs", import.meta.url)), name], {
      encoding: "utf8",
      env: { PATH: `${dir}:${process.env.PATH}`, GITHUB_EVENT_NAME: event, GITHUB_EVENT_PATH: join(dir, "event.json"), GITHUB_REPOSITORY: "o/r", NATIVE_PAGES: pages.join("\n"), NEEDS: JSON.stringify(needs) },
    });
    const outputs = Object.fromEntries([...stdout.matchAll(/^([a-z_]+)=(.*)$/gm)].map((m) => [m[1], m[2]]));
    return { status, stdout, stderr, outputs, jobs: JSON.parse(outputs.jobs ?? "null") };
  } finally {
    rmSync(dir, { recursive: true });
  }
}
const draftEvent = { pull_request: { number: 364, draft: true, changed_files: 1, head: { sha: "aeca621" } } };
const files364 = { "pulls/364/files": '["native/ui/kit/buttons.slint"]' };

test("a push seconds after the ready click runs the proofs, though its event says draft (#364)", () => {
  const ready = command("changes", { payload: draftEvent, answers: { ...files364, "pulls/364 --jq .draft": "false" } });
  assert.equal(ready.status, 0, ready.stderr);
  assert.deepEqual(ready.jobs.sort(), [...proofJobs].sort());
  assert.equal(ready.outputs.draft, "false");
  const draft = command("changes", { payload: draftEvent, answers: { ...files364, "pulls/364 --jq .draft": "true" } });
  assert.deepEqual(draft.jobs.sort(), [...shellJobs].sort());
  assert.equal(draft.outputs.draft, "true");
  // GitHub does not say: the proofs run.
  const unknown = command("changes", { payload: draftEvent, answers: files364 });
  assert.deepEqual(unknown.jobs.sort(), [...proofJobs].sort());
  // The installer's and the updater's gate asks the same way.
  assert.equal(command("draft", { payload: draftEvent, answers: { "pulls/364 --jq .draft": "false" } }).outputs.draft, "false");
  assert.equal(command("draft", { payload: draftEvent, answers: { "pulls/364 --jq .draft": "true" } }).outputs.draft, "true");
  assert.equal(command("draft", { payload: draftEvent }).outputs.draft, "false");
});

test("the last check fails when the pull request is ready and a run left its proofs out as a draft's (#364)", () => {
  const checks = { "commits/aeca621/check-runs": checks364.map((check) => JSON.stringify(check)).join("\n") };
  const needs = needsOf(shellJobs, {}, { draft: "true" });
  const ready = command("result", { payload: draftEvent, needs, answers: { ...checks, "pulls/364 --jq .draft": "false" } });
  assert.equal(ready.status, 1, ready.stdout);
  assert.match(ready.stdout, /::error::.*this run left its proofs out.*"Windows end-to-end" was skipped/);
  const draft = command("result", { payload: draftEvent, needs, answers: { "pulls/364 --jq .draft": "true" } });
  assert.equal(draft.status, 0, draft.stdout + draft.stderr);
  // Its own proofs ran, but another workflow's job was skipped.
  const other = command("result", { payload: draftEvent, needs: needsOf(proofJobs, {}, { draft: "false" }), answers: { ...checks, "pulls/364 --jq .draft": "false" } });
  assert.equal(other.status, 1, other.stdout);
  assert.doesNotMatch(other.stdout, /this run left its proofs out/);
  // Neither a pull request nor a push that came from one: nothing is asked.
  assert.equal(command("result", { event: "push", needs: needsOf(shellJobs, {}, { pull: "" }) }).status, 0);
});

test("a pull request whose file list is too short runs every proof", () => {
  const ready = (changed_files) => command("changes", { payload: { pull_request: { number: 1, changed_files } }, answers: { "pulls/1/files": '["native/src/pages/words/model.rs","native/src/pages/words/old.rs"]' } });
  assert.deepEqual(ready(1).jobs, [...shellJobs, "build", "page", "stage6"]);
  assert.equal(ready(1).outputs.pull, "");
  assert.deepEqual(ready(2).jobs, proofJobs);
});

test("a merge hands its pull request on, and main's last check goes by that one's", () => {
  const payload = { before: "bfc559c0", after: "df821c2b" };
  const { status, stderr, stdout, jobs, outputs } = command("changes", {
    event: "push",
    payload,
    answers: {
      "compare/bfc559c0...df821c2b": "native/ui/kit/buttons.slint",
      "commits/df821c2b/pulls": JSON.stringify([{ number: 372, merged_at: "2026-12-24T22:47:52Z", merge_commit_sha: "df821c2b", head: { sha: "80efd731" } }]),
    },
  });
  assert.equal(status, 0, stderr);
  assert.deepEqual(jobs, shellJobs);
  assert.deepEqual(JSON.parse(outputs.pull), pull);
  assert.match(stdout, /pull request #372/);

  const result = (conclusion, others) => command("result", {
    event: "push",
    payload,
    needs: needsOf(shellJobs, others, { pull: outputs.pull }),
    answers: { "commits/80efd731/check-runs": JSON.stringify({ id: 1, name: RESULT, conclusion }) },
  });
  const passed = result("success");
  assert.equal(passed.status, 0, passed.stdout + passed.stderr);
  assert.match(passed.stdout, /pull request #372 \(80efd731\) ended with success/);
  const failed = result("failure");
  assert.equal(failed.status, 1, failed.stdout);
  assert.match(failed.stdout, /::error::.*pull request #372 .*ended with failure/);
  // A run that is red already looks once and does not wait.
  const red = result(null, { shell: { result: "failure" } });
  assert.equal(red.status, 1, red.stdout);
  assert.match(red.stdout, /::error::Native checks: shell failure; .*pull request #372 .*has not ended/);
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

test("the page list change is read from the workflow's text", () => {
  const wf = (pages, extra = "") => `name: Native proofs\n\nenv:\n  # The pages.\n  NATIVE_PAGES: |\n${pages.map((p) => `    ${p}\n`).join("")}\n  SAVE_CACHE: x\n\njobs:\n  shell:\n    runs-on: windows-latest${extra}\n`;
  assert.deepEqual(pageListChange(wf(["history", "general"]), wf(["history", "general", "about"])), { added: ["about"], removed: [] });
  assert.deepEqual(pageListChange(wf(["history", "general"]), wf(["history"])), { added: [], removed: ["general"] });
  assert.deepEqual(pageListChange(wf(["history"]), wf(["history", "about"]).replace(/\n/g, "\r\n")), { added: ["about"], removed: [] });
  assert.equal(pageListChange(wf(["history"]), wf(["history", "about"], "\n    timeout-minutes: 5")), null);
  assert.equal(pageListChange(wf(["history"]), wf(["history"]).replace("SAVE_CACHE: x", "SAVE_CACHE: y")), null);
  assert.equal(pageListChange("name: x\n", wf(["history"])), null);
});

test("the last check fails on a job that failed, was cancelled, or was on the list and did not run", () => {
  assert.deepEqual(problems(needsOf(shellJobs)), []);
  assert.deepEqual(problems(needsOf([])), []);
  assert.deepEqual(problems(needsOf(proofJobs, { window: { result: "failure" }, frame: { result: "cancelled" } })), ["window failure", "frame cancelled"]);
  // A release build that failed: the proofs that wait for it are skipped.
  assert.deepEqual(problems(needsOf(proofJobs, { build: { result: "failure" }, window: { result: "skipped" }, page: { result: "skipped" } })), ["build failure", "did not run: window, page"]);
  // The `changes` job failed: the shell's two run, and no list says so.
  const lost = needsOf(shellJobs, { changes: { result: "failure", outputs: {} } });
  assert.deepEqual(problems(lost), ["changes failure", "nothing says which jobs this run has"]);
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
