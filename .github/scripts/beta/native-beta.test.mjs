import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { betaVersions, isNativeSbom, refusal } from "./native-beta.mjs";
import { TAG_DEFAULT_SHELL } from "./release-inputs.mjs";

const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8");
const tauri = (version, { betas = ["0.22.0-rc.1"], released = ["0.21.2"] } = {}) =>
  refusal({ version, shell: "tauri", nativeBetas: betas, released });

test("a Tauri build of the native beta's version is refused", () => {
  assert.match(tauri("0.22.0"), /native beta 0\.22\.0-rc\.1 is out/);
  // A later beta of it too, when tauri is chosen by hand.
  assert.match(tauri("0.22.0-rc.2"), /0\.22\.0-rc\.1/);
});

test("a Tauri build of a newer minor or major is refused, released or not", () => {
  assert.ok(tauri("0.23.0"));
  assert.ok(tauri("1.0.0"));
  assert.ok(tauri("0.23.0", { released: ["0.21.2", "0.22.0"] }));
});

test("a patch over a beta whose version was never released is refused", () => {
  assert.ok(tauri("0.22.1"));
});

test("the way back passes: a Tauri patch after the native release", () => {
  assert.equal(tauri("0.22.1", { released: ["0.21.2", "0.22.0"] }), null);
  // Not when the version has a native beta of its own.
  assert.ok(tauri("0.22.1", { betas: ["0.22.0-rc.1", "0.22.1-rc.1"], released: ["0.22.0"] }));
});

test("versions older than the beta pass, and so does everything with no native beta", () => {
  assert.equal(tauri("0.21.3"), null);
  assert.equal(tauri("0.22.0", { betas: [] }), null);
});

const native = (version) => refusal({ version, shell: "native", nativeBetas: ["0.22.0-rc.1"], released: ["0.21.2"] });

test("the native app passes from 0.22.0 on, betas included", () => {
  for (const version of ["0.22.0", "0.22.0-rc.2", "0.22.1", "0.23.0", "1.0.0"]) assert.equal(native(version), null, version);
});

test("the native app is refused under a version before 0.22.0", () => {
  assert.match(native("0.21.3"), /0\.22\.0 is its first version/);
  assert.ok(native("0.21.3-rc.1"));
});

test("the command line: npm version's hook checks the app a tag builds, and a wrong or missing app is refused", () => {
  const script = fileURLToPath(new URL("./native-beta.mjs", import.meta.url));
  // PATH is empty, so gh cannot run and nothing here reaches the network;
  // detached, so the hook finds no terminal to write its reason to.
  const cli = (args, env = {}) => {
    const { status, stdout, stderr } = spawnSync(process.execPath, [script, ...args], { env: { PATH: "", ...env }, encoding: "utf8", detached: true });
    return { code: status, out: stdout + stderr };
  };
  assert.equal(cli(["--new-version"], { npm_new_version: "0.22.0" }).code, 0);
  const patch = cli(["--new-version"], { npm_new_version: "0.21.3" });
  assert.equal(patch.code, 1);
  assert.match(patch.out, /with minor, not patch/);
  for (const args of [["0.22.0", ""], ["0.22.0"], ["0.22.0", "slint"]]) {
    const refused = cli(args);
    assert.equal(refused.code, 1);
    assert.match(refused.out, /The Windows app must be native or tauri/);
  }
  // A Tauri build cannot be judged without reading what was published.
  const unread = cli(["0.22.0", "tauri"]);
  assert.equal(unread.code, 1);
  assert.match(unread.out, /Could not tell/);
});

test("betas are read from the setups on the beta release", () => {
  assert.deepEqual(
    betaVersions(["feed-0.20.1-rc.1.json", "latest-beta.json", "Scribe_0.20.1-rc.1_x64-setup.exe", "Scribe_0.20.1-rc.1_x64-setup.exe.sig", ""]),
    ["0.20.1-rc.1"],
  );
});

test("an SBOM is native when it lists crates of native/Cargo.lock", () => {
  const from = (...paths) => ({ components: paths.map((value) => ({ properties: [{ name: "syft:location:0:path", value }] })) });
  assert.equal(isNativeSbom(from("/Cargo.lock", "/app/package-lock.json")), false);
  assert.equal(isNativeSbom(from("/Cargo.lock", "/native/Cargo.lock")), true);
  assert.equal(isNativeSbom({}), false);
});

// String pins: they catch a guard dropped or moved.
test("the release gate, the beta workflow and npm version run the check", () => {
  const release = read("../../workflows/release.yml");
  const gate = release.slice(release.indexOf("\n  gate:"), release.indexOf("\n  build-windows:"));
  assert.ok(gate.includes('native-beta.mjs "${TAG#v}" "$WINDOWS_SHELL"'));
  assert.ok(gate.includes(`WINDOWS_SHELL: \${{ inputs.windows_shell || '${TAG_DEFAULT_SHELL}' }}`));
  const beta = read("../../workflows/beta.yml");
  const check = beta.slice(beta.indexOf("\n  check:"), beta.indexOf("\n  build:"));
  assert.ok(check.includes('native-beta.mjs "$VERSION" "$WINDOWS_SHELL"'));
  assert.equal(JSON.parse(read("../../../package.json")).scripts.preversion, "node .github/scripts/beta/native-beta.mjs --new-version");
});
