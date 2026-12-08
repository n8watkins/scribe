#!/usr/bin/env node
// Whether a stable release tag should be GitHub's "latest" release: only when
// its version is the highest of every published stable release tag. The
// stable feed is releases/latest/download/latest.json, so a v0.17.1 patch
// published after v0.18.0 must not become "latest", or the feed would offer
// every copy the older version.
//
//   gh release list --exclude-drafts --exclude-pre-releases --limit 1000 --json tagName --jq '.[].tagName' \
//     | node .github/scripts/beta/stable-latest.mjs v0.17.1      # prints true or false
//
// Tags on stdin that are not plain vX.Y.Z (beta, dev, a release candidate) are
// ignored. The tag itself may be among them (a re-run of its own publish).
import { readFileSync } from "node:fs";
import { compare } from "./semver-compare.mjs";

const STABLE = /^v(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/;

/** True when `tag` is a stable tag at least as high as every stable tag in `tags`. */
export function isLatest(tag, tags) {
  if (!STABLE.test(tag)) throw new Error(`"${tag}" is not a stable release tag like v0.18.0`);
  return tags
    .map((other) => other.trim())
    .filter((other) => STABLE.test(other))
    .every((other) => compare(tag.slice(1), other.slice(1)) >= 0);
}

if (process.argv[1] && import.meta.url === new URL(`file://${process.argv[1]}`).href) {
  try {
    const tag = process.argv[2];
    if (!tag) throw new Error("give the tag");
    console.log(isLatest(tag, readFileSync(0, "utf8").split("\n")) ? "true" : "false");
  } catch (error) {
    console.error(`stable-latest: ${error.message}`);
    process.exit(1);
  }
}
