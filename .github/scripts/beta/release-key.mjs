#!/usr/bin/env node
// Every job that names the updater key (secrets.TAURI_SIGNING_PRIVATE_KEY or
// its password) must name the environment `release`, the one that waits for
// the owner's approval and holds the key (docs/BETA.md, "The owner's
// approval"). Without the environment such a job would get nothing once the
// key is no longer a repository secret, and while it still is, it would sign
// without the owner's click. The Release and Beta workflows must each still
// have such a job, so a release is signed at all.
//
// Anywhere in any workflow, it also refuses the ways around a by-name check:
// the key named outside a job (a workflow-level `env:`), `secrets[...]`
// indexing, `toJSON(secrets)` and `secrets: inherit`. Expression contexts are
// case-insensitive, and so is this check.
//
//   node .github/scripts/beta/release-key.mjs            check .github/workflows
//
// Line-based on purpose (no YAML dependency): a job is a two-space-indented
// key under the top-level `jobs:`, and comments are ignored.
import { readFileSync, readdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const KEY = /\bsecrets\s*\.\s*tauri_signing_private_key(_password)?\b/i;
const ENVIRONMENT = /^ {4}environment:\s*(["']?)release\1\s*$/;
const BYPASSES = [
  [/\bsecrets\s*\[/i, "indexes secrets (secrets[...]), which a by-name check cannot follow"],
  [/\btojson\s*\(\s*secrets\b/i, "serializes every secret (toJSON(secrets))"],
  [/^\s*secrets:\s*inherit\s*$/i, "passes every secret to a called workflow (secrets: inherit)"],
];

/** A workflow's lines without comments, each with the job it belongs to (undefined outside `jobs:`). */
function lines(yaml) {
  const result = [];
  let inJobs = false;
  let job;
  for (const raw of yaml.split("\n")) {
    const line = raw.replace(/(^|\s)#.*$/, "").trimEnd();
    if (line === "") continue;
    if (/^\S/.test(line)) {
      inJobs = /^jobs:\s*$/.test(line);
      job = undefined;
      result.push([undefined, line]);
      continue;
    }
    const header = inJobs && line.match(/^ {2}([A-Za-z0-9_-]+):\s*$/);
    if (header) job = header[1];
    result.push([inJobs ? job : undefined, line]);
  }
  return result;
}

/** The jobs of a workflow's text, as [name, lines without comments]. */
export function jobs(yaml) {
  const byName = new Map();
  for (const [job, line] of lines(yaml)) {
    if (job === undefined) continue;
    if (!byName.has(job)) byName.set(job, []);
    if (!line.match(/^ {2}[A-Za-z0-9_-]+:\s*$/)) byName.get(job).push(line);
  }
  return [...byName];
}

/** Problems in one workflow: [name of the file, its text]; `mustSign` when it has to keep a signing job. */
export function check(file, yaml, mustSign) {
  const problems = [];
  for (const [job, line] of lines(yaml)) {
    for (const [pattern, why] of BYPASSES) {
      if (pattern.test(line)) problems.push(`${file}: ${job ? `job ${job} ` : ""}${why}: ${line.trim()}`);
    }
    if (job === undefined && KEY.test(line)) {
      problems.push(`${file}: names the updater key outside a job (a workflow-level env: reaches every job): ${line.trim()}`);
    }
  }
  let signing = 0;
  for (const [name, jobLines] of jobs(yaml)) {
    if (!jobLines.some((line) => KEY.test(line))) continue;
    signing++;
    if (!jobLines.some((line) => ENVIRONMENT.test(line))) {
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
  console.log("Every job that names the updater key waits in the environment release, and no workflow reaches the key another way.");
}
