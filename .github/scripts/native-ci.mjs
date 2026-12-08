// What a change can affect, for the native shell's checks
// (.github/workflows/native-proofs.yml) and for the app's (ci.yml), and the
// cache key of today's app's pictures (the look's baseline).
//
//   node .github/scripts/native-ci.mjs changes        writes to $GITHUB_OUTPUT
//   node .github/scripts/native-ci.mjs baseline-key <json file>...
//
// `changes` reads the event from the environment GitHub Actions sets
// (GITHUB_EVENT_NAME, GITHUB_EVENT_PATH, GITHUB_REPOSITORY) and lists the
// changed files with `gh api` (GH_TOKEN). The native pages are NATIVE_PAGES,
// one page name per line (the workflow's list). Anything it cannot work out
// (no file list, too many files, an unknown event) runs everything.
//
// The rules (native/README.md, "How the native checks run"):
// - app jobs (ci.yml) run unless every changed file is native-only: under
//   native/, or this workflow and its docs. The Rust audit runs on any change
//   to a lock file it reads, native/Cargo.lock included.
// - a page's proof and look run when that page's own files change; anything
//   else under native/ (kit, frame, host, shell, src outside a page's folder,
//   Cargo files, shared scripts) and the workflow run every native check.
//   Markdown under native/ changes no check.
// - on main and on a manual run, everything runs.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { appendFileSync, readFileSync } from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

// The files that steer the native checks themselves: a change here runs all
// of them, and the app's too (ci.yml's `changes` job runs this script).
const WORKFLOW_FILES = [".github/workflows/native-proofs.yml", ".github/scripts/native-ci.mjs", ".github/scripts/native-ci.test.mjs"];

// Native-only besides native/ itself: the native workflow and the native
// documents, which nothing outside native/ reads.
const NATIVE_ONLY_EXTRA = [/^\.github\/workflows\/native-proofs\.yml$/, /^docs\/NATIVE-[^/]*\.md$/, /^docs\/PARITY\.md$/];

// The lock files the Rust audit reads.
const AUDITED_LOCKS = ["Cargo.lock", "cli/Cargo.lock", "native/Cargo.lock"];

/** The files that belong to one page, by the layout every page follows. */
export function pagePatterns(page) {
  const p = page.replace(/[.+^${}()|[\]\\?*]/g, "\\$&");
  return [
    new RegExp(`^native/ui/pages/${p}(\\.slint|/)`),
    new RegExp(`^native/src/pages/${p}(\\.rs|/)`),
    new RegExp(`^native/src/bin/scribe-${p}-[^/]+\\.rs$`),
    new RegExp(`^native/tests/${p}(\\.rs|_[^/]+\\.rs|-[^/]+/)`),
    new RegExp(`^native/scripts/${p}\\.ps1$`),
    new RegExp(`^native/gallery/web/${p}-[^/]+\\.m?js$`),
  ];
}

