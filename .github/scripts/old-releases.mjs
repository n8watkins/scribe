#!/usr/bin/env node
// The published installers the native build is installed over, by the role
// each plays in native/installer/bridge.ps1:
//
// - the old Tauri app: always LAST_TAURI below, never "the newest release",
//   which is a native app from 0.22.0 on and would fail every check that
//   waits for the Tauri app (its WebView2 folder, for one);
// - the newest native release older than the build. Until a stable one is
//   out, the newest native beta stands in, and it is said that the stable
//   case was skipped. With neither, the whole case is skipped, with why.
//
//   node .github/scripts/old-releases.mjs --version 0.99.0 --dir <folder>
//
// Needs GH_TOKEN (or a gh login). Every file is checked against a SHA-256:
// the pinned one below, or the release's own SHA256SUMS.txt. Writes to
// $GITHUB_OUTPUT: tauri_tag, tauri_setup, tauri_msi, and native_version and
// native_setup (empty when there is none) with native_note (why the stable
// case was skipped, empty when it was not). Anything that cannot be read
// fails: only a release that does not exist is a skip.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { appendFileSync, mkdirSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { betaVersions, isNativeSbom } from "./beta/native-beta.mjs";
import { compare, parse } from "./beta/semver-compare.mjs";

const REPOSITORY = process.env.GITHUB_REPOSITORY || "n8watkins/scribe";

/**
 * The last release whose Windows app was the Tauri one before the switch,
 * and its installers' SHA-256 (as in its SHA256SUMS.txt). A later Tauri
 * release (a way back, docs/NATIVE-PHASE4.md) does not move it.
 */
export const LAST_TAURI = {
  version: "0.21.2",
  setup: "b5818ff19852418590ead4250f23dbb5d271c78f039089df1b9effedee770a67",
  msi: "a3877b259beb372e6de3d190c6833e242a9ca0d56ee742bd2330d455df83c746",
};

export const setupName = (version) => `Scribe_${version}_x64-setup.exe`;
export const msiName = (version) => `Scribe_${version}_x64_en-US.msi`;

/** The stable versions among release tags. */
export function stableVersions(tags) {
  return tags.map((tag) => /^v(\d+\.\d+\.\d+)$/.exec(tag.trim())?.[1]).filter(Boolean);
}

/**
 * The native release to install over, and why the stable case was skipped
 * (null when it was not).
 * @param {{version: string, stable: string[], betas: string[], isNative: (version: string, beta: boolean) => boolean}} from
 *   version: the build's; stable and betas: published versions; isNative is
 *   asked for the newest first and only as far as needed.
 * @returns {{version: string | null, beta: boolean, skipped: string | null}}
 */
export function pickNative({ version, stable, betas, isNative }) {
  parse(version);
  // The setup refuses to go back a version, and nothing up to the last Tauri
  // release is native.
  const older = (versions) =>
    versions
      .filter((v) => compare(v, version) < 0 && compare(v, LAST_TAURI.version) > 0)
      .sort((a, b) => compare(b, a));
  const release = older(stable).find((v) => isNative(v, false));
  if (release) return { version: release, beta: false, skipped: null };
  const none = `no native stable release older than ${version} exists, so installing over one was not checked`;
  const beta = older(betas).find((v) => isNative(v, true));
  if (beta) return { version: beta, beta: true, skipped: `${none}; the native beta ${beta} stands in for it` };
  return { version: null, beta: false, skipped: `${none}, and there is no older native beta to stand in for it` };
}

/** The SHA-256 a SHA256SUMS.txt gives a file. Its line ends may be CRLF. */
export function listedSum(text, name) {
  for (const line of text.split(/\r?\n/)) {
    const match = /^([0-9a-f]{64}) [ *](.+)$/.exec(line);
    if (match?.[2] === name) return match[1];
  }
  throw new Error(`the release's checksums do not list ${name}`);
}

function gh(args) {
  return execFileSync("gh", args, { encoding: "utf8", maxBuffer: 256 * 1024 * 1024, stdio: ["ignore", "pipe", "pipe"] });
}

const asset = (tag, name) => gh(["release", "download", tag, "--repo", REPOSITORY, "--pattern", name, "--output", "-"]);

/** Downloads one file of a release and checks it; returns its full path. */
function download(tag, name, sum, dir) {
  gh(["release", "download", tag, "--repo", REPOSITORY, "--pattern", name, "--dir", dir, "--clobber"]);
  const file = join(dir, name);
  const actual = createHash("sha256").update(readFileSync(file)).digest("hex");
  if (actual !== sum) throw new Error(`${name} of ${tag} has SHA-256 ${actual}, not ${sum}`);
  console.log(`${tag}: ${name}, SHA-256 as expected (${sum})`);
  return file;
}

function publishedStable() {
  const list = ["release", "list", "--repo", REPOSITORY, "--exclude-drafts", "--exclude-pre-releases", "--limit", "1000"];
  return stableVersions(gh([...list, "--json", "tagName", "--jq", ".[].tagName"]).split("\n"));
}

function publishedBetas() {
  try {
    return betaVersions(gh(["release", "view", "beta", "--repo", REPOSITORY, "--json", "assets", "--jq", ".assets[].name"]).split(/\r?\n/));
  } catch (error) {
    if (/release not found/i.test(error.stderr ?? "")) return [];
    throw error;
  }
}

const tagOf = (version, beta) => (beta ? "beta" : `v${version}`);

function main(args) {
  const value = (name) => args[args.indexOf(name) + 1];
  if (!args.includes("--version") || !args.includes("--dir")) throw new Error("give --version <the build's version> and --dir <folder>");
  const version = value("--version");
  const dir = resolve(value("--dir"));
  mkdirSync(dir, { recursive: true });

  const tauri = `v${LAST_TAURI.version}`;
  const outputs = {
    tauri_tag: tauri,
    tauri_setup: download(tauri, setupName(LAST_TAURI.version), LAST_TAURI.setup, dir),
    tauri_msi: download(tauri, msiName(LAST_TAURI.version), LAST_TAURI.msi, dir),
    native_version: "",
    native_setup: "",
    native_note: "",
  };

  const picked = pickNative({
    version,
    stable: publishedStable(),
    betas: publishedBetas(),
    isNative: (v, beta) => isNativeSbom(JSON.parse(asset(tagOf(v, beta), `scribe-${v}.cdx.json`))),
  });
  if (picked.version) {
    const tag = tagOf(picked.version, picked.beta);
    const name = setupName(picked.version);
    const sums = asset(tag, picked.beta ? `Scribe_${picked.version}_SHA256SUMS.txt` : "SHA256SUMS.txt");
    outputs.native_version = picked.version;
    outputs.native_setup = download(tag, name, listedSum(sums, name), dir);
  }
  if (picked.skipped) {
    outputs.native_note = picked.skipped;
    console.log(`::warning title=Native over native::Skipped: ${picked.skipped}.`);
  }
  const lines = Object.entries(outputs).map(([k, v]) => `${k}=${v}`);
  for (const line of lines) console.log(line);
  if (process.env.GITHUB_OUTPUT) appendFileSync(process.env.GITHUB_OUTPUT, lines.join("\n") + "\n");
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    main(process.argv.slice(2));
  } catch (error) {
    console.log(`::error::old-releases: ${(error.stderr || error.message).trim()}`);
    process.exit(1);
  }
}
