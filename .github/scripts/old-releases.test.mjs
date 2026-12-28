import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { LAST_TAURI, listedSum, pickNative, stableVersions } from "./old-releases.mjs";

const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8");
const NATIVE = ["0.22.0-rc.1", "0.22.0", "0.22.1", "0.23.0-rc.1"];
const pick = (version, stable, betas = [], native = NATIVE) =>
  pickNative({ version, stable, betas, isNative: (v) => native.includes(v) });

test("today no native stable release exists: the beta stands in and the skip is said", () => {
  const r = pick("0.99.0", ["0.21.2", "0.21.1"], ["0.20.1-rc.1", "0.22.0-rc.1"]);
  assert.equal(r.version, "0.22.0-rc.1");
  assert.equal(r.beta, true);
  assert.match(r.skipped, /no native stable release older than 0\.99\.0/);
});

test("with no native release at all the case is skipped, never silently", () => {
  for (const [version, stable, betas] of [
    ["0.99.0", ["0.21.2"], []],
    // The only native beta is this very version, or newer.
    ["0.22.0-rc.1", ["0.21.2"], ["0.22.0-rc.1"]],
    ["0.21.3", ["0.21.2"], ["0.22.0-rc.1"]],
  ]) {
    const r = pick(version, stable, betas);
    assert.equal(r.version, null, version);
    assert.match(r.skipped, /was not checked/, version);
  }
});

test("a native stable release is preferred to any beta, and nothing is skipped", () => {
  assert.deepEqual(pick("0.22.1", ["0.21.2", "0.22.0"], ["0.22.0-rc.1"]), { version: "0.22.0", beta: false, skipped: null });
  // The first beta of the next version goes over the stable release too.
  assert.equal(pick("0.23.0-rc.2", ["0.22.0"], ["0.23.0-rc.1"]).version, "0.22.0");
});

test("the newest one older than the build is taken, in version order", () => {
  assert.equal(pick("0.99.0", ["0.22.9", "0.22.10", "0.21.2"], [], ["0.22.9", "0.22.10"]).version, "0.22.10");
  // A re-run of a published release never installs over itself or a newer one.
  assert.equal(pick("0.22.1", ["0.22.0", "0.22.1", "0.22.2"], [], ["0.22.0", "0.22.1", "0.22.2"]).version, "0.22.0");
});

test("a Tauri release cut as a way back is passed over", () => {
  assert.equal(pick("0.22.2", ["0.22.1", "0.22.0"], [], ["0.22.0"]).version, "0.22.0");
});

test("nothing up to the last Tauri release is looked into", () => {
  const asked = [];
  pickNative({ version: "0.99.0", stable: ["0.21.2", "0.21.1"], betas: ["0.20.1-rc.1"], isNative: (v) => asked.push(v) && false });
  assert.deepEqual(asked, []);
});

test("only plain release tags are stable versions", () => {
  assert.deepEqual(stableVersions(["v0.22.0", "beta", "dev", "v0.23.0-rc.1", " v0.21.2 ", ""]), ["0.22.0", "0.21.2"]);
});

test("a file's checksum is read by its exact name", () => {
  const a = "a".repeat(64);
  const b = "b".repeat(64);
  const text = `${a}  Scribe_0.22.0_x64-setup.exe.sig\r\n${b}  Scribe_0.22.0_x64-setup.exe\r\n`;
  assert.equal(listedSum(text, "Scribe_0.22.0_x64-setup.exe"), b);
  assert.throws(() => listedSum(text, "Scribe_0.22.0_x64_en-US.msi"), /do not list/);
});

// String pins: they catch a workflow going back to "the newest release" as
// the Tauri app.
test("both bridge runs take the old installers from here", () => {
  assert.equal(LAST_TAURI.version, "0.21.2");
  const release = read("../workflows/release.yml");
  const jobs = {
    "release.yml": release.slice(release.indexOf("\n  bridge:"), release.indexOf("\n  assemble:")),
    "native-installer.yml": read("../workflows/native-installer.yml"),
  };
  for (const [name, text] of Object.entries(jobs)) {
    assert.ok(text.includes("node .github/scripts/old-releases.mjs --version"), name);
    assert.ok(!text.includes("gh release view"), `${name} looks up the newest release itself`);
    for (const part of ["tauri_tag", "tauri_setup", "tauri_msi", "native_version", "native_setup", "native_note"]) {
      assert.ok(text.includes(`steps.old.outputs.${part}`), `${name} does not pass on ${part}`);
    }
  }
});
