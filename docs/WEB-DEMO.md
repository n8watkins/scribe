# The web demo

The demo on Scribe's build page at n8builds.dev is Scribe's real native Windows window, compiled to WebAssembly and run in the browser on sample data.
It is built from this repository's source in `native/web-demo` at every release, so it cannot drift from the app the way a hand-made copy would.
It is a demo, never a product: nothing in it records, transcribes, reads or writes a file, or reaches the network.

## What it is

- **The window's real Slint.**
  `native/web-demo/ui/demo.slint` re-exports the shell's own `native/ui/shell.slint` and adds only the two bundled fonts the golden pictures draw in (a browser has no Segoe UI).
  No `.slint` file is copied or forked.
- **The pages' real Rust.**
  `native/web-demo/src/lib.rs` compiles the shell's own modules by path: each shown page's controller, model, `show.rs` and fixture engine (`native/src/pages/<page>.rs` and its folder), the sidebar's pages (`nav.rs`), the settings search, the error wording, and the pill's state and waveform (`pill.rs`, `wave.rs`).
- **The engine's real types.**
  `native/web-demo/engine` is a crate named `scribe_core`, as the shell's code names the engine.
  The engine files that are free of its runtime (settings, transcripts, models, the app state, stats, text replacements) are compiled whole from `crates/scribe-core/src`.
  The event payload types, which live in the runtime's files, are taken out of them by name at every build (`engine/build.rs`); a type that is renamed or gone fails the build.
  The engine itself is not there: `Core` is a type with no value, and each page's adapter onto the real engine (`impl <Page>Engine for Core<Page>`) has one `#[cfg(not(target_arch = "wasm32"))]` line.
- **The sample data** runs on the pages' own fixture engines, the ones the shell's proofs and golden pictures run on.
  Their data stays as the goldens need it; the demo loads its own on top (`src/data.rs`), written for a public page: no test wording, the notes' summaries from a real local AI model's name, and one set of settings on every page.
  Every number agrees across pages: Home counts the custom words and replacements Words lists, and its words and dictations today are the history's, which is one day's; each scripted dictation adds one to both.
- **The scripted dictation** sends the engine's own events (`CoreEvent`) in the order the engine sends them: the state goes to Recording, the microphone level ticks, the live words grow, then Transcribing, then the transcript, which is added to the sample history, then Ready and Idle.
  The open page and the pill follow those events through their own code, as they do on Windows.

What the demo writes itself, in place of what is bound to Windows or the real engine:

| Demo file | Stands in for | Why |
| --- | --- | --- |
| `src/frame.rs` | `native/src/window.rs` | `window.rs` holds the real engine, Win32 placement, the tray and focus. The demo's frame binds each page the way `window.rs` does, and mirrors its small helpers: the page kinds, the sidebar's icons, the theme by name, the custom colors, the dialogs. |
| `src/pill_canvas.rs` | `native/src/pill_window.rs` | On Windows the pill is a tool window placed on the screen and dragged; here it is a second canvas the page places. It mirrors `refresh`, `write`, `run_bars`, `grow` and the click. |
| `src/sample.rs` | the engine and its event bus | The sample engines and the scripted dictation. |
| `src/data.rs` | the user's settings, words and history | The demo's data, loaded into the sample engines, and History's engine with the demo's note summaries. |

The shell itself changed only in ways that leave the Windows app as it was:

- `native/src/jobs.rs`: where a page's engine calls run.
  In the app it is exactly `std::thread::Builder` with the thread's name, as before; a browser has no threads, so in the demo a page's queue is drained on the event loop.
- `native/src/clock.rs`: `std::time::Instant` in the app, the browser's clock in the demo.
- `FixtureHistory::add`, `set_transcripts` and `transcripts`, so the demo loads its own history and the scripted dictation's transcript lands in History.
- The one `cfg` line above each page's real engine adapter.
- `pages::history::show::bind_with`: `bind` with a call after each change is drawn; the app's `bind` passes nothing, and the demo notes what History's page shows for its tests.

## Pages

In the demo: Home, History, Stats, Dictation, Words, Models & language, Hotkeys, Appearance and General.

Left out of the sidebar and the settings search:

| Page | Why |
| --- | --- |
| Timeline | It listens to the room all day, and it is still being built. |
| Listening | It sets up that listening, and it is still being built. |
| Transcribe a file | It opens files from the visitor's computer. |
| Microphone | It records from a microphone and plays a test clip; its fixtures wait on threads. |
| Local AI | It reaches a model server on the network. |
| GitHub backup | It signs in to GitHub and reaches the network. |
| Assistants | It connects other programs on the visitor's computer. |
| Your data | It opens, exports and clears the user's folders and files. |
| About | Its release notes, update check and diagnostics come from the network and the PC. |
| Developer | A developer-only page. |

