import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { isLatest } from "./stable-latest.mjs";

const script = join(dirname(fileURLToPath(import.meta.url)), "stable-latest.mjs");

test("the highest stable version is latest", () => {
  assert.equal(isLatest("v0.18.0", ["v0.17.0", "v0.16.3"]), true);
});

test("a patch of an older minor after a newer release is not latest", () => {
  assert.equal(isLatest("v0.17.1", ["v0.18.0", "v0.17.0"]), false);
});

test("a re-run of the latest tag stays latest", () => {
  assert.equal(isLatest("v0.18.0", ["v0.18.0", "v0.17.0"]), true);
});

test("numeric order, not text order", () => {
  assert.equal(isLatest("v0.10.0", ["v0.9.0", "v0.2.0"]), true);
  assert.equal(isLatest("v0.9.9", ["v0.10.0"]), false);
  assert.equal(isLatest("v1.0.0", ["v0.99.99"]), true);
});

test("pre-release and other tags are ignored", () => {
  assert.equal(isLatest("v0.18.0", ["beta", "dev", "v0.19.0-rc.1", "", "  "]), true);
});

test("the first release is latest", () => {
  assert.equal(isLatest("v0.1.0", []), true);
});

test("a tag that is not a stable release is refused", () => {
  assert.throws(() => isLatest("v0.18.0-rc.1", []));
  assert.throws(() => isLatest("0.18.0", []));
});

test("the command reads the tags from stdin", () => {
  const run = (tag, input) => spawnSync(process.execPath, [script, tag], { input, encoding: "utf8" });
  assert.equal(run("v0.17.1", "v0.18.0\nv0.17.0\n").stdout.trim(), "false");
  assert.equal(run("v0.18.1", "v0.18.0\nv0.17.0\n").stdout.trim(), "true");
  assert.equal(run("v0.18.1-rc.1", "").status, 1);
});
