// Self-test for the pull request path list of linux.yml and macos.yml.
// Run from the repo root: node .github/scripts/check-bundle-paths.mjs
// It checks that both workflows carry the same list and that example changes
// land on the intended side (macOS and Linux bundles run, or are skipped).
import { readFileSync } from "node:fs";

function pathsOf(file) {
  const text = readFileSync(file, "utf8");
  const block = text.match(/^ {2}pull_request:\n {4}paths:\n((?: {6}(?:#.*|- .*)\n)+)/m);
  if (!block) throw new Error(`${file}: no pull_request paths list`);
  return block[1]
    .split("\n")
    .map((l) => l.trim())
    .filter((l) => l.startsWith("- "))
    .map((l) => l.slice(2).replace(/^"|"$/g, ""));
}

// GitHub's glob: * is any characters but /, ** is any characters including /.
function toRegExp(glob) {
  let re = "";
  for (let i = 0; i < glob.length; i++) {
    const c = glob[i];
    if (c === "*" && glob[i + 1] === "*") {
      re += ".*";
      i++;
      if (glob[i + 1] === "/") i++;
    } else if (c === "*") re += "[^/]*";
    else re += c.replace(/[.+^${}()|[\]\\?]/g, "\\$&");
  }
  return new RegExp(`^${re}$`);
}

// A file counts when its last matching pattern is a positive one.
function runs(patterns, file) {
  let hit = false;
  for (const p of patterns) {
    const neg = p.startsWith("!");
    if (toRegExp(neg ? p.slice(1) : p).test(file)) hit = !neg;
  }
  return hit;
}

const linux = pathsOf(".github/workflows/linux.yml");
const macos = pathsOf(".github/workflows/macos.yml");
if (JSON.stringify(linux) !== JSON.stringify(macos)) {
  throw new Error("linux.yml and macos.yml path lists differ");
}

const cases = [
  ["crates/scribe-core/src/lib.rs", true, "shared engine"],
  ["crates/scribe-desktop/src/notify.rs", true, "shared desktop crate used by the Tauri app"],
  ["app/src/App.tsx", true, "Tauri frontend"],
  ["app/src-tauri/src/lib.rs", true, "Tauri Rust"],
  ["app/src-tauri/tauri.macos.conf.json", true, "packaging config"],
  ["app/src-tauri/icons/icon.icns", true, "icon"],
  ["app/src-tauri/installer-hooks.nsh", true, "a Tauri unit test include_str!s it"],
  ["Cargo.lock", true, "lock file"],
  ["app/package-lock.json", true, "lock file"],
  [".github/workflows/macos.yml", true, "bundle workflow"],
  [".github/workflows/linux.yml", true, "bundle workflow"],
  [".github/scripts/smoke-linux.sh", true, "smoke script"],
  ["crates/scribe-desktop/src/instance/linux.rs", true, "Linux code"],
  ["crates/scribe-core/src/platform/windows.rs", false, "cfg(windows) only"],
  ["crates/scribe-core/src/platform/windows/mic_state.rs", false, "cfg(windows) only"],
  ["crates/scribe-desktop/src/hotkeys/windows.rs", false, "cfg(windows) only"],
  ["app/e2e/windows/run.py", false, "Windows end-to-end driver"],
  ["docs/PRD.md", false, "docs"],
  ["README.md", false, "docs"],
  ["crates/scribe-core/README.md", false, "docs inside a crate"],
  ["cli/src/main.rs", false, "standalone CLI, not in the Tauri tree"],
  ["integrations/mcp-server/src/index.ts", false, "MCP server"],
  ["spikes/slint-trial/src/main.rs", false, "spike, own workspace"],
  [".github/workflows/updater.yml", false, "Windows updater test"],
];

let bad = 0;
for (const [file, expected, why] of cases) {
  const got = runs(linux, file);
  if (got !== expected) {
    bad++;
    console.error(`FAIL ${file}: bundles ${got ? "run" : "skip"}, expected ${expected ? "run" : "skip"} (${why})`);
  }
}
if (bad) process.exit(1);
console.log(`ok: ${cases.length} example paths, both workflows share one list`);
