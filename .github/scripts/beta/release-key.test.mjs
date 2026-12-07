import assert from "node:assert/strict";
import { test } from "node:test";
import { check, checkRepository, jobs } from "./release-key.mjs";

const signing = (environment) =>
  [
    "jobs:",
    "  build:",
    "    runs-on: ubuntu-latest",
    "    steps:",
    "      - run: make",
    "  sign-real:",
    "    runs-on: ubuntu-latest",
    ...(environment ? [`    ${environment}`] : []),
    "    steps:",
    "      - env:",
    "          TAURI_SIGNING_PRIVATE_KEY: ${{ secrets.TAURI_SIGNING_PRIVATE_KEY }}",
    "        run: sign",
    "",
  ].join("\n");

test("the repository's workflows sign only in the environment release", () => {
  assert.deepEqual(checkRepository(), []);
});

test("a signing job in the environment release passes", () => {
  assert.deepEqual(check("w.yml", signing("environment: release"), true), []);
  assert.deepEqual(check("w.yml", signing('environment: "release"'), true), []);
});

test("a signing job without the environment fails", () => {
  assert.equal(check("w.yml", signing(""), true).length, 1);
});

test("another environment fails", () => {
  assert.equal(check("w.yml", signing("environment: beta"), true).length, 1);
});

test("the environment only in a comment fails", () => {
  assert.equal(check("w.yml", signing("# environment: release"), true).length, 1);
});

test("the password alone counts as the key", () => {
  const yaml = signing("").replace("secrets.TAURI_SIGNING_PRIVATE_KEY }}", "secrets.TAURI_SIGNING_PRIVATE_KEY_PASSWORD }}");
  assert.equal(check("w.yml", yaml, true).length, 1);
});

test("the environment of another job does not count", () => {
  const yaml = signing("").replace("  build:\n    runs-on: ubuntu-latest", "  build:\n    runs-on: ubuntu-latest\n    environment: release");
  assert.equal(check("w.yml", yaml, true).length, 1);
});

test("a workflow that must sign but has no signing job fails", () => {
  assert.equal(check("w.yml", "jobs:\n  build:\n    steps:\n      - run: make\n", true).length, 1);
  assert.deepEqual(check("w.yml", "jobs:\n  build:\n    steps:\n      - run: make\n", false), []);
});

test("jobs are read from the top-level jobs key only", () => {
  const yaml = "on:\n  push:\n    branches: [main]\njobs:\n  a:\n    steps: []\n  b:\n    steps: []\n";
  assert.deepEqual(jobs(yaml).map(([name]) => name), ["a", "b"]);
});
