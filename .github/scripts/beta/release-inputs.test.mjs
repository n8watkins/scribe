import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { TAG_DEFAULT_SHELL, refusal } from "./release-inputs.mjs";

const script = fileURLToPath(new URL("./release-inputs.mjs", import.meta.url));
const workflow = readFileSync(new URL("../../workflows/release.yml", import.meta.url), "utf8");

const run = (event, refType, skipMacosLinux, windowsShell) => ({ event, refType, skipMacosLinux, windowsShell });

test("a manual run on a release tag may not skip macOS and Linux", () => {
  const reason = refusal(run("workflow_dispatch", "tag", "true", "tauri"));
  assert.match(reason, /skip_macos_linux/);
  assert.match(reason, /Run it from a branch instead/);
});

test("a manual run on a release tag may not pick another Windows app", () => {
  assert.match(refusal(run("workflow_dispatch", "tag", "false", "native")), /windows_shell=native/);
  // Both at once name both.
  const both = refusal(run("workflow_dispatch", "tag", "true", "native"));
  assert.match(both, /skip_macos_linux/);
  assert.match(both, /windows_shell=native/);
});

test("a manual run on a release tag with the tag push's inputs goes on", () => {
  assert.equal(refusal(run("workflow_dispatch", "tag", "false", TAG_DEFAULT_SHELL)), null);
  assert.equal(refusal(run("workflow_dispatch", "tag", "false", "")), null);
});

test("a tag push, a branch's manual run and beta.yml's call go on", () => {
  // A tag push has no inputs.
  assert.equal(refusal(run("push", "tag", "", "")), null);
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
  const refused = cli({ EVENT: "workflow_dispatch", REF_TYPE: "tag", SKIP_MACOS_LINUX: "true", WINDOWS_SHELL: "tauri" });
  assert.equal(refused.code, 1);
  assert.match(refused.out, /^::error::A manual run on a release tag/);
  assert.equal(cli({ EVENT: "workflow_dispatch", REF_TYPE: "tag", SKIP_MACOS_LINUX: "false", WINDOWS_SHELL: "native" }).code, 1);
  assert.equal(cli({ EVENT: "push", REF_TYPE: "tag", SKIP_MACOS_LINUX: "", WINDOWS_SHELL: "" }).code, 0);
  assert.equal(cli({ EVENT: "workflow_dispatch", REF_TYPE: "branch", SKIP_MACOS_LINUX: "true", WINDOWS_SHELL: "native" }).code, 0);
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
  // The default app a tag push builds is the one this script compares with.
  assert.ok(workflow.includes(`inputs.windows_shell || '${TAG_DEFAULT_SHELL}'`));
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
