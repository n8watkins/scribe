import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { WORKFLOWS, notStarted, problems } from "./required-checks.mjs";

const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8");
const passed = (name) => ({ name, status: "completed", conclusion: "success" });

test("every required check must have run and passed", () => {
  assert.deepEqual(problems(["CLI", "check / check"], [passed("CLI"), passed("check / check"), { name: "other", status: "completed", conclusion: "failure" }]), []);
  assert.deepEqual(problems(["CLI", "MCP server"], [passed("CLI")]), ["MCP server: has not run"]);
  assert.deepEqual(problems(["CLI"], [{ name: "CLI", status: "in_progress", conclusion: null }]), ["CLI: in_progress"]);
  for (const conclusion of ["failure", "cancelled", "skipped"]) {
    assert.deepEqual(problems(["CLI"], [{ name: "CLI", status: "completed", conclusion }]), [`CLI: ${conclusion}`]);
  }
  // One green run does not hide a red one of the same name.
  assert.equal(problems(["CLI"], [passed("CLI"), { name: "CLI", status: "completed", conclusion: "failure" }]).length, 1);
});

test("rules that could not be read refuse", () => {
  assert.equal(problems([], [passed("CLI")]).length, 1);
});

test("a workflow is started once per commit, and only when a push did not", () => {
  assert.deepEqual(notStarted([]), WORKFLOWS);
  // What 0a57bbd had: only runs that watch other workflows.
  assert.deepEqual(notStarted([{ path: ".github/workflows/auto-merge.yml", event: "workflow_run" }]), WORKFLOWS);
  assert.deepEqual(notStarted([{ path: WORKFLOWS[0], event: "push" }]), [WORKFLOWS[1]]);
  assert.deepEqual(notStarted(WORKFLOWS.map((path) => ({ path, event: "workflow_dispatch" }))), []);
});

test("the workflows it starts can be started by hand and run on a push to main", () => {
  for (const path of WORKFLOWS) {
    const on = read(`../../${path}`).split("\njobs:")[0];
    assert.match(on, /\n {2}workflow_dispatch:/, path);
    assert.match(on, /\n {2}push:\n {4}branches: \[main/, path);
  }
});

// v0.21.0 and v0.21.1 failed after they were tagged on an audit that
// release:check did not run.
test("release:check runs the audits CI and the release workflow run", () => {
  const { scripts } = JSON.parse(read("../../package.json"));
  assert.ok(scripts["release:check"].startsWith("node .github/scripts/required-checks.mjs release"));
  assert.ok(scripts["release:check"].includes("npm run release:audit"));
  const ours = scripts["release:audit"].split("&&").map((part) => part.trim().replace("npm --prefix app", "npm"));
  const auditsOf = (text) => [...text.matchAll(/^\s+(npm audit .*?)\s*$/gm)].map((m) => m[1]);
  const ci = read("../workflows/ci.yml");
  assert.deepEqual(ours, auditsOf(read("../workflows/release.yml")));
  assert.deepEqual(ours, auditsOf(ci.slice(ci.indexOf("\n  desktop-frontend:"), ci.indexOf("\n  cli:"))));
});
