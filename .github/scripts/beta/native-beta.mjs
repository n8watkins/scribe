#!/usr/bin/env node
// Refuses to build a version as the Tauri app once a native beta of it is
// out. Versions sort 0.22.0-rc.1 < 0.22.0, so a Tauri 0.22.0 would replace
// every copy on the native 0.22.0-rc.1 with the Tauri app, and use the
// version up (docs/BETA.md, "Once a native beta is out").
//
//   node .github/scripts/beta/native-beta.mjs 0.22.0 tauri    # the version and the Windows app
//   node .github/scripts/beta/native-beta.mjs --new-version   # npm's `preversion` script
//
// Run by release.yml's gate (a release tag), by beta.yml's check, and by
// `npm version` (package.json's `preversion`), which release-kit calls with
// the version it settled on before it writes, commits or tags anything.
//
// Which betas are native is read from what was published: each beta's SBOM
// on the `beta` release lists the crates of native/Cargo.lock only when its
// setup carries the native app (sbom-source.ps1). Anything that cannot be
// read refuses: guessing wrong cannot be undone once a version is out.
import { execFileSync } from "node:child_process";
import { writeFileSync } from "node:fs";
import { TAG_DEFAULT_SHELL } from "./release-inputs.mjs";
import { compare, parse } from "./semver-compare.mjs";

const REPOSITORY = process.env.GITHUB_REPOSITORY || "n8watkins/scribe";
const NATIVE_LOCK = "/native/Cargo.lock";
const SETUP = /^Scribe_(\d+\.\d+\.\d+-rc\.\d+)_x64-setup\.exe$/;

const core = (version) => parse(version).core.join(".");
const sameMinor = (a, b) => a[0] === b[0] && a[1] === b[1];

/** Whether an SBOM is of a build whose Windows app is the native one. */
export function isNativeSbom(sbom) {
  return (sbom.components ?? []).some((component) =>
    (component.properties ?? []).some((p) => /^syft:location:\d+:path$/.test(p.name) && p.value === NATIVE_LOCK),
  );
}

/** The versions of the betas among the beta release's file names. */
export function betaVersions(names) {
  return names.map((name) => SETUP.exec(name)?.[1]).filter(Boolean);
}

/**
 * Why `version` may not be built as `shell`, or null when it may.
 *
 * With a native beta of 0.22.0 out, a Tauri 0.22.0, any later 0.22.0 beta
 * and every newer minor are refused, and so is 0.22.1 while 0.22.0 itself
 * was never released. A Tauri 0.22.1 after 0.22.0 is the planned way back
 * from a native release (docs/NATIVE-PHASE4.md, "Rollback") and passes; so
 * does every version older than the beta's (0.21.3).
 * @param {{version: string, shell: string, nativeBetas: string[], released: string[]}} build
 *   nativeBetas: published native beta versions; released: published stable versions
 */
export function refusal({ version, shell, nativeBetas, released }) {
  if (shell === "native") return null;
  const target = parse(version).core;
  for (const beta of nativeBetas) {
    const base = core(beta);
    if (compare(core(version), base) < 0) continue;
    const wayBack = sameMinor(target, parse(base).core) && core(version) !== base && released.includes(base);
    if (wayBack) continue;
    return `${version} may not be built as the ${shell} app: the native beta ${beta} is out, and this would put every copy on it back on the ${shell} app. Release ${base} as the native app first, or cut a version older than ${base}.`;
  }
  return null;
}

function gh(args) {
  return execFileSync("gh", args, { encoding: "utf8", maxBuffer: 256 * 1024 * 1024, stdio: ["ignore", "pipe", "pipe"] });
}

/** The published native betas whose release is not newer than `version`'s. */
function publishedNativeBetas(version) {
  let names;
  try {
    names = gh(["release", "view", "beta", "--repo", REPOSITORY, "--json", "assets", "--jq", ".assets[].name"]).split("\n");
  } catch (error) {
    if (/release not found/i.test(error.stderr ?? "")) return [];
    throw error;
  }
  return betaVersions(names)
    .filter((beta) => compare(core(beta), core(version)) <= 0)
    .filter((beta) =>
      isNativeSbom(JSON.parse(gh(["release", "download", "beta", "--repo", REPOSITORY, "--pattern", `scribe-${beta}.cdx.json`, "--output", "-"]))),
    );
}

function releasedVersions() {
  const list = ["release", "list", "--repo", REPOSITORY, "--exclude-drafts", "--exclude-pre-releases", "--limit", "1000"];
  return gh([...list, "--json", "tagName", "--jq", ".[].tagName"])
    .split("\n")
    .filter((tag) => /^v\d+\.\d+\.\d+$/.test(tag))
    .map((tag) => tag.slice(1));
}

function main(args) {
  const hook = args[0] === "--new-version";
  const version = hook ? process.env.npm_new_version : args[0];
  const shell = hook ? TAG_DEFAULT_SHELL : args[1];
  let problem;
  try {
    if (!version || !["tauri", "native"].includes(shell)) throw new Error("give the version and the Windows app, tauri or native");
    parse(version);
    problem = shell === "native" ? null : refusal({ version, shell, nativeBetas: publishedNativeBetas(version), released: releasedVersions() });
  } catch (error) {
    problem = `Could not tell whether a native beta stands in the way of ${version ?? "this version"}: ${(error.stderr || error.message).trim()}`;
  }
  if (!problem) {
    console.log(`${version} may be built as the ${shell} app.`);
    return 0;
  }
  if (process.env.GITHUB_ACTIONS) console.log(`::error::${problem}`);
  else console.error(`native-beta: ${problem}`);
  // release-kit runs `npm version` with its output thrown away, so the
  // reason goes to the terminal itself when there is one.
  if (hook) {
    try {
      writeFileSync("/dev/tty", `\nStopped before anything was written, committed or tagged. ${problem}\n\n`);
    } catch {
      // No terminal: the message above is all there is.
    }
  }
  return 1;
}

if (process.argv[1] && import.meta.url === new URL(`file://${process.argv[1]}`).href) {
  process.exit(main(process.argv.slice(2)));
}
