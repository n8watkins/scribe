// Which of release.yml's jobs run, and when: the workflow's own `needs` and
// `if` lines, evaluated for each kind of run and for every job that may fail.
// A release is Windows only, so nothing here may wait for, or name, a macOS or
// Linux build; and nothing may be assembled, signed or published early.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

const workflow = readFileSync(new URL("../../workflows/release.yml", import.meta.url), "utf8");

/** Each job's text, `needs` and `if`, in the file's order (a job comes after those it needs). */
const jobs = workflow
  .slice(workflow.indexOf("\njobs:\n") + "\njobs:\n".length)
  .split(/^(?=  [a-z-]+:$)/m)
  .filter((block) => /^  [a-z-]+:\n/.test(block))
  .map((block) => {
    const needs = block.match(/^    needs: (.+)$/m)?.[1] ?? "";
    const condition = block.match(/^    if: >-\n((?:      .+\n)+)/m)?.[1] ?? block.match(/^    if: (.+)$/m)?.[1] ?? "";
    return {
      name: block.match(/^  ([a-z-]+):/)[1],
      block,
      needs: needs.replace(/[[\]]/g, "").split(",").map((name) => name.trim()).filter(Boolean),
      condition: condition.trim().replace(/^\$\{\{([\s\S]*)\}\}$/, "$1").trim(),
    };
  });
const job = (name) => jobs.find((entry) => entry.name === name);

/**
 * The result of every job for one run. `broken` maps a job to the result it
 * ends with if it starts ("failure" or "cancelled").
 */
function simulate({ event = "push", refType = "tag", ref = "refs/tags/v0.22.0", flavor = "", shell = "" }, broken = {}) {
  const results = {};
  const ancestors = (name) => job(name).needs.flatMap((need) => [need, ...ancestors(need)]);
  for (const { name, needs, condition } of jobs) {
    const before = ancestors(name).map((other) => results[other]);
    const context = {
      inputs: { flavor, windows_shell: shell },
      github: { event_name: event, ref_type: refType, ref },
      needs: Object.fromEntries(needs.map((need) => [need, { result: results[need], outputs: { shell: shell || "native" } }])),
      always: () => true,
      cancelled: () => false,
      failure: () => before.includes("failure"),
      success: () => before.every((result) => result === "success"),
      startsWith: (text, start) => text.startsWith(start),
    };
    // GitHub adds success() to a condition that names no status function.
    const full = /\b(always|cancelled|failure|success)\(\)/.test(condition) ? condition : `success() && (${condition || "true"})`;
    const js = full.replace(/needs\.([a-z-]+)/g, 'needs["$1"]').replace(/([^=!])==([^=])/g, "$1===$2");
    const runs = Function(...Object.keys(context), `return Boolean(${js});`)(...Object.values(context));
    results[name] = runs ? (broken[name] ?? "success") : "skipped";
  }
  return results;
}

const TAG = {};
const REHEARSAL = { refType: "branch", ref: "refs/heads/release/v0.22.0" };
const MANUAL_NATIVE = { event: "workflow_dispatch", refType: "branch", ref: "refs/heads/x", shell: "native" };
const MANUAL_TAURI = { ...MANUAL_NATIVE, shell: "tauri" };
const BETA = { event: "workflow_dispatch", refType: "branch", ref: "refs/heads/main", flavor: "beta", shell: "native" };
const ran = (results) => Object.keys(results).filter((name) => results[name] !== "skipped");

test("release.yml has these jobs, and none for macOS or Linux", () => {
  assert.deepEqual(jobs.map(({ name }) => name), [
    "gate", "build-windows", "smoke-install", "bridge", "assemble", "sign-real", "sign-throwaway", "feed", "publish",
  ]);
  assert.deepEqual(job("assemble").needs, ["build-windows", "smoke-install", "bridge"]);
  assert.doesNotMatch(workflow, /uses: \.\/\.github\/workflows\/(macos|linux)\.yml|skip_macos_linux|\.dmg|\.AppImage|\.deb\b/);
});

test("a tag is signed with the updater key and published", () => {
  assert.deepEqual(ran(simulate(TAG)), ["gate", "build-windows", "smoke-install", "bridge", "assemble", "sign-real", "feed", "publish"]);
});

test("a rehearsal and a manual run from a branch go as far as the feed, with a throwaway key", () => {
  const all = ["gate", "build-windows", "smoke-install", "bridge", "assemble", "sign-throwaway", "feed"];
  assert.deepEqual(ran(simulate(REHEARSAL)), all);
  assert.deepEqual(ran(simulate(MANUAL_NATIVE)), all);
  // The bridge is for the native app only, and a Tauri build goes on without it.
  assert.deepEqual(ran(simulate(MANUAL_TAURI)), all.filter((name) => name !== "bridge"));
});

test("a beta is built and tested here, and nothing more", () => {
  assert.deepEqual(ran(simulate(BETA)), ["gate", "build-windows", "smoke-install", "bridge"]);
});

test("a job that fails or is cancelled stops everything after it", () => {
  const path = ["gate", "build-windows", "smoke-install", "bridge", "assemble", "sign-real", "feed"];
  for (const name of path) {
    for (const result of ["failure", "cancelled"]) {
      const results = simulate(TAG, { [name]: result });
      assert.equal(results.publish, "skipped", `${name}: ${result} still published`);
      if (path.indexOf(name) < path.indexOf("sign-real")) {
        assert.equal(results["sign-real"], "skipped", `${name}: ${result} still asked for the updater key`);
      }
      if (path.indexOf(name) < path.indexOf("assemble")) {
        assert.equal(results.assemble, "skipped", `${name}: ${result} still assembled`);
      }
    }
  }
});

// The step itself, on a folder like the one the Windows build leaves.
test("assemble takes the listed Windows files, and stops when one is missing", { skip: process.platform === "win32" }, () => {
  const step = job("assemble").block.split("      - name: Check and checksum\n        run: |\n")[1].split("\n\n")[0].replace(/^ {10}/gm, "");
  const files = ["Scribe_0.22.0_x64-setup.exe", "Scribe_0.22.0_x64_en-US.msi", "scribe-0.22.0.cdx.json"];
  /** Runs the step without `absent`, which the build's list names or not. */
  const run = (absent, listed) => {
    const dir = mkdtempSync(join(tmpdir(), "scribe-assemble-"));
    try {
      mkdirSync(join(dir, "candidate"));
      for (const name of [...files, "version.txt", "flavor.txt"]) {
        if (name !== absent) writeFileSync(join(dir, "candidate", name), name);
      }
      const lines = files.filter((name) => listed || name !== absent).map((name) => `${createHash("sha256").update(name).digest("hex")}  ${name}\r\n`);
      writeFileSync(join(dir, "candidate", "SHA256SUMS.txt"), lines.join(""));
      try {
        execFileSync("bash", ["-c", step], { cwd: dir, env: { PATH: process.env.PATH, VERSION: "0.22.0" }, stdio: "pipe" });
      } catch {
        return null;
      }
      return readdirSync(join(dir, "release")).sort();
    } finally {
      rmSync(dir, { recursive: true });
    }
  };
  assert.deepEqual(run("", true), [...files, "SHA256SUMS.txt"].sort());
  for (const name of files) {
    assert.equal(run(name, true), null, `${name} listed but gone`);
    assert.equal(run(name, false), null, `${name} never built`);
  }
});
