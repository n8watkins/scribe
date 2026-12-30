// What a change can affect, for the native shell's checks
// (.github/workflows/native-proofs.yml) and for the app's (ci.yml), and
// whether everything that had to run ran and passed.
//
//   node .github/scripts/native-ci.mjs changes   writes to $GITHUB_OUTPUT
//   node .github/scripts/native-ci.mjs result    reads $NEEDS
//   node .github/scripts/native-ci.mjs draft     writes to $GITHUB_OUTPUT
//   node .github/scripts/native-ci.mjs extra <reader|contrast> <report.json>
//                                                writes to $GITHUB_OUTPUT
//
// All but `extra` read the event from the environment GitHub Actions sets
// (GITHUB_EVENT_NAME, GITHUB_EVENT_PATH, GITHUB_REPOSITORY) and ask GitHub
// with `gh api` (GH_TOKEN). The native pages are NATIVE_PAGES, one page name
// per line (the workflow's list). What `changes` cannot find out never
// leaves a proof out: a pull request whose files are not known (no list, one
// too long, or one shorter than GitHub's own count) and a push from no known
// pull request have every proof a pull request can have, and an unknown event
// has the nightly run's.
//
// The rules (native/README.md, "How the native checks run"). `changes` lists
// the jobs of a run (`jobs`), each job looks for its own name in that list,
// and `result` fails the run when a job on it did not run and pass.
//
// By the event:
// - a pull request of documents only (`docsOnly`: a fixed list of documents
//   no code compiles in or reads) runs neither the app's jobs nor any native
//   one. In every other case the shell's job and the kit's run.
// - a draft pull request runs those two only. Whether it is a draft is asked
//   of GitHub, not read from the event alone (`isDraft`), and `result` asks
//   again at the end (`leftOutAsDraft`). Its result has a name of its own
//   (the workflow's `result` job), so a "Native checks" that passed never
//   left the proofs out as a draft's.
// - a pull request that is ready for review adds the release build, and the
//   proofs its files can affect (below).
// - a push to main proves nothing again that the pull request it came from
//   proved (`mergedPull`): the shell's job and the kit's run, which save the
//   caches every pull request starts from, and `result` reads the pull
//   request's own "Native checks", and waits for it when the merge came first
//   (`pullProblems`). With no such pull request nobody proved the commit, so
//   it has every proof a pull request can have, unless its files are known
//   and none is native code or read by a proof (`touchesNative`). So "Native
//   checks" on main says that the commit's proofs passed, on the pull request
//   or here.
// - the nightly run (`schedule`) and a manual run do everything, with the
//   optimization a release has. Only they run the memory proof, and the two
//   long repeats (`nightly`): its pass with a UI Automation walk each trip
//   (round_trips.ps1 -Reader) and High Contrast on every page (stage6.ps1
//   -ContrastEveryPage). Each of those jobs reads its own report afterwards
//   (`extra`) and hands on whether its repeat ran, and `result` fails such a
//   run when either did not. It goes by the event, not by the `nightly`
//   output, so a flag lost on the way is caught too.
// - a manual run with the `quick` input does what a ready pull request with
//   a shared change does.
// - every run but the nightly and the full manual one builds without
//   link-time optimization (`quick`), which takes most of a release build.
//
// By the files, on a pull request:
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
//   change to the workflow run every proof. Markdown under native/ and the
//   web demo (WEB_DEMO) run none. A change to NATIVE_READS (the end-to-end
//   runner and its fixtures, outside native/) runs every proof too.
// - the shared proofs (`shared`: the window, frame, dictation and native
//   end-to-end jobs) run only when everything runs, never for one page's
//   files. The two of them on the real speech engine (dictation, end to end)
//   also run on any change to crates/, Markdown aside.
// - Stage 6 runs on every pull request with a native page in `pages`: for
//   those pages alone (stage6.ps1 -Pages) when nothing shared changed, for
//   every page when it did.
// - several pages share a machine (`pageGroups`).
import { execFileSync } from "node:child_process";
import { appendFileSync, readdirSync, readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

// The files that steer the native checks themselves: a change here runs all
// of them, and the app's too (ci.yml's `changes` job runs this script).
const WORKFLOW = ".github/workflows/native-proofs.yml";
const WORKFLOW_FILES = [WORKFLOW, ".github/scripts/native-ci.mjs", ".github/scripts/native-ci.test.mjs"];

// The workflow's jobs, by what makes them run (`decide`). A new job belongs
// in one of these lists, or no run has it (native-ci.test.mjs checks that
// each job of the workflow is here and goes by its own name).
/** On every run that checks anything. On main they save the `native` caches, Windows' and Linux'. */
const SHELL_JOBS = ["shell", "gallery"];
/** The two that dictate with the real speech engine. */
const ENGINE_JOBS = ["dictation", "e2e-native"];
/** What a ready pull request runs when anything shared changed, and main when no pull request proved the commit. */
const PROOF_JOBS = [...SHELL_JOBS, "build", "window", "frame", "page", "stage6", ...ENGINE_JOBS];
/** All of them: the memory proof measures the exe a release ships, which only a full build gives. */
export const JOBS = [...PROOF_JOBS, "memory"];

/** The name of the workflow's `result` job in a round that proves a commit for main: what main reads on the pull request. */
export const RESULT = "Native checks";

// Where a page is wired into the shell: a pull request that adds or changes
// a page adds a few lines to these. With a page's own files beside them they
// run that page's checks only (the nightly run does the rest); on their own
// they run everything. The kit, the frame and the Cargo files are not here: a
// change to them can alter every page, the frame and the pill.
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
// The Android app and the cloud connector count as documents: they share no
// code with the PC app, and each has a workflow of its own.
const DOCUMENTS = [/^(README|FAQ|AGENTS|RELEASING|SECURITY)\.md$/, /^native\/README\.md$/, /^docs\/(.+\/)?[^/]+\.md$/, /^android\//, /^\.github\/workflows\/android\.yml$/, /^connector\//, /^\.github\/workflows\/connector\.yml$/];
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

// The pages built for a browser: a workspace and lock file of its own, which
// compiles the shell's sources and never the other way round, so no proof can
// feel a change in it. web-demo.yml builds and tests it.
const WEB_DEMO = "native/web-demo/";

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
 * What the changed files can affect.
 * @param {string[] | null} files  null when the list is not known: everything
 * @param {{ pages: string[], pageList?: { added: string[], removed: string[] } | null }} options
 *   pageList: pageListChange of the workflow, when it is among the files
 */
export function classify(files, { pages, pageList = null }) {
  if (!files || files.length === 0) return { app: true, native: true, rustAudit: true, shared: true, sharedBy: [], pages: [...pages] };
  if (docsOnly(files)) return { app: false, native: false, rustAudit: false, shared: false, sharedBy: [], pages: [] };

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
    if (f.endsWith(".md") || f.startsWith(WEB_DEMO)) continue;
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
  };
}

/**
 * Whether an event's run does everything, the long repeats too: the nightly
 * run, and a manual one that does not ask for a pull request's round (the
 * workflow's `quick` input).
 * @param {{ inputs?: { quick?: string | boolean } | null }} payload  the event
 */
export function isNightly(event, payload = {}) {
  return event === "schedule" || (event === "workflow_dispatch" && String(payload.inputs?.quick) !== "true");
}

/** What the speech engine is built from. */
const touchesEngine = (file) => file.startsWith("crates/") && !file.endsWith(".md");

/** What the native shell is built from or its proofs read: not the Markdown under native/ and crates/, nor the web demo. */
export function touchesNative(file) {
  if (file.startsWith("native/")) return !file.endsWith(".md") && !file.startsWith(WEB_DEMO);
  return touchesEngine(file) || WORKFLOW_FILES.includes(file) || NATIVE_READS.some((re) => re.test(file));
}

/**
 * What an event's run does, from its changed files (null: not known, or not
 * looked up, as for the nightly run and a manual one): its `jobs`, whether
 * they use the `quick` build, and whether the proofs are left out because
 * the pull request is a `draft`. `say` is why, for the log. On a push it goes
 * by `pull` first, the pull request the commit came from (`mergedPull`).
 * @param {string} event  GITHUB_EVENT_NAME
 * @param {{ files?: string[] | null, pages: string[], pageList?: { added: string[], removed: string[] } | null, draft?: boolean, inputs?: { quick?: string | boolean } | null, pull?: { number: number, head: string } | null }} options
 */
export function decide(event, { files = null, pages, pageList = null, draft = false, inputs = null, pull = null }) {
  if (event === "pull_request") {
    const run = { ...classify(files, { pages, pageList }), quick: true, draft: false };
    if (!run.native) return { ...run, jobs: [], say: "Only documents no code reads: neither the app's jobs nor the native ones run" };
    if (draft) return { ...run, shared: false, pages: [], jobs: SHELL_JOBS, draft: true, say: "A draft pull request: the release build and the proofs wait until it is marked ready for review" };
    if (run.shared) {
      const why = run.sharedBy.length ? `, for:\n  ${run.sharedBy.join("\n  ")}` : ": the changed files are not known";
      return { ...run, jobs: PROOF_JOBS, say: `Every proof a pull request can have runs${why}` };
    }
    const engine = files.some(touchesEngine) ? ENGINE_JOBS : [];
    const too = engine.length ? ". The two on the real speech engine run: crates/ changed" : "";
    if (run.pages.length) return { ...run, jobs: [...SHELL_JOBS, "build", "page", "stage6", ...engine], say: `Only these pages' proofs run: ${run.pages.join(", ")}${too}` };
    return { ...run, jobs: [...SHELL_JOBS, "build", ...engine], say: `No page's proof runs: no page's own files changed, nor anything the pages share${too}` };
  }
  const everything = { ...classify(null, { pages }), quick: true, draft: false };
  if (event === "push") {
    const shell = { ...everything, shared: false, pages: [], jobs: SHELL_JOBS };
    if (pull) return { ...shell, say: `Only the shell's jobs run: this commit came from pull request #${pull.number}, and "${RESULT}" passes only when that one's did` };
    if (files?.length && !files.some(touchesNative)) return { ...shell, say: "Only the shell's jobs run: no native code changed, nor anything its proofs read" };
    return { ...everything, jobs: PROOF_JOBS, say: "Every proof a pull request can have runs: this commit came from no known pull request, so nothing shows that its proofs passed" };
  }
  if (event === "workflow_dispatch" && !isNightly(event, { inputs })) {
    return { ...everything, jobs: PROOF_JOBS, say: "Every proof a pull request can have runs, on its quick build (by hand)" };
  }
  return { ...everything, jobs: JOBS, quick: false, say: `Every native check runs, with the nightly repeats (${event})` };
}

// About how long each page's proof takes on a hosted runner, in seconds
// (measured 2026-12-24), to share the pages out evenly. A page that is not
// here counts as an average one; a wrong number only makes one machine end
// later than another.
const PAGE_SECONDS = {
  models: 385, about: 380, history: 246, home: 206, microphone: 167, local_ai: 167, hotkeys: 160, words: 152,
  github_backup: 148, general: 141, your_data: 122, dictation_page: 115, developer: 104, transcribe: 88, appearance: 43,
};
const secondsOf = (page) => PAGE_SECONDS[page] ?? 150;
/** What one machine gets: enough to be worth its start, and less than the dictation and end-to-end jobs take one after the other. */
const GROUP_SECONDS = 16 * 60;

/**
 * The pages' proofs shared out over as few machines as GROUP_SECONDS allows,
 * the longest first, each to the machine with the least to do: the `page`
 * job's matrix. `name` goes into the job's name, so a red check says which
 * pages to look at; pages.ps1 takes `pages`.
 * @param {string[]} pages
 * @returns {{ n: number, name: string, pages: string }[]}
 */
export function pageGroups(pages) {
  const total = pages.reduce((sum, page) => sum + secondsOf(page), 0);
  const groups = Array.from({ length: Math.ceil(total / GROUP_SECONDS) }, () => ({ pages: [], seconds: 0 }));
  for (const page of [...pages].sort((a, b) => secondsOf(b) - secondsOf(a))) {
    const least = groups.reduce((a, b) => (b.seconds < a.seconds ? b : a));
    least.pages.push(page);
    least.seconds += secondsOf(page);
  }
  return groups.map(({ pages: own }, i) => ({ n: i + 1, name: own.length === 1 ? `${own[0]} page` : `pages ${own.join(", ")}`, pages: own.join(",") }));
}

function gh(args) {
  return execFileSync("gh", args, { encoding: "utf8", maxBuffer: 64 * 1024 * 1024 });
}

const firstLine = (error) => error.message.split("\n")[0];

/** The event that started the run, from the file GitHub Actions names. */
const readEvent = () => ({
  event: process.env.GITHUB_EVENT_NAME,
  payload: JSON.parse(readFileSync(process.env.GITHUB_EVENT_PATH, "utf8")),
  repo: process.env.GITHUB_REPOSITORY,
});

/** Whether the event's pull request is a draft now, as GitHub says. */
const draftNow = (payload, repo) => JSON.parse(gh(["api", `repos/${repo}/pulls/${payload.pull_request.number}`, "--jq", ".draft"])) === true;

/**
 * Whether a run is a draft's, which leaves the proofs out. The event alone
 * does not say: a push seconds after "Ready for review" can still say draft,
 * and its run replaces the ready one. #364 (2026-12-24) was all green that
 * way without one proof in a real window. So GitHub is asked too, and when it
 * does not answer, the proofs run. An event that says ready is believed: an
 * answer from GitHub can be a few seconds old.
 * @param {{ pull_request?: { draft?: boolean } }} payload  the event
 * @param {() => boolean} now  whether the pull request is a draft now
 */
export function isDraft(payload, now) {
  if (!payload.pull_request?.draft) return false;
  try {
    const draft = now();
    if (!draft) console.log("The event says draft, but the pull request is ready for review now");
    return draft;
  } catch (error) {
    console.log(`::warning::Could not ask whether the pull request is still a draft (${firstLine(error)}); taking it as ready for review`);
    return false;
  }
}

/** The names of the jobs that skip a draft pull request (`if: ... draft != true`), from a workflow's text. */
export function draftSkippers(workflow) {
  const jobs = workflow.replace(/\r\n/g, "\n").split(/\n(?=  [\w-]+:\n)/);
  return jobs.filter((job) => /^    if: .*\bdraft != '?true\b/m.test(job)).map((job) => job.match(/^    name: (.+)$/m)[1]);
}

/** The newest of a commit's checks with this name: each round adds one. */
const newest = (checks, name) => checks.filter((check) => check.name === name).sort((a, b) => b.id - a.id)[0];

/**
 * What a pull request that is ready for review lacks because a run took it
 * for a draft: this run's own proofs, and the jobs of the other workflows
 * that skip a draft, when the newest one on the commit was skipped. GitHub
 * counts a skipped job as passed, so nothing else would say so.
 * @param {{ ranAsDraft: boolean, skippers: string[], checks: { id: number, name: string, conclusion: string | null }[] }} seen
 */
export function leftOutAsDraft({ ranAsDraft, skippers, checks }) {
  return [
    ...(ranAsDraft ? ["the pull request is ready for review, but this run left its proofs out as a draft's: run all its jobs again"] : []),
    ...skippers
      .filter((name) => newest(checks, name)?.conclusion === "skipped")
      .map((name) => `the pull request is ready for review, but "${name}" was skipped as a draft's: push again, or close and reopen the pull request`),
  ];
}

/**
 * The names in a pull request's file list, the old name of a renamed file
 * too. null when the list may not be whole: GitHub lists at most 3000 files,
 * and a list shorter than its own count of them lacks some.
 * @param {string[][]} listed  per file its name, and its old one when it was renamed
 * @param {number} count  the event's `changed_files`
 */
export function wholeList(listed, count) {
  if (listed.length >= 3000 || listed.length < count) {
    console.log(`::warning::GitHub lists ${listed.length} of ${count} changed files; taking everything as changed`);
    return null;
  }
  return listed.flat();
}

/** The changed files of this event, or null when they cannot be listed. */
function changedFiles(event, payload, repo) {
  try {
    if (event === "pull_request") {
      const { number, changed_files: count } = payload.pull_request;
      const out = gh(["api", "--paginate", `repos/${repo}/pulls/${number}/files?per_page=100`, "--jq", ".[] | [.filename, (.previous_filename // empty)] | @json"]);
      return wholeList(out.split("\n").filter(Boolean).map((line) => JSON.parse(line)), count);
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
    console.log(`::warning::Could not list the changed files (${firstLine(error)}); taking everything as changed`);
  }
  return null;
}

/**
 * How a pull request changed the workflow's NATIVE_PAGES since its merge base
 * (pageListChange). null when anything else in the workflow changed.
 */
function workflowPageList({ base, head }, repo) {
  const before = gh(["api", `repos/${repo}/compare/${base.sha}...${head.sha}`, "--jq", ".merge_base_commit.sha"]).trim();
  const read = (ref) => gh(["api", "-H", "Accept: application/vnd.github.raw", `repos/${repo}/contents/${WORKFLOW}?ref=${ref}`]);
  const change = pageListChange(read(before), read(head.sha));
  console.log(change ? `The workflow changed only its page list: added ${JSON.stringify(change.added)}, removed ${JSON.stringify(change.removed)}` : "The workflow changed beyond its page list");
  return change;
}

/**
 * The merged pull request a commit on main came from: its number, and its
 * `head`, the commit its own checks are on. null when there is none, or when
 * GitHub does not answer. GitHub can be a few seconds late to name it, so an
 * answer without one is tried again like an error. One whose head was pushed
 * to main as it is does not count: its checks are on the same commit as this
 * run's own, which would wait for itself.
 * @param {string} sha  the pushed commit
 * @param {() => { number: number, merged_at: string | null, merge_commit_sha: string | null, head: { sha: string } }[]} read  its pull requests, from GitHub
 * @param {() => void} [pause]  between two tries
 */
export function mergedPull(sha, read, pause) {
  try {
    return patiently(() => {
      const pull = read().find((p) => p.merged_at && p.merge_commit_sha === sha && p.head.sha !== sha);
      if (!pull) throw new Error("GitHub names none");
      return { number: pull.number, head: pull.head.sha };
    }, pause);
  } catch (error) {
    console.log(`::warning::No merged pull request is known for ${sha} (${firstLine(error)})`);
    return null;
  }
}

function output(values) {
  const lines = Object.entries(values).map(([k, v]) => `${k}=${typeof v === "string" ? v : JSON.stringify(v)}`);
  for (const line of lines) console.log(line);
  if (process.env.GITHUB_OUTPUT) appendFileSync(process.env.GITHUB_OUTPUT, lines.join("\n") + "\n");
}

function changes() {
  const { event, payload, repo } = readEvent();
  const pages = listedPages();
  let files = changedFiles(event, payload, repo);
  if (files) console.log(`${files.length} changed files:\n  ${files.slice(0, 200).join("\n  ")}`);
  let pageList = null;
  if (event === "pull_request" && files?.includes(WORKFLOW)) {
    try {
      pageList = workflowPageList(payload.pull_request, repo);
    } catch (error) {
      console.log(`::warning::Could not compare the workflow (${firstLine(error)}); taking everything as changed`);
      files = null;
    }
  }
  const pull = event === "push" ? mergedPull(payload.after, () => JSON.parse(gh(["api", `repos/${repo}/commits/${payload.after}/pulls`]))) : null;
  const run = decide(event, { files, pages, pageList, draft: isDraft(payload, () => draftNow(payload, repo)), inputs: payload.inputs, pull });
  console.log(run.say);
  output({
    app: String(run.app),
    rust_audit: String(run.rustAudit),
    app_dependencies: String(appDependencies(files)),
    jobs: run.jobs,
    shared: String(run.shared),
    pages: run.pages,
    page_groups: pageGroups(run.pages),
    quick: String(run.quick),
    draft: String(run.draft),
    nightly: String(isNightly(event, payload)),
    pull: pull ?? "",
  });
}

/** For a workflow with no `changes` job: whether its job waits until the pull request is ready for review. */
function draft() {
  const { payload, repo } = readEvent();
  output({ draft: String(isDraft(payload, () => draftNow(payload, repo))) });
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
 * that failed or was cancelled, and a job on the run's list (`changes`' own
 * output) that did not run. On a nightly run also a long repeat that nothing
 * shows ran.
 */
export function problems(needs, { nightly = false } = {}) {
  const ended = (job, ...results) => results.includes(needs[job]?.result);
  const bad = Object.keys(needs).filter((job) => ended(job, "failure", "cancelled")).map((job) => `${job} ${needs[job].result}`);
  const listed = needs.changes?.outputs?.jobs;
  const missing = JSON.parse(listed || "[]").filter((job) => !ended(job, "success", "failure", "cancelled"));
  if (!listed) bad.push("nothing says which jobs this run has");
  if (missing.length) bad.push(`did not run: ${missing.join(", ")}`);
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

/** Stands still for so many seconds. */
const wait = (seconds) => Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, seconds * 1000);

/** A call to GitHub, tried three times with a pause between. */
function patiently(read, pause = () => wait(5)) {
  for (let tries = 1; ; tries++) {
    try {
      return read();
    } catch (error) {
      if (tries === 3) throw error;
      pause();
    }
  }
}

/** The checks on a commit, as GitHub lists them. */
const checksOn = (sha, repo) =>
  gh(["api", "--paginate", `repos/${repo}/commits/${sha}/check-runs?per_page=100`, "--jq", ".check_runs[] | {id, name, conclusion} | @json"])
    .split("\n").filter(Boolean).map((line) => JSON.parse(line));

/** leftOutAsDraft for the event's pull request: nothing while it is a draft, and never a guess when GitHub does not answer. */
function draftProblems(needs, payload, repo) {
  try {
    if (patiently(() => draftNow(payload, repo))) return [];
    const folder = new URL("../workflows/", import.meta.url);
    const skippers = readdirSync(folder).flatMap((file) => draftSkippers(readFileSync(new URL(file, folder), "utf8")));
    const checks = patiently(() => checksOn(payload.pull_request.head.sha, repo));
    return leftOutAsDraft({ ranAsDraft: needs.changes?.outputs?.draft === "true", skippers, checks });
  } catch (error) {
    return [`could not ask GitHub whether a proof was left out as a draft's (${firstLine(error)}): run this job again`];
  }
}

/**
 * What is wrong with a push whose proofs a pull request has: nothing when the
 * newest "Native checks" on that pull request's head passed. A merge can come
 * before that check has ended, or before it is there at all, so it is looked
 * for once a minute, for up to an hour. An error from GitHub is waited out
 * the same way, and never taken as a pass.
 * @param {{ number: number, head: string }} pull  mergedPull of the pushed commit
 * @param {() => { id: number, name: string, conclusion: string | null }[]} read  the checks on its head, from GitHub
 * @param {{ minutes?: number, pause?: () => void }} [options]  how long to wait, and the wait between two looks
 */
export function pullProblems(pull, read, { minutes = 60, pause = () => wait(60) } = {}) {
  const its = `"${RESULT}" on pull request #${pull.number} (${pull.head.slice(0, 8)})`;
  for (let minute = 0; ; minute++) {
    let conclusion;
    let found;
    try {
      const check = newest(read(), RESULT);
      conclusion = check?.conclusion;
      found = conclusion ? `ended with ${conclusion}` : check ? "has not ended" : "is not there yet";
    } catch (error) {
      found = `could not be read (${firstLine(error)})`;
    }
    console.log(`${its} ${found}`);
    if (conclusion === "success") return [];
    if (conclusion || minute === minutes) return [`${its} ${found}: fix it, or run the proofs on main by hand with gh workflow run native-proofs.yml -R n8watkins/scribe --ref main -f quick=true`];
    pause();
  }
}

function result() {
  const { event, payload, repo } = readEvent();
  const needs = JSON.parse(process.env.NEEDS ?? "{}");
  for (const [job, { result: r }] of Object.entries(needs)) console.log(`${r.padEnd(9)} ${job}`);
  const bad = problems(needs, { nightly: isNightly(event, payload) });
  if (event === "pull_request") bad.push(...draftProblems(needs, payload, repo));
  // The pull request a push came from. A run that is red already does not wait for it.
  const pull = JSON.parse(needs.changes?.outputs?.pull || "null");
  if (pull) bad.push(...pullProblems(pull, () => checksOn(pull.head, repo), bad.length ? { minutes: 0 } : {}));
  if (bad.length) {
    console.log(`::error::${RESULT}: ${bad.join("; ")}`);
    process.exit(1);
  }
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
  const command = process.argv[2];
  if (command === "changes") changes();
  else if (command === "result") result();
  else if (command === "draft") draft();
  else if (command === "extra") extra(process.argv[3], process.argv[4]);
  else {
    console.error("usage: node native-ci.mjs changes | result | draft | extra <reader|contrast> <report.json>");
    process.exit(2);
  }
}