// Files whose change means the frame look draws every theme on a pull
// request (otherwise Midnight and Daylight).
const ALL_THEMES = [/^native\/ui\/kit\//, /^native\/ui\/frame\//, /theme/i, /^native\/scripts\/frame\.ps1$/, /^native\/gallery\/web\/frame-capture\.mjs$/];

/**
 * What runs, from the changed files.
 * @param {string[] | null} files  null when the list is not known
 * @param {{ full?: boolean, pages: string[] }} options  full: main or a manual run
 */
export function classify(files, { full = false, pages }) {
  const everything = {
    app: true,
    rustAudit: true,
    shared: true,
    pages: [...pages],
    allThemes: true,
    full: true,
  };
  if (full || !files || files.length === 0) return everything;

  const nativeOnly = files.every((f) => f.startsWith("native/") || NATIVE_ONLY_EXTRA.some((re) => re.test(f)));
  const steering = files.some((f) => WORKFLOW_FILES.includes(f));
  const app = !nativeOnly;
  const rustAudit = app || files.some((f) => AUDITED_LOCKS.includes(f));

  const patterns = Object.fromEntries(pages.map((p) => [p, pagePatterns(p)]));
  const touched = new Set();
  let shared = steering;
  for (const f of files) {
    if (!f.startsWith("native/")) continue;
    if (f.endsWith(".md")) continue;
    const owner = pages.find((p) => patterns[p].some((re) => re.test(f)));
    if (owner) touched.add(owner);
    else shared = true;
  }
  return {
    app,
    rustAudit,
    shared,
    pages: shared ? [...pages] : pages.filter((p) => touched.has(p)),
    allThemes: steering || files.some((f) => f.startsWith("native/") && ALL_THEMES.some((re) => re.test(f))),
    full: false,
  };
}

/** On main, a change to any of these runs every native check. */
export function touchesNative(file) {
  return file.startsWith("native/") || file.startsWith("crates/") || WORKFLOW_FILES.includes(file);
}

function gh(args) {
  return execFileSync("gh", args, { encoding: "utf8", maxBuffer: 64 * 1024 * 1024 });
}

/** The changed files of this event, or null when they cannot be listed. */
function changedFiles(event, payload, repo) {
  try {
    if (event === "pull_request") {
      const n = payload.pull_request.number;
      const out = gh(["api", "--paginate", `repos/${repo}/pulls/${n}/files?per_page=100`, "--jq", ".[] | .filename, (.previous_filename // empty)"]);
      const files = out.split("\n").filter(Boolean);
      // The API lists at most 3000 files.
      if (files.length >= 3000) return null;
      return files;
    }
    if (event === "push") {
      if (!payload.before || /^0+$/.test(payload.before)) return null;
      const out = gh(["api", `repos/${repo}/compare/${payload.before}...${payload.after}`, "--jq", ".files[] | .filename, (.previous_filename // empty)"]);
      const files = out.split("\n").filter(Boolean);
      // The compare API lists at most 300 files.
      if (files.length >= 300) return null;
      return files;
    }
  } catch (error) {
    console.log(`::warning::Could not list the changed files (${error.message.split("\n")[0]}); running everything`);
  }
  return null;
}

function output(values) {
  const lines = Object.entries(values).map(([k, v]) => `${k}=${typeof v === "string" ? v : JSON.stringify(v)}`);
  for (const line of lines) console.log(line);
  if (process.env.GITHUB_OUTPUT) appendFileSync(process.env.GITHUB_OUTPUT, lines.join("\n") + "\n");
}

function changes() {
  const event = process.env.GITHUB_EVENT_NAME;
  const payload = JSON.parse(readFileSync(process.env.GITHUB_EVENT_PATH, "utf8"));
  const repo = process.env.GITHUB_REPOSITORY;
  const pages = (process.env.NATIVE_PAGES ?? "").split("\n").map((l) => l.trim()).filter((l) => l && !l.startsWith("#"));
  const files = event === "pull_request" || event === "push" ? changedFiles(event, payload, repo) : null;
  if (files) console.log(`${files.length} changed files:\n  ${files.slice(0, 200).join("\n  ")}`);
  let result;
  if (event === "pull_request" && payload.pull_request?.draft) {
    // A draft runs the quick checks only (the shell's jobs, which always
    // run); the proofs run once it is marked ready for review.
    console.log("A draft pull request: the proofs wait until it is marked ready for review");
    result = { ...classify(files, { pages }), shared: false, pages: [], allThemes: false };
  } else if (event === "pull_request") result = classify(files, { pages });
  else if (event === "push" && files && !files.some(touchesNative)) {
    // A push to main that changes nothing the native checks build from:
    // the native shell's own jobs and the app's run, the proofs do not
    // (as before), and the look's baseline is refreshed for the next pull
    // request.
    result = { ...classify(null, { full: true, pages }), shared: false, pages: [], full: false };
  } else result = classify(null, { full: true, pages });
  output({
    app: String(result.app),
    rust_audit: String(result.rustAudit),
    shared: String(result.shared),
    pages: result.pages,
    all_pages: pages,
    all_themes: String(result.allThemes),
    full: String(result.full),
  });
}

/** Files under these roots, with their blob ids, are what today's app's pictures are made of. */
const BASELINE_ROOTS = ["app", "crates", "Cargo.lock", "Cargo.toml", "native/gallery/web", "native/gallery/fonts", "native/scripts/today-baseline.ps1"];
// Scripts in native/gallery/web that only read pictures, never take them.
const NOT_CAPTURE = /^native\/gallery\/web\/(?:[^/]+-compare\.mjs|compare\.mjs|measure\.mjs|pairs\.mjs|proofs-page\.mjs|proofs-notes\.mjs|notes\.mjs|explore\.mjs|history-boxes\.mjs)$/;

function baselineKey(jsonFiles) {
  const listing = execFileSync("git", ["ls-files", "-s", "--", ...BASELINE_ROOTS], { encoding: "utf8", maxBuffer: 64 * 1024 * 1024 });
  const lines = listing.split("\n").filter((l) => l && !NOT_CAPTURE.test(l.split("\t")[1]));
  const h = createHash("sha256");
  h.update(lines.join("\n"));
  for (const file of [...jsonFiles].sort()) h.update(`\n${path.basename(file)}\n`).update(readFileSync(file));
  for (const name of ["ImageOS", "ImageVersion", "PLAYWRIGHT_VERSION"]) h.update(`\n${name}=${process.env[name] ?? ""}`);
  h.update(`\nnode=${process.version}`);
  const key = `today-baseline-${process.env.ImageOS ?? "local"}-${process.env.ImageVersion ?? "0"}-${h.digest("hex").slice(0, 24)}`;
  output({ key });
}

/**
 * What is wrong with a run, from its jobs' results (`toJSON(needs)`): a job
 * that failed or was cancelled, and on a full run on main a job that did not
 * run at all.
 */
export function problems(needs, { full }) {
  const bad = [];
  for (const [job, { result }] of Object.entries(needs)) {
    if (result === "failure" || result === "cancelled") bad.push(`${job} ${result}`);
    else if (full && result === "skipped") bad.push(`${job} did not run on a full run`);
  }
  return bad;
}

function result() {
  const needs = JSON.parse(process.env.NEEDS ?? "{}");
  for (const [job, { result: r }] of Object.entries(needs)) console.log(`${r.padEnd(9)} ${job}`);
  const bad = problems(needs, { full: process.env.FULL === "true" });
  if (bad.length) {
    console.log(`::error::Native checks: ${bad.join("; ")}`);
    process.exit(1);
  }
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
  const [command, ...rest] = process.argv.slice(2);
  if (command === "changes") changes();
  else if (command === "baseline-key") baselineKey(rest);
  else if (command === "result") result();
  else {
    console.error("usage: node native-ci.mjs changes | baseline-key <json file>... | result");
    process.exit(2);
  }
}
