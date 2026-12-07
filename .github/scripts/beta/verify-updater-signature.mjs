#!/usr/bin/env node
// Checks a Tauri updater signature the way the installed apps do, so a beta
// version is never published with a signature they would refuse (copied from
// Traybay's scripts/, where its release candidates use it):
//
//   node .github/scripts/beta/verify-updater-signature.mjs --file setup.exe --sig setup.exe.sig \
//     --pubkey-conf app/src-tauri/tauri.conf.json --version 0.18.0-rc.1
//
// It reads the public key from tauri.conf.json (plugins.updater.pubkey, the
// base64 of a minisign public key file), checks the minisign signature of the
// file (Ed25519 over the BLAKE2b-512 of the file, "ED"; or over the file, "Ed")
// and the global signature that covers the trusted comment, and requires the
// trusted comment to carry `version:<version>` as a whole tab-separated field
// (what the n8-update crate and `tauri signer sign --app-version` use). No
// dependencies.
import { createHash, createPublicKey, verify } from "node:crypto";
import { readFileSync } from "node:fs";

const args = process.argv.slice(2);
// A flag's value is never another flag.
const one = (name) => {
  const at = args.indexOf(`--${name}`);
  if (at === -1) return undefined;
  const value = args[at + 1];
  if (value === undefined || value.startsWith("--")) fail(`--${name} needs a value`);
  return value;
};
const fail = (message) => {
  console.error(`verify-updater-signature: ${message}`);
  process.exit(1);
};

const unwrap = (text) => Buffer.from(text.trim(), "base64").toString("utf8");
const file = one("file") ?? fail("--file is required");
const sigPath = one("sig") ?? fail("--sig is required");
const conf = one("pubkey-conf") ?? fail("--pubkey-conf is required");
const version = (one("version") ?? fail("--version is required")).replace(/^v/, "");

const pubkeyText = unwrap(JSON.parse(readFileSync(conf, "utf8")).plugins?.updater?.pubkey ?? fail(`${conf} has no plugins.updater.pubkey`));
const pubLines = pubkeyText.split("\n");
const pub = Buffer.from(pubLines[1] ?? "", "base64");
if (pub.length !== 42 || pub.toString("latin1", 0, 2) !== "Ed") fail("the public key is not a minisign key");
const keyId = pub.subarray(2, 10);
const rawKey = pub.subarray(10);

const sigLines = unwrap(readFileSync(sigPath, "utf8")).split("\n");
const sig = Buffer.from(sigLines[1] ?? "", "base64");
const trustedPrefix = "trusted comment: ";
if (sig.length !== 74 || !sigLines[2]?.startsWith(trustedPrefix)) fail(`${sigPath} is not a minisign signature with a trusted comment`);
const algorithm = sig.toString("latin1", 0, 2);
if (algorithm !== "ED" && algorithm !== "Ed") fail(`unknown signature algorithm "${algorithm}"`);
if (!sig.subarray(2, 10).equals(keyId)) fail("the file was signed with another key than the one the app trusts");
const trusted = sigLines[2].slice(trustedPrefix.length);
const global = Buffer.from(sigLines[3] ?? "", "base64");

const key = createPublicKey({ key: Buffer.concat([Buffer.from("302a300506032b6570032100", "hex"), rawKey]), format: "der", type: "spki" });
const data = readFileSync(file);
const message = algorithm === "ED" ? createHash("blake2b512").update(data).digest() : data;
if (!verify(null, message, key, sig.subarray(10))) fail(`the signature does not match ${file}`);
if (!verify(null, Buffer.concat([sig.subarray(10), Buffer.from(trusted)]), key, global)) fail("the trusted comment is not covered by the signature");
if (!trusted.split("\t").includes(`version:${version}`)) fail(`the trusted comment does not name version ${version}: ${trusted}`);
console.log(`verify-updater-signature: ${file} is signed for ${version} by the app's key`);
