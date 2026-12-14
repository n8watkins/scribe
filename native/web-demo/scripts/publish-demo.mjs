// Publishes a packed web demo (package-demo.mjs) to the R2 bucket every
// desktop app's demo goes to (docs/WEB-DEMO.md; the same script as Pulse's
// apps/pulse-web-demo/scripts/publish-demo.mjs and Traybay's, but for
// `--latest`, which those can take over):
//
//   node scripts/publish-demo.mjs --app scribe --version 0.20.0 \
//     --dir <pack folder> --bucket n8builds-demos [--latest] [--dry-run]
//
//   <app>/<version>/<pack files>   immutable: a version is never overwritten
//   <app>/latest.json              { version, path, demo }, uploaded last,
//                                  and only with --latest: the release job
//                                  passes it for the newest stable tag, never
//                                  for a beta or an older line's patch
//
// A version folder that is already there is left as it is; with --latest
// the run still puts latest.json, so re-running a release job whose upload
// finished but whose latest.json did not completes it.
//
// The script is app-agnostic on purpose: another app's release job copies it
// and the workflow job and changes only --app. --dry-run prints each key,
// content type and cache header and calls nothing.
//
// It uses R2's S3-compatible API through the AWS CLI (on GitHub's ubuntu
// runners; AWS_BIN overrides the command), because a token limited to one
// bucket is an object-level token, and those work only with the S3 API, not
// with the REST API wrangler uses. A real run needs R2_ACCESS_KEY_ID,
// R2_SECRET_ACCESS_KEY and CLOUDFLARE_ACCOUNT_ID in the environment.
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, relative, sep } from "node:path";
import { fileURLToPath } from "node:url";

export const IMMUTABLE = "public, max-age=31536000, immutable";
export const LATEST_CACHE = "public, max-age=300";

const TYPES = {
  ".wasm": "application/wasm",
  ".js": "text/javascript",
  ".mjs": "text/javascript",
  ".json": "application/json",
  ".png": "image/png",
  ".svg": "image/svg+xml",
  ".txt": "text/plain",
  ".md": "text/markdown",
};

export function contentType(file) {
  const dot = file.lastIndexOf(".");
  const type = dot < 0 ? undefined : TYPES[file.slice(dot).toLowerCase()];
  if (!type) throw new Error(`no content type for ${file}: add its extension to TYPES`);
  return type;
}

function walk(dir) {
  return readdirSync(dir, { withFileTypes: true }).flatMap((e) =>
    e.isDirectory() ? walk(join(dir, e.name)) : [join(dir, e.name)],
  );
}

/**
 * The uploads, in the order they run: every versioned file (demo.json
 * last among them, as the marker that the version is complete), then
 * latest.json. `latest` is the file latest.json is read from; without it
 * latest.json is left alone. `exists`: the version is already there, so
 * only latest.json (if any) is put.
 */
export function plan({ app, version, dir, latest, exists = false }) {
  if (!/^[a-z][a-z0-9-]*$/.test(app)) throw new Error(`bad app name: ${app}`);
  if (!/^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$/.test(version)) throw new Error(`bad version: ${version}`);
  const rel = walk(dir).map((f) => relative(dir, f).split(sep).join("/")).sort();
  if (!rel.includes("demo.json")) throw new Error(`no demo.json in ${dir}`);
  const ordered = [...rel.filter((f) => f !== "demo.json"), "demo.json"];
  const uploads = exists
    ? []
    : ordered.map((f) => ({
        key: `${app}/${version}/${f}`,
        file: join(dir, ...f.split("/")),
        type: contentType(f),
        cache: IMMUTABLE,
      }));
  if (latest) {
    uploads.push({ key: `${app}/latest.json`, file: latest, type: "application/json", cache: LATEST_CACHE });
  }
  return uploads;
}

/** The body of latest.json. */
export function latestBody({ app, version, demo }) {
  return `${JSON.stringify({ version, path: `${app}/${version}/`, demo }, null, 2)}\n`;
}

/** R2's S3-compatible endpoint for an account. */
export function endpointFor(accountId) {
  if (!/^[0-9a-f]{32}$/i.test(accountId)) throw new Error("CLOUDFLARE_ACCOUNT_ID is not a 32-character account id");
  return `https://${accountId}.r2.cloudflarestorage.com`;
}

/** The AWS CLI's `head-object` arguments for a key. */
export function headArgs({ endpoint, bucket, key }) {
  return ["s3api", "head-object", "--endpoint-url", endpoint, "--bucket", bucket, "--key", key];
}

