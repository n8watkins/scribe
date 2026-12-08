// node --test .github/scripts/native-ci.test.mjs
import assert from "node:assert/strict";
import { test } from "node:test";
import { classify, pagePatterns, touchesNative } from "./native-ci.mjs";

const pages = ["history", "words"];
const run = (files) => classify(files, { pages });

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
    "native/gallery/web/history-compare.mjs",
    "native/gallery/web/history-scenes.mjs",
  ]) {
    const r = run([f]);
    assert.equal(r.shared, false, f);
    assert.deepEqual(r.pages, ["history"], f);
    assert.equal(r.app, false, f);
    assert.equal(r.rustAudit, false, f);
    assert.equal(r.allThemes, false, f);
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
    "native/gallery/web/frontend.mjs",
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

test("kit, frame and theme files draw every theme", () => {
  for (const f of ["native/ui/kit/buttons.slint", "native/ui/frame/frame.slint", "native/ui/kit/theme.slint", "native/scripts/frame.ps1"]) {
    assert.equal(run([f]).allThemes, true, f);
  }
  assert.equal(run(["native/src/window.rs"]).allThemes, false);
});

test("the lock runs the Rust audit, not the app's other jobs", () => {
  const r = run(["native/Cargo.lock"]);
  assert.equal(r.app, false);
  assert.equal(r.rustAudit, true);
  assert.equal(r.shared, true);
});

test("Markdown under native/ and the native docs run no proof and skip the app", () => {
  const r = run(["native/README.md", "docs/NATIVE-PHASE3.md", "docs/PARITY.md"]);
  assert.equal(r.shared, false);
  assert.deepEqual(r.pages, []);
  assert.equal(r.app, false);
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
    assert.equal(r.allThemes, true, f);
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

test("page names are taken literally", () => {
  assert.equal(pagePatterns("a.b").some((re) => re.test("native/scripts/aXb.ps1")), false);
});

test("the result check fails on a failed, cancelled or, on a full run, skipped job", async () => {
  const { problems } = await import("./native-ci.mjs");
  const ok = { shell: { result: "success" }, page: { result: "skipped" } };
  assert.deepEqual(problems(ok, { full: false }), []);
  assert.deepEqual(problems(ok, { full: true }), ["page did not run on a full run"]);
  assert.deepEqual(problems({ look: { result: "failure" }, frame: { result: "cancelled" } }, { full: false }), ["look failure", "frame cancelled"]);
});
