// What a change can affect, for the native shell's checks
// (.github/workflows/native-proofs.yml) and for the app's (ci.yml), and
// whether everything that ran passed.
//
//   node .github/scripts/native-ci.mjs changes   writes to $GITHUB_OUTPUT
//   node .github/scripts/native-ci.mjs result    reads $NEEDS and $FULL
//   node .github/scripts/native-ci.mjs extra <reader|contrast> <report.json>
//                                                writes to $GITHUB_OUTPUT
//
// `changes` reads the event from the environment GitHub Actions sets
// (GITHUB_EVENT_NAME, GITHUB_EVENT_PATH, GITHUB_REPOSITORY) and lists the
// changed files with `gh api` (GH_TOKEN). The native pages are NATIVE_PAGES,
// one page name per line (the workflow's list). Anything it cannot work out
// (no file list, too many files, an unknown event) runs everything.
//
// The rules (native/README.md, "How the native checks run"):
// - a pull request of documents only (`docsOnly`: a fixed list of documents
//   no code compiles in or reads) runs neither the app's jobs nor any native
//   one (`native` false). In every other case the native shell's own jobs
//   run (`native` true: the shell, the release build and the kit).
// - app jobs (ci.yml) run unless every changed file is native-only: under
//   native/, or this workflow and its docs. The Rust audit runs on any change
//   to a lock file it reads, native/Cargo.lock included. The app's own
//   `tauri build` runs when its dependencies or Tauri config change
//   (`appDependencies`), on a push to main too; a manual run builds it.
// - a page's proof runs when that page's own files change. A page's own
//   files may come with REGISTRATION_FILES (where a page is wired in)
//   and with new names under the workflow's NATIVE_PAGES and nothing else
//   changed in it: that still runs only those pages, not the window, frame
//   and dictation proofs. Registration files without a page's own
//   files beside them, anything else under native/ (kit, frame, src outside
//   a page's folder and the list, Cargo files, shared scripts) and any other
//   change to the workflow run every native check. Markdown under native/
//   changes no check. A change to NATIVE_READS (the end-to-end runner and
//   its fixtures, outside native/) runs every native check too.
// - the shared checks (`shared`: the window, frame, memory over round trips,
//   dictation and native end-to-end jobs) run only when everything
//   runs, never for one page's files: native/scripts/round_trips.ps1 and
//   native/src/heap.rs are not a page's, so a change to them runs everything.
// - Stage 6 runs on every pull request with a native page in `pages`: for
//   those pages alone (stage6.ps1 -Pages) when nothing shared changed, for
//   every page when it did.
// - on main and on a manual run, everything runs.
// - the nightly run (`schedule`) and a manual run also do the two long
//   repeats the others leave out (`nightly`): the memory job's pass with a UI
//   Automation walk each trip (round_trips.ps1 -Reader) and High Contrast on
//   every page (stage6.ps1 -ContrastEveryPage). Each of those jobs reads its
//   own report afterwards (`extra`) and hands on whether its repeat ran, and
//   `result` fails such a run when either did not. It goes by the event, not
//   by the `nightly` output, so a flag lost on the way is caught too.
import { execFileSync } from "node:child_process";
import { appendFileSync, readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

// The files that steer the native checks themselves: a change here runs all
// of them, and the app's too (ci.yml's `changes` job runs this script).
const WORKFLOW = ".github/workflows/native-proofs.yml";
const WORKFLOW_FILES = [WORKFLOW, ".github/scripts/native-ci.mjs", ".github/scripts/native-ci.test.mjs"];

// Where a page is wired into the shell: a pull request that adds or changes
// a page adds a few lines to these. With a
// page's own files beside them they run that page's checks only (main runs
// everything after the merge); on their own they run everything. The kit,
// the frame and the Cargo files are not here: a change to them can alter
// every page, the frame and the pill.
export const REGISTRATION_FILES = [
  "native/ui/pages/host.slint", // the page in the main window's page host
  "native/ui/shell.slint", // the page's types exported to Rust
  "native/src/pages.rs", // the page's module and its PageKind
  "native/src/window.rs", // the page's controller, built when it opens
  "native/gallery/web/icons.mjs", // the icons the page needs, for whoever regenerates them
];

// Native-only besides native/ itself: the native workflow and the native
// documents, which nothing outside native/ reads.
const NATIVE_ONLY_EXTRA = [/^\.github\/workflows\/native-proofs\.yml$/, /^docs\/NATIVE-[^/]*\.md$/, /^docs\/PARITY\.md$/];

// The documents no code, test or script reads. A list of what is safe, so a
// new document outside docs/ runs everything until it is added here. Before
// adding one, search for its name in include_str!, build scripts, `?raw`
// imports and scripts. CHANGELOG.md is not here: the app and the native
// About and update pages compile it in.
const DOCUMENTS = [/^(README|FAQ|AGENTS|RELEASING|SECURITY)\.md$/, /^native\/README\.md$/, /^docs\/(.+\/)?[^/]+\.md$/];
// The one under docs/ that is read: a scribe-core test compiles it in
// (crates/scribe-core/src/mic_check.rs).
const READ_DOCUMENTS = ["docs/MICROPHONE-OFF.md"];

/** Whether a change is to those documents alone: never when the files are not known. */
export function docsOnly(files) {
  return !!files && files.length > 0 && files.every((f) => DOCUMENTS.some((re) => re.test(f)) && !READ_DOCUMENTS.includes(f));
}

// Files outside native/ that native checks read: the end-to-end runner and
// its fixtures (the `e2e-native` job). A change to them runs every native
// check, and the app's too (they are not native-only).
export const NATIVE_READS = [/^app\/e2e\/windows\//, /^app\/src-tauri\/tests\/fixtures\//];

// The lock files the Rust audit reads.
const AUDITED_LOCKS = ["Cargo.lock", "cli/Cargo.lock", "native/Cargo.lock", "native/web-demo/Cargo.lock"];

// What decides whether `tauri build` still works, beyond the code the tests
// compile: the app's packages and crates, its Tauri config, and the job
// itself. Not the CLI's, the MCP server's, the native shell's or the release
// tooling's packages.
const APP_DEPENDENCIES = [
  /^Cargo\.(toml|lock)$/,
  /^crates\/[^/]+\/Cargo\.toml$/,
  /^app\/package(-lock)?\.json$/,
  /^app\/src-tauri\/(Cargo\.toml|tauri[^/]*\.conf\.json)$/,
  /^\.github\/workflows\/ci\.yml$/,
];

/** Whether the app's `tauri build` must run: always when the files are not known. */
export function appDependencies(files) {
  return !files || files.length === 0 || files.some((f) => APP_DEPENDENCIES.some((re) => re.test(f)));
}

/** The files that belong to one page, by the layout every page follows. */
export function pagePatterns(page) {
  const p = page.replace(/[.+^${}()|[\]\\?*]/g, "\\$&");
  return [
    new RegExp(`^native/ui/pages/${p}(\\.slint|/)`),
    new RegExp(`^native/src/pages/${p}(\\.rs|/)`),
    new RegExp(`^native/src/bin/scribe-${p}-[^/]+\\.rs$`),
    new RegExp(`^native/tests/${p}(\\.rs|_[^/]+\\.rs|-[^/]+/)`),
    new RegExp(`^native/scripts/${p}\\.ps1$`),
  ];
}

/**
 * How the workflow changed, when the only change is to its NATIVE_PAGES
 * list: the names added and removed. null when anything else in it changed
 * (or either text has no list). The rest of the file must be the same line
 * for line; inside the list only the names count.
 * @param {string} before  the workflow at the pull request's merge base
 * @param {string} after   the workflow at its head
 */
export function pageListChange(before, after) {
  const parse = (text) => {
    const lines = text.replace(/\r\n/g, "\n").split("\n");
    const start = lines.findIndex((l) => /^\s*NATIVE_PAGES:\s*\|\s*$/.test(l));
    if (start < 0) return null;
    const indent = lines[start].search(/\S/);
    let end = start + 1;
    while (end < lines.length && (lines[end].trim() === "" || lines[end].search(/\S/) > indent)) end++;
    const list = lines.slice(start + 1, end).map((l) => l.trim()).filter((l) => l && !l.startsWith("#"));
    return { list, rest: [...lines.slice(0, start + 1), ...lines.slice(end)].join("\n") };
  };
  const a = parse(before);
  const b = parse(after);
  if (!a || !b || a.rest !== b.rest) return null;
  return { added: b.list.filter((p) => !a.list.includes(p)), removed: a.list.filter((p) => !b.list.includes(p)) };
}

/**
 * What runs, from the changed files.
 * @param {string[] | null} files  null when the list is not known
 * @param {{ full?: boolean, pages: string[], pageList?: { added: string[], removed: string[] } | null }} options
 *   full: main or a manual run; pageList: pageListChange of the workflow,
 *   when it is among the files
 */
export function classify(files, { full = false, pages, pageList = null }) {
  const everything = {
    app: true,
    native: true,
    rustAudit: true,
    shared: true,
    sharedBy: [],
    pages: [...pages],
    full: true,
  };
  if (full || !files || files.length === 0) return everything;
  if (docsOnly(files)) return { app: false, native: false, rustAudit: false, shared: false, sharedBy: [], pages: [], full: false };

  const nativeOnly = files.every((f) => f.startsWith("native/") || NATIVE_ONLY_EXTRA.some((re) => re.test(f)));
  // The workflow steers like the script, unless all it gained is names in
  // NATIVE_PAGES: those pages then run as if their files had changed. A
  // removed name runs everything (rare, and nothing else would check it).
  const listOnly = !!pageList && pageList.removed.length === 0;
  // The files that make everything run, for the log.
  const sharedBy = files.filter((f) => WORKFLOW_FILES.includes(f) && !(f === WORKFLOW && listOnly));
  const app = !nativeOnly;
  const rustAudit = app || files.some((f) => AUDITED_LOCKS.includes(f));

  const patterns = Object.fromEntries(pages.map((p) => [p, pagePatterns(p)]));
  const touched = new Set(listOnly && files.includes(WORKFLOW) ? pageList.added.filter((p) => pages.includes(p)) : []);
  const registration = [];
  for (const f of files) {
    if (NATIVE_READS.some((re) => re.test(f))) {
      sharedBy.push(f);
      continue;
    }
    if (!f.startsWith("native/")) continue;
    if (f.endsWith(".md")) continue;
    const owner = pages.find((p) => patterns[p].some((re) => re.test(f)));
    if (owner) touched.add(owner);
    else if (REGISTRATION_FILES.includes(f)) registration.push(f);
    else sharedBy.push(f);
  }
  // Registration files with no page beside them are a change to the shared
  // wiring itself.
  if (touched.size === 0) sharedBy.push(...registration);
  const shared = sharedBy.length > 0;
  return {
    app,
    native: true,
    rustAudit,
    shared,
    sharedBy,
    pages: shared ? [...pages] : pages.filter((p) => touched.has(p)),
    full: false,
  };
}

/** Whether this event's run does the long repeats too: the nightly run, and a manual one. */
export function isNightly(event) {
  return event === "schedule" || event === "workflow_dispatch";
}

/**
 * What an event's run does, from its changed files (null: not known, or not
 * looked up, as for the nightly run and a manual one). `say` is why, for the
 * log.
 * @param {string} event  GITHUB_EVENT_NAME
 * @param {{ files: string[] | null, pages: string[], pageList?: { added: string[], removed: string[] } | null, draft?: boolean }} options
 */
export function decide(event, { files, pages, pageList = null, draft = false }) {
  if (event === "pull_request") {
    const result = classify(files, { pages, pageList });
    if (!result.native) return { ...result, say: "Only documents no code reads: neither the app's jobs nor the native ones run" };
    // A draft runs the quick checks only (the shell's own jobs); the proofs
    // run once it is marked ready for review.
    if (draft) return { ...result, shared: false, pages: [], say: "A draft pull request: the proofs wait until it is marked ready for review" };
    if (result.full) return { ...result, say: "Every native check runs: the changed files are not known" };
    if (result.shared) return { ...result, say: `Every native check runs, for:\n  ${result.sharedBy.join("\n  ")}` };
    return { ...result, say: result.pages.length ? `Only these pages' checks run: ${result.pages.join(", ")}` : "No page's checks run" };
  }
  const everything = classify(null, { full: true, pages });
  // A push to main that changes nothing the native checks build from: the
  // native shell's own jobs and the app's run, the proofs do not.
  if (event === "push" && files && !files.some(touchesNative)) {
    return { ...everything, shared: false, pages: [], full: false, say: "Nothing native changed: the proofs do not run" };
  }
  return { ...everything, say: `Every native check runs${isNightly(event) ? ", with the nightly repeats" : ""} (${event})` };
}

/** On main, a change to any of these runs every native check. */
export function touchesNative(file) {
  return file.startsWith("native/") || file.startsWith("crates/") || WORKFLOW_FILES.includes(file) || NATIVE_READS.some((re) => re.test(file));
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

/**
 * How a pull request changed the workflow's NATIVE_PAGES (pageListChange),
 * from the workflow at its merge base and at its head; null when anything
 * else changed or it cannot be read.
 */
function workflowPageList(payload, repo) {
  try {
    const { base, head } = payload.pull_request;
    const mergeBase = gh(["api", `repos/${repo}/compare/${base.sha}...${head.sha}`, "--jq", ".merge_base_commit.sha"]).trim();
    const read = (ref) => gh(["api", "-H", "Accept: application/vnd.github.raw", `repos/${repo}/contents/${WORKFLOW}?ref=${ref}`]);
    const change = pageListChange(read(mergeBase), read(head.sha));
    console.log(change ? `The workflow changed only its page list: added ${JSON.stringify(change.added)}, removed ${JSON.stringify(change.removed)}` : "The workflow changed beyond its page list");
    return change;
  } catch (error) {
    console.log(`::warning::Could not compare the workflow (${error.message.split("\n")[0]}); treating it as changed`);
    return null;
  }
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
  const pages = listedPages();
  const files = event === "pull_request" || event === "push" ? changedFiles(event, payload, repo) : null;
  if (files) console.log(`${files.length} changed files:\n  ${files.slice(0, 200).join("\n  ")}`);
  const pageList = event === "pull_request" && files?.includes(WORKFLOW) ? workflowPageList(payload, repo) : null;
  const result = decide(event, { files, pages, pageList, draft: Boolean(payload.pull_request?.draft) });
  console.log(result.say);
  output({
    app: String(result.app),
    native: String(result.native),
    rust_audit: String(result.rustAudit),
    app_dependencies: String(appDependencies(files)),
    shared: String(result.shared),
    pages: result.pages,
    all_pages: pages,
    full: String(result.full),
    nightly: String(isNightly(event)),
  });
}

/** The jobs that do a long repeat on a nightly run: the output saying it ran, and what it is. */
export const NIGHTLY_EXTRAS = {
  memory: { output: "reader", what: "the memory pass with a screen reader's walk" },
  stage6: { output: "contrast", what: "High Contrast on every page" },
};

/**
 * Whether a proof's report.json shows its long repeat ran, and what is
 * missing when it does not. Whether it passed is the job's own to say.
 * @param {string} extra  reader (round_trips.ps1) or contrast (stage6.ps1)
 * @param {{ checks?: { id: string, result: string }[] }} report
 * @param {string[]} pages  NATIVE_PAGES: every one must have been drawn in High Contrast
 */
export function extraMissing(extra, report, pages) {
  const ran = new Set((report.checks ?? []).filter((c) => !["not-run", "nightly"].includes(c.result)).map((c) => c.id));
  if (extra === "reader") return ran.has("round-trips-reader") ? null : "the report has no round-trips-reader check";
  if (extra !== "contrast") throw new Error(`unknown repeat ${extra}`);
  if (!pages.length) return "no page is listed in NATIVE_PAGES";
  const drawn = [...ran].filter((id) => /^drawn-.+-hc$/.test(id)).length;
  return drawn >= pages.length ? null : `High Contrast was drawn on ${drawn} of ${pages.length} pages`;
}

/**
 * What is wrong with a run, from its jobs' results (`toJSON(needs)`): a job
 * that failed or was cancelled, and on a full run on main a job that did not
 * run at all. On a nightly run also a long repeat that nothing shows ran.
 */
export function problems(needs, { full, nightly = false }) {
  const bad = [];
  for (const [job, { result }] of Object.entries(needs)) {
    if (result === "failure" || result === "cancelled") bad.push(`${job} ${result}`);
    else if (full && result === "skipped") bad.push(`${job} did not run on a full run`);
  }
  for (const [job, { output, what }] of Object.entries(nightly ? NIGHTLY_EXTRAS : {})) {
    if (needs[job]?.outputs?.[output] !== "true") bad.push(`${job}: nothing shows that ${what} ran`);
  }
  return bad;
}

const listedPages = () => (process.env.NATIVE_PAGES ?? "").split("\n").map((l) => l.trim()).filter((l) => l && !l.startsWith("#"));

/** Says whether a job's long repeat ran; `result` decides whether it had to. */
function extra(name, file) {
  let missing;
  try {
    missing = extraMissing(name, JSON.parse(readFileSync(file, "utf8")), listedPages());
  } catch (error) {
    missing = error.message;
  }
  console.log(missing ? `The ${name} repeat did not run: ${missing}` : `The ${name} repeat ran`);
  output({ [name]: String(!missing) });
}

function result() {
  const needs = JSON.parse(process.env.NEEDS ?? "{}");
  for (const [job, { result: r }] of Object.entries(needs)) console.log(`${r.padEnd(9)} ${job}`);
  const bad = problems(needs, { full: process.env.FULL === "true", nightly: isNightly(process.env.GITHUB_EVENT_NAME) });
  if (bad.length) {
    console.log(`::error::Native checks: ${bad.join("; ")}`);
    process.exit(1);
  }
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
  const command = process.argv[2];
  if (command === "changes") changes();
  else if (command === "result") result();
  else if (command === "extra") extra(process.argv[3], process.argv[4]);
  else {
    console.error("usage: node native-ci.mjs changes | result | extra <reader|contrast> <report.json>");
    process.exit(2);
  }
}
