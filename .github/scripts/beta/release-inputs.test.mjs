import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { SHELLS, TAG_DEFAULT_SHELL, refusal } from "./release-inputs.mjs";

const script = fileURLToPath(new URL("./release-inputs.mjs", import.meta.url));
const workflow = readFileSync(new URL("../../workflows/release.yml", import.meta.url), "utf8");
const beta = readFileSync(new URL("../../workflows/beta.yml", import.meta.url), "utf8");

const run = (event, refType, skipMacosLinux, windowsShell) => ({ event, refType, skipMacosLinux, windowsShell });

test("a manual run on a release tag may not skip macOS and Linux", () => {
  const reason = refusal(run("workflow_dispatch", "tag", "true", "native"));
  assert.match(reason, /skip_macos_linux/);
  assert.match(reason, /Run it from a branch instead/);
});

test("a manual run on a release tag may not pick another Windows app", () => {
  assert.match(refusal(run("workflow_dispatch", "tag", "false", "tauri")), /windows_shell=tauri/);
  // Both at once name both.
  const both = refusal(run("workflow_dispatch", "tag", "true", "tauri"));
  assert.match(both, /skip_macos_linux/);
  assert.match(both, /windows_shell=tauri/);
});

test("a manual run on a release tag with the tag push's inputs goes on", () => {
  assert.equal(refusal(run("workflow_dispatch", "tag", "false", TAG_DEFAULT_SHELL)), null);
});

test("a wrong or missing Windows app is refused, except on a push, which has no inputs", () => {
  for (const refType of ["branch", "tag"]) {
    assert.match(refusal(run("workflow_dispatch", refType, "false", "slint")), /windows_shell=slint is not a Windows app .* native or tauri/);
    assert.match(refusal(run("workflow_dispatch", refType, "false", "")), /No Windows app was chosen/);
  }
});

test("a tag push, a branch's manual run and beta.yml's call go on", () => {
  // A tag push and its rehearsal (release/vX.Y.Z) have no inputs.
  assert.equal(refusal(run("push", "tag", "", "")), null);
  assert.equal(refusal(run("push", "branch", "", "")), null);
  // The Windows-only proof runs from a branch.
  assert.equal(refusal(run("workflow_dispatch", "branch", "true", "native")), null);
  assert.equal(refusal(run("workflow_dispatch", "branch", "true", "tauri")), null);
  // beta.yml (started by hand on main) calls with windows_shell and no skip input.
  assert.equal(refusal(run("workflow_dispatch", "branch", "", "native")), null);
});

test("the command line refuses the tag case with exit code 1 and passes the rest", () => {
  const cli = (env) => {
    try {
      return { code: 0, out: execFileSync(process.execPath, [script], { env: { ...env, PATH: process.env.PATH }, encoding: "utf8" }) };
    } catch (error) {
      return { code: error.status, out: error.stdout };
    }
  };
  const refused = cli({ EVENT: "workflow_dispatch", REF_TYPE: "tag", SKIP_MACOS_LINUX: "true", WINDOWS_SHELL: "native" });
  assert.equal(refused.code, 1);
  assert.match(refused.out, /^::error::A manual run on a release tag/);
  assert.equal(cli({ EVENT: "workflow_dispatch", REF_TYPE: "tag", SKIP_MACOS_LINUX: "false", WINDOWS_SHELL: "tauri" }).code, 1);
  assert.equal(cli({ EVENT: "push", REF_TYPE: "tag", SKIP_MACOS_LINUX: "", WINDOWS_SHELL: "" }).code, 0);
  assert.equal(cli({ EVENT: "workflow_dispatch", REF_TYPE: "branch", SKIP_MACOS_LINUX: "true", WINDOWS_SHELL: "tauri" }).code, 0);
  assert.equal(cli({ EVENT: "workflow_dispatch", REF_TYPE: "branch", SKIP_MACOS_LINUX: "true", WINDOWS_SHELL: "" }).code, 1);
});

// What release.yml must keep for the rule above to hold (string pins: they
// catch a guard dropped or moved, not one that is wrong).
test("release.yml's gate runs this check, with the inputs it needs", () => {
  const gate = workflow.slice(workflow.indexOf("\n  gate:"), workflow.indexOf("\n  build-windows:"));
  assert.ok(gate.includes("run: node .github/scripts/beta/release-inputs.mjs"), "the gate runs release-inputs.mjs");
  for (const line of [
    "EVENT: ${{ github.event_name }}",
    "REF_TYPE: ${{ github.ref_type }}",
    "SKIP_MACOS_LINUX: ${{ inputs.skip_macos_linux }}",
    "WINDOWS_SHELL: ${{ inputs.windows_shell }}",
  ]) {
    assert.ok(gate.includes(line), `the gate passes ${line}`);
  }
  // Before the step that may let a release tag on.
  assert.ok(gate.indexOf("release-inputs.mjs") < gate.indexOf("release-environment.sh"));
});

test("stable releases are native, and every default in the workflows says so", () => {
  assert.equal(TAG_DEFAULT_SHELL, "native");
  // A tag push and its rehearsal take these: the concurrency group, the
  // gate, the build's time limit and the build itself.
  const fallbacks = [...workflow.matchAll(/inputs\.windows_shell \|\| '([^']*)'/g)].map((m) => m[1]);
  assert.deepEqual(fallbacks, Array(4).fill(TAG_DEFAULT_SHELL));
  // A manual run without a choice, of either workflow.
  const choice = `type: choice\n        options: [${SHELLS.join(", ")}]\n        default: ${TAG_DEFAULT_SHELL}\n`;
  for (const text of [workflow, beta]) {
    const input = text.slice(text.indexOf("\n      windows_shell:\n"));
    assert.equal(input.slice(input.indexOf("type:"), input.indexOf("type:") + choice.length), choice);
  }
  // A called run has no default to fall back on, and beta.yml passes its own.
  const called = workflow.slice(workflow.indexOf("\n  workflow_call:"), workflow.indexOf("\npermissions:"));
  assert.match(called, /windows_shell:\n\s+description: .*\n\s+type: string\n\s+required: true\n/);
  assert.doesNotMatch(called, /^\s+default:/m);
  assert.ok(beta.includes("      windows_shell: ${{ inputs.windows_shell }}\n"));
});

test("release.yml rehearses a release on its release/vX.Y.Z branch", () => {
  const push = workflow.slice(workflow.indexOf("\n  push:"), workflow.indexOf("\n  workflow_dispatch:"));
  assert.ok(push.includes('- "release/v[0-9]+.[0-9]+.[0-9]+"'));
});

test("release.yml skips macOS and Linux only off a tag", () => {
  const uses = workflow.split("\n").filter((line) => line.includes("inputs.skip_macos_linux") && !line.includes("SKIP_MACOS_LINUX:"));
  assert.equal(uses.length, 4, "linux, macos, assemble's if and WINDOWS_ONLY");
  for (const line of uses) {
    assert.ok(line.includes("github.ref_type != 'tag'"), `ignored on a tag: ${line.trim()}`);
  }
});

test("release.yml has one concurrency group per release tag", () => {
  const group = workflow.split("\n").find((line) => line.trim().startsWith("group: release-"));
  assert.ok(group.includes("github.ref_type != 'tag' && format('-{0}', inputs.windows_shell"), group);
});