/** The AWS CLI's `put-object` arguments for one upload. */
export function putArgs({ endpoint, bucket, upload }) {
  return [
    "s3api", "put-object", "--endpoint-url", endpoint, "--bucket", bucket, "--key", upload.key,
    "--body", upload.file, "--content-type", upload.type, "--cache-control", upload.cache,
  ];
}

/** True for the AWS CLI's "404 Not Found" from head-object, and nothing else. */
export function is404(stderr) {
  return /\(404\) when calling the HeadObject operation/.test(stderr);
}

/**
 * The environment the AWS CLI runs in: the R2 key pair as AWS credentials,
 * region `auto` (R2 ignores it), no pager, and checksums only when an
 * operation requires them (recent CLI versions add a CRC checksum trailer to
 * every upload by default, which R2 does not document support for).
 */
export function s3Env(env) {
  for (const k of ["R2_ACCESS_KEY_ID", "R2_SECRET_ACCESS_KEY", "CLOUDFLARE_ACCOUNT_ID"]) {
    if (!env[k]) throw new Error(`${k} is not set`);
  }
  return {
    endpoint: endpointFor(env.CLOUDFLARE_ACCOUNT_ID),
    env: {
      PATH: env.PATH,
      HOME: env.HOME,
      AWS_ACCESS_KEY_ID: env.R2_ACCESS_KEY_ID,
      AWS_SECRET_ACCESS_KEY: env.R2_SECRET_ACCESS_KEY,
      AWS_DEFAULT_REGION: "auto",
      AWS_PAGER: "",
      AWS_REQUEST_CHECKSUM_CALCULATION: "when_required",
      AWS_RESPONSE_CHECKSUM_VALIDATION: "when_required",
    },
  };
}

function parse(argv) {
  const o = { dryRun: false, latest: false };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === "--dry-run") o.dryRun = true;
    else if (a === "--latest") o.latest = true;
    else if (["--app", "--version", "--dir", "--bucket"].includes(a)) o[a.slice(2)] = argv[++i];
    else throw new Error(`unknown argument: ${a}`);
  }
  for (const k of ["app", "version", "dir", "bucket"]) if (!o[k]) throw new Error(`missing --${k}`);
  o.version = o.version.replace(/^v/, "");
  return o;
}

function main() {
  const o = parse(process.argv.slice(2));
  const demo = JSON.parse(readFileSync(join(o.dir, "demo.json"), "utf8"));
  // A tag that does not match the version the pack was built from is a
  // mistake, not something to publish under the wrong number.
  if (demo.version !== o.version) {
    throw new Error(`demo.json says version ${demo.version}, but the tag says ${o.version}`);
  }
  let latest;
  if (o.latest) {
    latest = join(mkdtempSync(join(tmpdir(), "publish-demo-")), "latest.json");
    writeFileSync(latest, latestBody({ app: o.app, version: o.version, demo }));
  }

  if (o.dryRun) {
    const uploads = plan({ app: o.app, version: o.version, dir: o.dir, latest });
    console.log(`dry run: ${uploads.length} uploads to ${o.bucket}`);
    for (const u of uploads) console.log(`${u.key}\t${u.type}\t${u.cache}`);
    return;
  }

  const { env, endpoint } = s3Env(process.env);
  const aws = process.env.AWS_BIN ?? "aws";
  const marker = `${o.app}/${o.version}/demo.json`;
  // Versions are immutable: a marker that is there keeps the folder as it
  // is. Anything but a clear 404 stops, so a 403 or a network error never
  // reads as "free".
  let exists = true;
  try {
    execFileSync(aws, headArgs({ endpoint, bucket: o.bucket, key: marker }), {
      env,
      stdio: ["ignore", "ignore", "pipe"],
    });
  } catch (e) {
    const err = `${e.stderr ?? ""}${e.stdout ?? ""}`;
    if (is404(err)) exists = false;
    else throw new Error(`could not check ${marker}:\n${err || e.message}`);
  }
  if (exists) console.log(`${marker} is already there: the version folder is left as it is`);
  const uploads = plan({ app: o.app, version: o.version, dir: o.dir, latest, exists });
  if (uploads.length === 0) console.log("nothing to put (no --latest)");

  for (const u of uploads) {
    console.log(`put ${u.key} (${u.type})`);
    execFileSync(aws, putArgs({ endpoint, bucket: o.bucket, upload: u }), {
      env,
      stdio: ["ignore", "ignore", "inherit"],
    });
  }
  console.log(`published ${o.app} ${o.version}`);
}

if (process.argv[1] === fileURLToPath(import.meta.url)) main();
