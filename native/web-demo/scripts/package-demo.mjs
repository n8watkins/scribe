// Packs the built web demo (after ./build-web-demo.sh) for Scribe's build
// page, into the folder named on the command line (default `dist`). The
// layout is Pulse's (apps/pulse-web-demo/scripts/package-demo.mjs), so the
// website's loader reads every app's demo the same way:
//
//   pkg/                         the wasm (after wasm-opt -Oz) and its JS glue
//   poster-light.png, -dark.png  the window as the demo draws it (Daylight
//                                and Midnight), shown until the demo runs and
//                                when it cannot
//   demo.json                    version, sizes, functions, scenes, themes
//   notices/                     Slint's attribution note and badges, the
//                                font licenses
//
// The posters come from the folder DEMO_POSTERS names (`poster-light.png`
// and `poster-dark.png`, which the browser test takes of this build, test/
// demo.test.mjs with DEMO_PICTURES); without it, Home's golden pictures
// stand in, and demo.json says so.
//
// It publishes nothing itself: the release workflow uploads the folder as a
// workflow artifact, and its publish job sends that to R2 with
// scripts/publish-demo.mjs (docs/WEB-DEMO.md).
import { createHash } from "node:crypto";
import { cpSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { brotliCompressSync, constants, gzipSync } from "node:zlib";

const DEMO = fileURLToPath(new URL("..", import.meta.url));
const NATIVE = join(DEMO, "..");
const ROOT = join(NATIVE, "..");
const out = resolve(process.argv[2] ?? "dist");
// The build to pack: www/pkg, or the folder DEMO_PKG names.
const pkg = resolve(process.env.DEMO_PKG ?? join(DEMO, "www", "pkg"));
const posters = process.env.DEMO_POSTERS ? resolve(process.env.DEMO_POSTERS) : null;

/** Scribe's version: the engine crate's, which release-kit keeps equal to the app's. */
function scribeVersion() {
  const text = readFileSync(join(ROOT, "crates", "scribe-core", "Cargo.toml"), "utf8");
  const section = text.split(/^\[/m).find((s) => s.startsWith("package]"));
  const m = section?.match(/^version\s*=\s*"([^"]+)"/m);
  if (!m) throw new Error("no [package] version in crates/scribe-core/Cargo.toml");
  return m[1];
}

/** A crate's version in a Cargo.lock. */
function locked(lock, name) {
  const m = readFileSync(lock, "utf8").match(new RegExp(`\\[\\[package\\]\\]\\nname = "${name}"\\nversion = "([^"]+)"`));
  if (!m) throw new Error(`no ${name} in ${lock}`);
  return m[1];
}

function files(dir) {
  return readdirSync(dir, { withFileTypes: true }).flatMap((e) =>
    e.isDirectory() ? files(join(dir, e.name)) : [join(dir, e.name)],
  );
}

if (!statSync(join(pkg, "scribe_web_demo_bg.wasm"), { throwIfNoEntry: false })) {
  throw new Error("no www/pkg: run ./build-web-demo.sh first");
}

// The demo is the app's window on the app's Slint: a release never packs
// one built on another version.
const slint = locked(join(DEMO, "Cargo.lock"), "slint");
const appSlint = locked(join(NATIVE, "Cargo.lock"), "slint");
if (slint !== appSlint) throw new Error(`the demo has Slint ${slint}, the native shell ${appSlint}`);

rmSync(out, { recursive: true, force: true });
mkdirSync(join(out, "notices"), { recursive: true });
// The build, without the page's own stand-in poster.
cpSync(pkg, join(out, "pkg"), { recursive: true, filter: (src) => !src.endsWith("poster.png") });

// The posters.
let posterSource;
if (posters) {
  for (const look of ["light", "dark"]) {
    const file = join(posters, `poster-${look}.png`);
    if (!existsSync(file)) throw new Error(`no ${file}`);
    cpSync(file, join(out, `poster-${look}.png`));
  }
  posterSource = "the demo's own pictures of this build (test/demo.test.mjs, Home in Daylight and Midnight)";
} else {
  cpSync(join(NATIVE, "tests", "home-goldens", "default-daylight.png"), join(out, "poster-light.png"));
  cpSync(join(NATIVE, "tests", "home-goldens", "default-midnight.png"), join(out, "poster-dark.png"));
  posterSource = "native/tests/home-goldens/default-*.png (no DEMO_POSTERS: not a release pack)";
}

// Notices.
const fonts = join(NATIVE, "gallery", "fonts");
cpSync(join(fonts, "OFL.txt"), join(out, "notices", "OFL-Inter.txt"));
cpSync(join(fonts, "DejaVu-LICENSE.txt"), join(out, "notices", "LICENSE-DejaVu.txt"));
for (const look of ["light", "dark"]) {
  // Slint's badge files, unchanged (CC-BY-ND-4.0): scale them, never edit.
  const name = `MadeWithSlint-logo-${look}.svg`;
  cpSync(join(ROOT, "docs", "media", "slint", name), join(out, "notices", name));
}
writeFileSync(
  join(out, "notices", "SLINT.md"),
  `# Made with Slint

This demo is Scribe's native Windows window built with [Slint](https://slint.dev) ${slint}, compiled to WebAssembly and run on sample data.
Scribe uses Slint under the Slint Royalty-free Desktop, Mobile, and Web Applications License v2.0 (<https://slint.dev/terms-and-conditions#royalty-free>, and \`LICENSES/LicenseRef-Slint-Royalty-free-2.0.md\` in Slint ${slint}).
The license calls a program "designed to run in the sandbox environment provided by a web browser" a Web Application, and grants its use "as part of a Desktop, Mobile, or Web Application".
Its attribution condition (section 2, option b) asks for the Slint attribution badge on a public webpage, "in such a way that it can be easily found by any visitor to that page": show it near the demo, linked to <https://slint.dev>.
The badge files here are Slint's own, unchanged (\`MadeWithSlint-logo-light.svg\` and \`MadeWithSlint-logo-dark.svg\`, from <https://github.com/slint-ui/slint/tree/master/logo>), licensed CC-BY-ND-4.0: scale them, but do not change their colors, aspect ratio or anything else.
The demo exposes only Scribe's own functions to the page (\`set_scene\`, \`reset\`, \`dictate\`, \`set_theme\`), never Slint's API (section 3).

The demo embeds the Inter typeface (The Inter Project Authors), under the SIL Open Font License 1.1 (\`OFL-Inter.txt\`), and DejaVu Sans Mono Bold, under the DejaVu fonts license (\`LICENSE-DejaVu.txt\`).
`,
);

// demo.json.
const sizes = files(join(out, "pkg"))
  .sort()
  .map((file) => {
    const body = readFileSync(file);
    return {
      path: relative(out, file),
      bytes: body.length,
      gzip: gzipSync(body, { level: 9 }).length,
      brotli: brotliCompressSync(body, { params: { [constants.BROTLI_PARAM_QUALITY]: 11 } }).length,
      sha256: createHash("sha256").update(body).digest("hex"),
    };
  });
const scenes = JSON.parse(readFileSync(join(DEMO, "scenes.json"), "utf8")).scenes.map(({ id, title }) => ({ id, title }));
const demo = {
  name: "Scribe web demo",
  version: scribeVersion(),
  commit: process.env.GITHUB_SHA ?? null,
  slint,
  entry: "pkg/scribe_web_demo.js",
  // The window, and the pill on a canvas of its own (www/index.html is the
  // reference page: the pill's canvas sits in a box the demo shows and
  // sizes, at the pill's real size, outside the window as on Windows, where
  // it floats near the screen's bottom; it is at most 320 by 150).
  canvas: { id: "canvas", width: 1120, height: 760 },
  pill: { box: "pill", canvas: "pill-canvas", maxWidth: 320, maxHeight: 150 },
  // `default` (init) starts the demo; `start` is the same, and a second
  // call does nothing.
  exports: ["default (init)", "start", "set_scene", "reset", "dictate", "set_theme"],
  scenes,
  looks: ["midnight", "ocean", "slate", "emerald", "violet", "daylight"],
  // The canvas's `data-` attributes.
  data: ["ready", "failed", "scene", "page", "theme", "dictation", "dictations", "history", "history-records", "history-first", "live-words", "live-words-plan", "live-words-seen", "live-words-at-stop", "pill", "pill-fits", "pill-fits-at-stop"],
  events: ["scribe-demo-ready", "scribe-demo-error"],
  poster: { light: "poster-light.png", dark: "poster-dark.png", source: posterSource },
  notices: [
    "notices/SLINT.md",
    "notices/OFL-Inter.txt",
    "notices/LICENSE-DejaVu.txt",
    "notices/MadeWithSlint-logo-light.svg",
    "notices/MadeWithSlint-logo-dark.svg",
  ],
  files: sizes,
};
writeFileSync(join(out, "demo.json"), `${JSON.stringify(demo, null, 2)}\n`);
for (const f of sizes) console.log(`${f.path}: ${f.bytes} bytes, ${f.gzip} gzip, ${f.brotli} brotli`);
console.log(`demo.json: Scribe ${demo.version}, Slint ${slint}, ${scenes.length} scenes, posters from ${posterSource}`);
