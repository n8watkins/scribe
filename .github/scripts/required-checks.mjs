#!/usr/bin/env node
// The checks main's ruleset requires, on one commit of main.
//
//   node .github/scripts/required-checks.mjs release    # npm run release:check
//   node .github/scripts/required-checks.mjs start      # main-checks.yml
//
// `release` refuses to go on unless every required check passed on the commit
// checked out. release-kit runs release:check on the commit it is about to
// release, before it commits or tags anything; the owner may bypass main's
// rules, so without this a tag can be pushed while CI is red or still running
// (v0.21.1 was). On a branch releases are not cut from it only says so.
//
// `start` starts CI and the commit check on main's newest commit when neither
// a push nor an earlier call did. GitHub starts no workflow for a push made
// with a workflow's own token, which is how update pull requests are merged
// (auto-merge.yml), so those commits had no checks and beta.yml refused them.
// A run started with workflow_dispatch is the exception to that rule.
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";

const REPOSITORY = process.env.GITHUB_REPOSITORY || "n8watkins/scribe";

/** The workflows whose jobs main requires. Both start on a push to main and by hand. */
export const WORKFLOWS = [".github/workflows/ci.yml", ".github/workflows/commits.yml"];

/**
 * What is wrong with a commit's required checks, one line per check; empty
 * when all passed. As beta.yml reads them: the latest run of each check suite
 * must have ended in success, and there must be one.
 * @param {string[]} required
 * @param {{name: string, status: string, conclusion: string | null}[]} runs
 */
export function problems(required, runs) {
  if (required.length === 0) return ["main requires no checks, or they could not be read"];
  return required.flatMap((name) => {
    const mine = runs.filter((run) => run.name === name);
    if (mine.length === 0) return [`${name}: has not run`];
    const bad = mine.find((run) => run.status !== "completed" || run.conclusion !== "success");
    return bad ? [`${name}: ${bad.status === "completed" ? bad.conclusion : bad.status}`] : [];
  });
}

/** The workflows with no run of their own on a commit yet, whatever became of it. */
export function notStarted(runs) {
  const started = runs.filter((run) => run.event === "push" || run.event === "workflow_dispatch").map((run) => run.path);
  return WORKFLOWS.filter((workflow) => !started.includes(workflow));
}

const run = (command, args) => execFileSync(command, args, { encoding: "utf8", maxBuffer: 64 * 1024 * 1024 }).trim();
const lines = (text) => text.split("\n").filter(Boolean).map((line) => JSON.parse(line));

function release() {
  const branch = run("git", ["rev-parse", "--abbrev-ref", "HEAD"]);
  const { branches = ["main"] } = JSON.parse(readFileSync(".release.json", "utf8"));
  if (!branches.includes(branch)) {
    console.log(`required-checks: "${branch}" is not a branch releases are cut from, so main's required checks were not looked at`);
    return 0;
  }
  const sha = run("git", ["rev-parse", "HEAD"]);
  const contexts = '.[] | select(.type == "required_status_checks") | .parameters.required_status_checks[].context | tojson';
  const required = [...new Set(lines(run("gh", ["api", `repos/${REPOSITORY}/rules/branches/main`, "--jq", contexts])))];
  const checkRuns = ["api", "--paginate", `repos/${REPOSITORY}/commits/${sha}/check-runs?filter=latest&per_page=100`];
  const runs = lines(run("gh", [...checkRuns, "--jq", ".check_runs[] | {name, status, conclusion} | tojson"]));
  const bad = problems(required, runs);
  if (bad.length === 0) {
    console.log(`required-checks: all ${required.length} required checks passed on ${sha.slice(0, 12)}`);
    return 0;
  }
  console.error(`required-checks: ${sha.slice(0, 12)} is not ready to release:\n  ${bad.join("\n  ")}`);
  console.error(`Wait for the checks or fix them, then try again: https://github.com/${REPOSITORY}/commit/${sha}`);
  return 1;
}

function start() {
  const sha = run("gh", ["api", `repos/${REPOSITORY}/commits/main`, "--jq", ".sha"]);
  const workflowRuns = ["api", "--paginate", `repos/${REPOSITORY}/actions/runs?head_sha=${sha}&per_page=100`];
  const missing = notStarted(lines(run("gh", [...workflowRuns, "--jq", ".workflow_runs[] | {path, event} | tojson"])));
  if (missing.length === 0) console.log(`The checks of ${sha} were started already.`);
  for (const workflow of missing) {
    const file = workflow.split("/").pop();
    if (process.env.DRY_RUN === "true") {
      console.log(`Would start ${file} on main (${sha})`);
      continue;
    }
    run("gh", ["workflow", "run", file, "--repo", REPOSITORY, "--ref", "main"]);
    console.log(`Started ${file} on main (${sha})`);
  }
  return 0;
}

if (process.argv[1] && import.meta.url === new URL(`file://${process.argv[1]}`).href) {
  const command = { release, start }[process.argv[2]];
  if (!command) {
    console.error("usage: required-checks.mjs release | start");
    process.exit(2);
  }
  try {
    process.exit(command());
  } catch (error) {
    console.error(`required-checks: ${(error.stderr || error.message).toString().trim()}`);
    process.exit(1);
  }
}
