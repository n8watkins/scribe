#!/usr/bin/env node
// Compares two versions in SemVer order, as the native updater (n8-update, on the
// semver crate) does: `0.7.0-rc.2` is older than `0.7.0`, `0.7.0-rc.10` newer than
// `0.7.0-rc.9`, build metadata is ignored. Copied from Traybay's scripts/.
//
//   node .github/scripts/beta/semver-compare.mjs 0.7.0-rc.2 0.7.0     # prints -1, 0 or 1 (a against b)
//
// Exits 1 with a message when either is not a SemVer version. No dependencies.
const SEMVER = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-((?:0|[1-9]\d*|\d*[A-Za-z-][0-9A-Za-z-]*)(?:\.(?:0|[1-9]\d*|\d*[A-Za-z-][0-9A-Za-z-]*))*))?(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?$/;

export function parse(text) {
  const match = SEMVER.exec(text);
  if (!match) throw new Error(`"${text}" is not a SemVer version`);
  return { core: [match[1], match[2], match[3]].map(Number), pre: match[4] ? match[4].split(".") : [] };
}

const numeric = (id) => /^\d+$/.test(id);

export function compare(a, b) {
  const x = parse(a);
  const y = parse(b);
  for (let i = 0; i < 3; i++) if (x.core[i] !== y.core[i]) return x.core[i] < y.core[i] ? -1 : 1;
  // A version without a pre-release is newer than one with.
  if (!x.pre.length || !y.pre.length) return x.pre.length === y.pre.length ? 0 : x.pre.length ? -1 : 1;
  for (let i = 0; i < Math.max(x.pre.length, y.pre.length); i++) {
    const p = x.pre[i];
    const q = y.pre[i];
    if (p === undefined) return -1;
    if (q === undefined) return 1;
    if (p === q) continue;
    if (numeric(p) && numeric(q)) return Number(p) < Number(q) ? -1 : 1;
    if (numeric(p) !== numeric(q)) return numeric(p) ? -1 : 1;
    return p < q ? -1 : 1;
  }
  return 0;
}

if (process.argv[1] && import.meta.url === new URL(`file://${process.argv[1]}`).href) {
  const [a, b] = process.argv.slice(2);
  try {
    if (a === undefined || b === undefined) throw new Error("give two versions");
    console.log(compare(a, b));
  } catch (error) {
    console.error(`semver-compare: ${error.message}`);
    process.exit(1);
  }
}