Controls on the pages in the demo act on the sample engines and show their sample state: a model "download" is the fixture's, never a real one; History offers no Play, since the demo keeps no recordings; a note's summary is written by the demo, not by a model; the Stats page and Home's map show an invented year that ends on the history's day; the title bar's close, move and minimize do nothing; Appearance's window size presets do not resize the canvas; the pill's Copy shows "Copied" without touching the clipboard.

## Build and run

Needs the `wasm32-unknown-unknown` Rust target, the `wasm-bindgen` CLI at the version in `native/web-demo/Cargo.lock`, and `wasm-opt` from binaryen.

```sh
cd native/web-demo
./build-web-demo.sh          # www/pkg: the wasm and its JS glue
npm ci
npx playwright install chromium
npm test                     # headless Chromium; DEMO_PICTURES=<dir> keeps pictures
node scripts/package-demo.mjs dist   # the pack, as a release makes it
```

Serve `native/web-demo/www` with any static server to try it; `www/index.html` is the reference page, with the scenes and themes as buttons.
Its plain grey buttons are there for testing only: the build page at n8builds.dev supplies its own controls and calls the same functions.
The reference page puts the pill at its real size centered below the window, never over it, since on Windows the pill floats near the screen's bottom outside the window; the website places it the same way, with room for its tallest size (320 by 150).

The page talks to the demo through its functions (`start`, which loading the module already runs and which does nothing a second time, then `set_scene`, `reset`, `dictate`, `set_theme`), the canvas's `data-` attributes (`ready`, `failed`, `scene`, `page`, `theme`, `dictation`, `dictations`, `history`, `history-records`, `history-first`, `live-words`, `live-words-plan`, `live-words-seen`, `live-words-at-stop`, `pill`, `pill-fits`, `pill-fits-at-stop`) and two events (`scribe-demo-ready`, `scribe-demo-error`).
No Slint API reaches the page.

The CI workflow `.github/workflows/web-demo.yml` builds and tests it on every pull request that changes `native/` or the engine, nightly on main and on a release tag, and attaches the pack and the pictures to the run.

## The pack

`scripts/package-demo.mjs` writes the layout Pulse's demo uses, so the website's loader reads every app's demo the same way:

```text
pkg/scribe_web_demo.js           the JS glue
pkg/scribe_web_demo_bg.wasm      the wasm, after wasm-opt -Oz
pkg/snippets/...                 the demo's inline JS
poster-light.png, poster-dark.png  the window as the demo draws it (Daylight, Midnight)
demo.json                        version, commit, Slint, scenes, themes, data, events, file sizes and hashes
notices/SLINT.md                 the Slint license note
notices/MadeWithSlint-logo-*.svg Slint's badges, unchanged
notices/OFL-Inter.txt, LICENSE-DejaVu.txt  the bundled fonts' licenses
```

On a release tag (`v*`), the workflow's `publish` job uploads the pack to the R2 bucket `n8builds-demos` as `scribe/<version>/<pack files>`, served at `https://demos.n8builds.dev/`.
A version folder that is already there is left as it is, never overwritten.
`scribe/latest.json` (`{ version, path, demo }`) moves only when the tag is the newest stable one (`.github/scripts/beta/stable-latest.mjs` against the published, non-prerelease releases, as `release.yml` decides GitHub's "latest"): never for a beta or release candidate, and never for a patch on an older line from a `release/*` branch.
A re-run of the job puts `latest.json` again even when the version folder is already there, so a run that stopped between the two completes.
It uses R2's S3 API (`scripts/publish-demo.mjs`, Pulse's script with `--latest` added) with the secrets `R2_ACCESS_KEY_ID`, `R2_SECRET_ACCESS_KEY` and `CLOUDFLARE_ACCOUNT_ID` of the GitHub environment `demo-publish`, where the owner approves each run.

The job is off until the owner switches it on, so a release tag before then neither creates an unprotected `demo-publish` environment nor turns the release run red.
To switch it on, the owner:

1. creates the environment `demo-publish`, with himself as required reviewer and a deployment tag rule `v*`;
2. adds the three secrets to it;
3. sets the repository variable `DEMO_PUBLISH` to `true` (Settings, Secrets and variables, Actions, Variables).

Until the variable is `true` the job is skipped; the pack is still built, tested and kept with each run.

## Slint's license

Scribe uses Slint under the Slint Royalty-free Desktop, Mobile, and Web Applications License v2.0 (`LICENSES/LicenseRef-Slint-Royalty-free-2.0.md` in Slint 1.19.1, and <https://slint.dev/terms-and-conditions#royalty-free>).
It defines a Web Application as "a computer program that is designed to run in the sandbox environment provided by a web browser", and grants use "as part of a Desktop, Mobile, or Web Application".
Its attribution option (b) is the Slint badge "on a public webpage ... in such a way that it can be easily found by any visitor to that page", so the build page shows the badge near the demo.
It does not permit an application "that exposes the APIs, in part or in total, of the Software", which is why the page gets only the demo's own functions.
`notices/SLINT.md` in the pack says the same for the website.
