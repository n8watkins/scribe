// The key list, content types and cache headers of publish-demo.mjs, on a
// fake pack. No browser and no network.
import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import {
  IMMUTABLE,
  LATEST_CACHE,
  contentType,
  endpointFor,
  headArgs,
  is404,
  latestBody,
  plan,
  putArgs,
  s3Env,
} from "../scripts/publish-demo.mjs";

const ACCOUNT = "0123456789abcdef0123456789abcdef";
const ENDPOINT = `https://${ACCOUNT}.r2.cloudflarestorage.com`;

function fakePack() {
  const dir = mkdtempSync(join(tmpdir(), "pack-"));
  for (const d of ["pkg/snippets/x", "notices"]) mkdirSync(join(dir, d), { recursive: true });
  for (const f of [
    "pkg/scribe_web_demo_bg.wasm",
    "pkg/scribe_web_demo.js",
    "pkg/snippets/x/inline0.js",
    "poster-light.png",
    "poster-dark.png",
    "demo.json",
    "notices/SLINT.md",
    "notices/OFL-Inter.txt",
    "notices/MadeWithSlint-logo-light.svg",
  ]) writeFileSync(join(dir, f), "x");
  return dir;
}

test("every versioned file, demo.json last of them, then latest.json", () => {
  const u = plan({ app: "scribe", version: "1.2.3", dir: fakePack(), latest: "/tmp/latest.json" });
  const keys = u.map((x) => x.key);
  assert.deepEqual(keys, [
    "scribe/1.2.3/notices/MadeWithSlint-logo-light.svg",
    "scribe/1.2.3/notices/OFL-Inter.txt",
    "scribe/1.2.3/notices/SLINT.md",
    "scribe/1.2.3/pkg/scribe_web_demo.js",
    "scribe/1.2.3/pkg/scribe_web_demo_bg.wasm",
    "scribe/1.2.3/pkg/snippets/x/inline0.js",
    "scribe/1.2.3/poster-dark.png",
    "scribe/1.2.3/poster-light.png",
    "scribe/1.2.3/demo.json",
    "scribe/latest.json",
  ]);
  for (const x of u.slice(0, -1)) assert.equal(x.cache, IMMUTABLE);
  assert.equal(u.at(-1).cache, LATEST_CACHE);
});

test("latest.json only when asked: never for a beta or an older line's patch", () => {
  const u = plan({ app: "scribe", version: "1.2.3", dir: fakePack() });
  assert.equal(u.length, 9);
  assert.ok(u.every((x) => x.key.startsWith("scribe/1.2.3/")));
});

test("a version that is there is left alone; a re-run still puts latest.json", () => {
  const dir = fakePack();
  assert.deepEqual(plan({ app: "scribe", version: "1.2.3", dir, exists: true }), []);
  const u = plan({ app: "scribe", version: "1.2.3", dir, exists: true, latest: "/tmp/latest.json" });
  assert.deepEqual(u.map((x) => x.key), ["scribe/latest.json"]);
});

test("content types", () => {
  assert.equal(contentType("a.wasm"), "application/wasm");
  assert.equal(contentType("a.js"), "text/javascript");
  assert.equal(contentType("a.json"), "application/json");
  assert.equal(contentType("a.png"), "image/png");
  assert.equal(contentType("a.svg"), "image/svg+xml");
  assert.equal(contentType("a.txt"), "text/plain");
  assert.equal(contentType("a.md"), "text/markdown");
  assert.throws(() => contentType("a.bin"));
});

test("bad input is refused", () => {
  const dir = fakePack();
  assert.throws(() => plan({ app: "Bad App", version: "1.2.3", dir, latest: "l" }));
  assert.throws(() => plan({ app: "scribe", version: "v1.2.3", dir, latest: "l" }));
  assert.throws(() => plan({ app: "scribe", version: "1.2", dir, latest: "l" }));
});

test("latest.json points at the version folder", () => {
  const body = JSON.parse(latestBody({ app: "scribe", version: "1.2.3", demo: { name: "d" } }));
  assert.deepEqual(body, { version: "1.2.3", path: "scribe/1.2.3/", demo: { name: "d" } });
});

test("the AWS CLI command lines", () => {
  assert.deepEqual(headArgs({ endpoint: ENDPOINT, bucket: "b", key: "a/1.0.0/demo.json" }), [
    "s3api", "head-object", "--endpoint-url", ENDPOINT, "--bucket", "b", "--key", "a/1.0.0/demo.json",
  ]);
  const upload = { key: "a/1.0.0/pkg/x.wasm", file: "/p/x.wasm", type: "application/wasm", cache: IMMUTABLE };
  assert.deepEqual(putArgs({ endpoint: ENDPOINT, bucket: "b", upload }), [
    "s3api", "put-object", "--endpoint-url", ENDPOINT, "--bucket", "b", "--key", "a/1.0.0/pkg/x.wasm",
    "--body", "/p/x.wasm", "--content-type", "application/wasm", "--cache-control", IMMUTABLE,
  ]);
});

test("only a 404 from head-object means the version is free", () => {
  assert.ok(is404("\nAn error occurred (404) when calling the HeadObject operation: Not Found"));
  assert.ok(!is404("An error occurred (403) when calling the HeadObject operation: Forbidden"));
  assert.ok(!is404("Unable to locate credentials"));
  assert.ok(!is404("Could not connect to the endpoint URL"));
  assert.ok(!is404(""));
});

test("the endpoint and the environment the AWS CLI runs in", () => {
  assert.equal(endpointFor(ACCOUNT), ENDPOINT);
  assert.throws(() => endpointFor("not-an-account"));
  const { endpoint, env } = s3Env({
    R2_ACCESS_KEY_ID: "id",
    R2_SECRET_ACCESS_KEY: "secret",
    CLOUDFLARE_ACCOUNT_ID: ACCOUNT,
    CLOUDFLARE_API_TOKEN: "must-not-pass",
    PATH: "/bin",
  });
  assert.equal(endpoint, ENDPOINT);
  assert.equal(env.AWS_ACCESS_KEY_ID, "id");
  assert.equal(env.AWS_SECRET_ACCESS_KEY, "secret");
  assert.equal(env.AWS_DEFAULT_REGION, "auto");
  assert.equal(env.AWS_REQUEST_CHECKSUM_CALCULATION, "when_required");
  assert.equal(env.AWS_RESPONSE_CHECKSUM_VALIDATION, "when_required");
  assert.ok(!("CLOUDFLARE_API_TOKEN" in env));
  for (const k of ["R2_ACCESS_KEY_ID", "R2_SECRET_ACCESS_KEY", "CLOUDFLARE_ACCOUNT_ID"]) {
    const full = { R2_ACCESS_KEY_ID: "a", R2_SECRET_ACCESS_KEY: "b", CLOUDFLARE_ACCOUNT_ID: ACCOUNT };
    delete full[k];
    assert.throws(() => s3Env(full), new RegExp(k));
  }
});
