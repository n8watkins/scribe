// Tests for semver-compare.mjs (the order the native updater uses).
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { compare } from "./semver-compare.mjs";

const script = fileURLToPath(new URL("./semver-compare.mjs", import.meta.url));

test("a release candidate is older than its release", () => {
  assert.equal(compare("0.7.0-rc.2", "0.7.0"), -1);
  assert.equal(compare("0.7.0", "0.7.0-rc.2"), 1);
});

test("pre-release numbers compare as numbers", () => {
  assert.equal(compare("0.7.0-rc.9", "0.7.0-rc.10"), -1);
  assert.equal(compare("0.7.0-rc.10", "0.7.0-rc.9"), 1);
  assert.equal(compare("0.7.0-rc.1", "0.7.0-rc.1"), 0);
});

test("the core decides before the pre-release", () => {
  assert.equal(compare("0.7.1-rc.1", "0.7.0"), 1);
  assert.equal(compare("0.8.0-rc.1", "0.7.9"), 1);
  assert.equal(compare("1.0.0", "0.99.99"), 1);
});

test("SemVer's own ordering of pre-releases", () => {
  const ordered = ["1.0.0-alpha", "1.0.0-alpha.1", "1.0.0-alpha.beta", "1.0.0-beta", "1.0.0-beta.2", "1.0.0-beta.11", "1.0.0-rc.1", "1.0.0"];
  for (let i = 0; i + 1 < ordered.length; i++) assert.equal(compare(ordered[i], ordered[i + 1]), -1, `${ordered[i]} < ${ordered[i + 1]}`);
});

test("build metadata is ignored", () => {
  assert.equal(compare("0.7.0+a", "0.7.0+b"), 0);
});

test("the command prints the order and refuses what is not a version", () => {
  const ok = spawnSync(process.execPath, [script, "0.7.0-rc.2", "0.7.0"], { encoding: "utf8" });
  assert.equal(ok.status, 0);
  assert.equal(ok.stdout.trim(), "-1");
  for (const bad of [["nope", "0.7.0"], ["0.7", "0.7.0"], ["0.7.0"]]) {
    const r = spawnSync(process.execPath, [script, ...bad], { encoding: "utf8" });
    assert.equal(r.status, 1);
    assert.match(r.stderr, /semver-compare:/);
  }
});
