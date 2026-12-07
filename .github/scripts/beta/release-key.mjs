#!/usr/bin/env node
// Every job that names the updater key (secrets.TAURI_SIGNING_PRIVATE_KEY or
// its password) must name the environment `release`, the one that waits for
// the owner's approval and holds the key (docs/BETA.md, "The owner's
// approval"). Without the environment such a job would get nothing once the
// key is no longer a repository secret, and while it still is, it would sign
// without the owner's click. The Release and Beta workflows must each still
// have such a job, so a release is signed at all.
//
//   node .github/scripts/beta/release-key.mjs            check .github/workflows
//
// Line-based on purpose (no YAML dependency): a job is a two-space-indented
// key under the top-level `jobs:`, and comments are ignored.
import { readFileSync, readdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const KEY = /\bsecrets\.TAURI_SIGNING_PRIVATE_KEY(_PASSWORD)?\b/;
const ENVIRONMENT = /^ {4}environment:\s*(["']?)release\1\s*$/;

/** The jobs of a workflow's text, as [name, lines without comments]. */
export function jobs(yaml) {
  const result = [];
  let inJobs = false;
  let current;
  for (const raw of yaml.split("\n")) {
    const line = raw.replace(/(^|\s)#.*$/, "").trimEnd();
    if (line === "") continue;
    if (/^\S/.test(line)) {
      inJobs = /^jobs:\s*$/.test(line);
      current = undefined;
      continue;
    }
    if (!inJobs) continue;
    const header = line.match(/^ {2}([A-Za-z0-9_-]+):\s*$/);
    if (header) {
      current = [header[1], []];
      result.push(current);
    } else if (current) {
      current[1].push(line);
    }
  }
  return result;
}

/** Problems in one workflow: [name of the file, its text]; `mustSign` when it has to keep a signing job. */
export function check(file, yaml, mustSign) {
  const problems = [];
  let signing = 0;
  for (const [name, lines] of jobs(yaml)) {
    if (!lines.some((line) => KEY.test(line))) continue;
    signing++;
    if (!lines.some((line) => ENVIRONMENT.test(line))) {
      problems.push(`${file}: job ${name} names the updater key but not "environment: release", so it would sign without the owner's approval`);
    }
  }
  if (mustSign && signing === 0) problems.push(`${file}: no job signs with the updater key in the environment release`);
  return problems;
}

const root = join(dirname(fileURLToPath(import.meta.url)), "..", "..", "..");

/** Problems in the repository's workflows. */
export function checkRepository() {
  const dir = join(root, ".github", "workflows");
  return readdirSync(dir)
    .filter((name) => /\.ya?ml$/.test(name))
    .flatMap((name) => check(`.github/workflows/${name}`, readFileSync(join(dir, name), "utf8"), name === "release.yml" || name === "beta.yml"));
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const problems = checkRepository();
  for (const problem of problems) console.error(`::error::${problem}`);
  if (problems.length) process.exit(1);
  console.log("Every job that names the updater key waits in the environment release.");
}
