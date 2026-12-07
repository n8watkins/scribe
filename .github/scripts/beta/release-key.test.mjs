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

test("the key's name in another case counts", () => {
  const yaml = signing("").replace("secrets.TAURI_SIGNING_PRIVATE_KEY }}", "secrets.tauri_signing_private_key }}");
  assert.equal(check("w.yml", yaml, true).length, 1);
  const upper = signing("").replace("secrets.TAURI_SIGNING_PRIVATE_KEY }}", "SECRETS.Tauri_Signing_Private_Key }}");
  assert.equal(check("w.yml", upper, true).length, 1);
});

test("secrets[...] indexing is refused anywhere", () => {
  const yaml = `${signing("environment: release")}  other:\n    steps:\n      - run: echo \${{ secrets['TAURI_SIGNING_PRIVATE_KEY'] }}\n`;
  assert.equal(check("w.yml", yaml, true).length, 1);
  const built = `${signing("environment: release")}  other:\n    steps:\n      - run: echo \${{ secrets[format('TAURI_{0}', 'X')] }}\n`;
  assert.equal(check("w.yml", built, true).length, 1);
});

test("toJSON(secrets) is refused anywhere", () => {
  const yaml = `${signing("environment: release")}  other:\n    env:\n      ALL: \${{ toJSON(secrets) }}\n`;
  assert.equal(check("w.yml", yaml, true).length, 1);
  assert.equal(check("w.yml", yaml.replace("toJSON(secrets)", "tojson( Secrets )"), true).length, 1);
});

test("secrets: inherit is refused anywhere", () => {
  const yaml = `${signing("environment: release")}  call:\n    uses: ./.github/workflows/other.yml\n    secrets: inherit\n`;
  assert.equal(check("w.yml", yaml, true).length, 1);
});

test("a workflow-level env naming the key is refused", () => {
  const yaml = `env:\n  KEY: \${{ secrets.TAURI_SIGNING_PRIVATE_KEY }}\n${signing("environment: release")}`;
  assert.equal(check("w.yml", yaml, true).length, 1);
});

test("a bypass only in a comment passes", () => {
  const yaml = `${signing("environment: release")}  other:\n    steps:\n      # secrets: inherit, toJSON(secrets), secrets['X']\n      - run: make\n`;
  assert.deepEqual(check("w.yml", yaml, true), []);
});

test("jobs are read from the top-level jobs key only", () => {
  const yaml = "on:\n  push:\n    branches: [main]\njobs:\n  a:\n    steps: []\n  b:\n    steps: []\n";
  assert.deepEqual(jobs(yaml).map(([name]) => name), ["a", "b"]);
});
