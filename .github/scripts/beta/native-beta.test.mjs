import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { betaVersions, isNativeSbom, refusal } from "./native-beta.mjs";

const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8");
const tauri = (version, { betas = ["0.22.0-rc.1"], released = ["0.21.2"] } = {}) =>
  refusal({ version, shell: "tauri", nativeBetas: betas, released });

test("a Tauri build of the native beta's version is refused", () => {
  assert.match(tauri("0.22.0"), /native beta 0\.22\.0-rc\.1 is out/);
  // A later beta of it too: beta.yml's default app is tauri.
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

test("the native app is never refused", () => {
  assert.equal(refusal({ version: "0.22.0", shell: "native", nativeBetas: ["0.22.0-rc.1"], released: [] }), null);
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
  assert.ok(gate.includes("WINDOWS_SHELL: ${{ inputs.windows_shell || 'tauri' }}"));
  const beta = read("../../workflows/beta.yml");
  const check = beta.slice(beta.indexOf("\n  check:"), beta.indexOf("\n  build:"));
  assert.ok(check.includes('native-beta.mjs "$VERSION" "$WINDOWS_SHELL"'));
  assert.equal(JSON.parse(read("../../../package.json")).scripts.preversion, "node .github/scripts/beta/native-beta.mjs --new-version");
});
