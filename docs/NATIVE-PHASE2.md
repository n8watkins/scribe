# Replacing the framework's pieces (Phase 2)

> **History:** Phase 2 is done; what is left before the native app is the stable release is in [`NATIVE-PHASE4.md`](NATIVE-PHASE4.md).

Scribe is moving from a Tauri app to a native Slint app.
Phase 1 split the engine (`crates/scribe-core`) from the shell; `docs/CORE-SPLIT.md` is its record.
Phase 2 replaces each piece that Tauri still provides outside the windows with Scribe's own code, and ships every replacement in ordinary releases of today's Tauri app, so each one is proven on real installs before the Slint app depends on it.
Phase 3 builds the Slint app (never shipped), and Phase 4 is the switch, Windows first, which waits until the update bridge has worked once for real.
Phase 5 retires only the Windows web view build; macOS and Linux keep the Tauri app for good.
`docs/NATIVE-PHASE3.md` is the Phase 3 plan.

The pieces are the ones the owner's plan names: logging, the single-copy guard, start at sign-in, hotkeys, notifications and the self-updater.
The audit below adds two small ones the plan did not name, opening files and links and the relaunch after an update, and folds them into the notifications and updater steps.
Everything that belongs to a window (the webviews, the tray and its menu, the window events, the custom title bar, the pill) stays on Tauri until Phase 3, so Phase 2 cannot change how Scribe looks or how the pill behaves.

Each step has its own section under "The steps", written so that it can be handed to a fresh agent with this file and `docs/CORE-SPLIT.md` as its only instructions.
File and line references are to main at b8fec33 (after #176), so check the ones you rely on before you change code.

## What does not change

Behavior stays the same, as in Phase 1: same commands, events and payloads, same data folders, same installers.
On top of that, Phase 2 keeps every format another copy of Scribe, the installer or the user's system already relies on:

- the log folder, the log file names, their rotation and the line format, which diagnostics and the end-to-end jobs read;
- the single-copy guard's names and message format on each system, so a new copy and an old copy still recognize each other, and `Scribe toggle` reaches the running copy whichever version it is;
- the sign-in entry's name and place on each system, so the entry an older release wrote is still found, kept and repaired;
- the notification's sender (the app identifier on Windows), so notifications keep Scribe's name and icon and the user's notification settings for Scribe still apply;
- the update feed (`latest.json`; `latest-dev.json` while Scribe Dev existed), its URLs, the signing key installed copies trust, and the exact installer arguments the plugin uses, which the bundle bridge spike proved (`docs/BUNDLE-BRIDGE.md`).

The owner's standing decisions hold throughout: Windows first, with macOS and Linux built and tested on every change; "Minimize to tray" stays; the pill looks the same and never takes focus; Scribe keeps its custom title bar; existing installs update onto the Slint build with no manual step; the native build goes out on the beta channel first (`docs/BETA.md`); the publisher is `n8builds.dev`.
The beta channel replaced Scribe Dev as the place a build goes first on 2026-12-07, the owner's decision ("we're dropping dev, so we can drop dev and move to beta in the same release"; `docs/DEV_BUILDS.md`): a beta installs over the owner's real copy, which a separate app could not.
None of these is touched by Phase 2, which changes no window, but each step's checks keep them true.

## Where the new code lives

Three places, by what the code is:

| Where | What | Why there |
|---|---|---|
| `crates/scribe-core` | Policy: which update feed a flavor reads, when to check, whether to install, what to tell the user; the sign-in entry rules (`autostart.rs`, already there); the hotkey bindings (`hotkeys.rs`, already there). | It is the engine both shells run; a rule written once is the same in the Tauri app and the Slint app. |
| `crates/scribe-desktop` (new) | Mechanism with no window: the logger, the single-copy guard, writing the sign-in entry, the global hotkey service, notifications, opening files and links. | These run before the `Core` exists (the logger and the guard start in `main`) or hold process-wide state (a mutex, a hotkey thread). The engine must not reach them except through `Host`, and a crate the engine does not depend on makes that a compile error. Both shells use it. |
| `n8-update`, in a new public repo `n8watkins/native-kit` | The updater's mechanism: read a feed in the Tauri format, compare versions, download with progress and a stall limit, check the minisign signature, start the installer with the plugin's arguments, and the start-failure counter. | It is the one piece N8 Tray needs too, in the same form (see "Sharing with Pulse and N8 Tray"). |

`scribe-desktop` depends on `scribe-core` (for `Flavor`, `Paths` and the `global-hotkey` types), never the other way round, and has no Tauri or Slint dependency.
`TauriHost` (`app/src-tauri/src/tauri_host.rs`) keeps answering `Host`, and each step moves one group of its methods from a plugin call to a `scribe-desktop` call.
In Phase 3 the Slint shell's host makes the same calls, so the code it depends on is exactly the code today's users ran.

The rule for each piece: policy in the engine, mechanism in `scribe-desktop` or `n8-update`, wiring in the shell.

## The audit

Everything Scribe still takes from Tauri on main at b8fec33, and what happens to it.
"Stays" means it belongs to a window or to the build, and goes in Phase 3 or Phase 4 with the Windows Tauri build (macOS and Linux keep the Tauri shell for good).

### Rust plugins (`app/src-tauri/Cargo.toml`, registered in `lib.rs:268`-`:342`)

| Plugin (version in `Cargo.lock`) | What Scribe uses it for | Replacement | Step |
|---|---|---|---|
| `tauri-plugin-log` 2.10.2 | The global logger: Info, Debug for `app_lib` and `scribe_core`, 5 MB files, `KeepSome(5)`, local time, the log folder (file named after the product) and stdout (`lib.rs:300`-`:322`). | `scribe_desktop::logging`, writing the same files in the same format, started first in `run()`. | 1 `logging` |
| `tauri-plugin-single-instance` 2.5.5 | The second launch: `Scribe toggle` and the other remote commands, the sign-in launch while running, and focusing the main window (`lib.rs:271`-`:299`). | `scribe_desktop::instance`, with the plugin's names and message formats on all three systems. | 2 `instance` |
| `tauri-plugin-autostart` 2.7.0 (on `auto-launch` 0.6.0) | Writing, removing and reading the sign-in entry behind `Host::launch_at_login` and `set_launch_at_login` (`tauri_host.rs:140`-`:172`); on Windows the entry carries `--minimized`. | `scribe_desktop::autostart`, writing the same entry in the same place; the rules stay in `scribe_core::autostart`. | 3 `autostart` |
| `tauri-plugin-global-shortcut` 2.4.1 (on `global-hotkey` 0.8.0) | `Host::register_shortcut`, `unregister_shortcut`, `is_shortcut_registered` (`tauri_host.rs:122`-`:138`) and the press handler that calls `hotkeys::handle_shortcut` (`lib.rs:324`-`:337`). | `scribe_desktop::hotkeys`, a service on `global-hotkey` directly, with a thread of its own on Windows and Linux. | 4 `hotkeys` |
| `tauri-plugin-notification` 2.8.1 (on `notify-rust` 4.18.2) | `Host::notify` (`tauri_host.rs:112`-`:120`) and the webview's `sendNotification` (`App.tsx:96`-`:110`). | `scribe_desktop::notify` on `notify-rust` directly, with the plugin's sender rules; the webview asks through a command. | 5 `system` |
| `tauri-plugin-opener` 2.7.3 | `Host::open_path` and `open_url` (`tauri_host.rs:98`-`:110`), `open_release_page` (`commands/shell.rs:46`-`:57`), the webview's `openUrl` for model licenses (`views/Models.tsx:567`). | `scribe_desktop::open`; the webview asks through a command that opens only `https` links. | 5 `system` |
| `tauri-plugin-updater` 2.14.1 | The webview's `check()` and `downloadAndInstall()` (`App.tsx:391`-`:470`, `components/UpdatesPanel.tsx:72`-`:104`, `lib/updates.ts`), Windows only. | `n8-update` and `scribe_core::updates`; the webview shows the engine's update state. The plugin stays registered as a fallback until Phase 5 (see step 7). | 6 `update-core`, 7 `update-switch` |
| `tauri-plugin-process` 2.4.0 | The webview's `relaunch()` after an update (`App.tsx:461`, `UpdatesPanel.tsx:104`). | Not needed: the installer relaunches Scribe (`/R`), and the native updater exits through `Host::exit`. | 7 `update-switch` |

### Tauri itself

| API | Where | Fate |
|---|---|---|
| `tauri::Builder`, `.setup`, `.run`, `RunEvent::Exit`, `AppHandle::exit` | `lib.rs:268`-`:741`, `tauri_host.rs:94`-`:96` | Stays: it is the event loop the windows need. |
| `TrayIconBuilder`, the menu, `LaunchAtStartupItem` | `tray.rs` | Stays until Phase 3: the tray belongs to the event loop. Pulse and N8 Tray's native tray (`tray-icon` 0.27) is the Phase 3 reference. |
| `WebviewWindowBuilder::from_config`, window events (focus, `CloseRequested` with "Minimize to tray"), `set_title`, `hwnd()` for the title bar, `window_size.rs` | `lib.rs:241`-`:263`, `:546`-`:559`, `:586`-`:636`, `:747`-`:775` | Stays until Phase 3. |
| `generate_handler!`, `#[tauri::command]`, `tauri::State<'_, Core>`, `tauri::async_runtime::spawn_blocking` | `app/src-tauri/src/commands` | Stays: the webview's command bridge. Steps 5 to 7 add a few commands. |
| `tauri::plugin::Builder` (`platform_script`) | `lib.rs:213`-`:220` | Stays: it is a webview init script. |
| `app.path()` resolver, `app.config().identifier`, `package_info()` | `tauri_host.rs:31`-`:46`, `:158`-`:218`, `lib.rs:363`-`:364` | Stays as the startup check that `Paths` agrees with Tauri, and as the source of `Host::app_version()`. The Slint shell takes the version from its build (Phase 3). |
| `tauri::test` mock app | `app/src-tauri/tests` | Stays. |
| `tauri-build` | `app/src-tauri/build.rs` | Stays. |
| Tauri CLI: `tauri build`, `tauri bundle`, `tauri signer sign` | `release.yml`, `installer-upgrade.yml`, `native-installer.yml` | Stays through Phase 4: the bridge spike's route A packages the native exe with `tauri bundle`, and the signing step fits the native setup unchanged. |

### The webview's packages (`app/package.json`)

- `@tauri-apps/api` (`invoke`, `listen`, the window, `getName`, `getVersion`) stays until Phase 3.
- `@tauri-apps/plugin-notification` goes in step 5, `@tauri-apps/plugin-opener` in step 5, `@tauri-apps/plugin-updater` and `@tauri-apps/plugin-process` in step 7 (the updater package stays only if the fallback needs it from the webview; step 7 calls the fallback from Rust instead, so the package goes).
- `@tauri-apps/cli` stays (the bundler).

### Capabilities (`app/src-tauri/capabilities`)

- `default.json`: `notification:default` and `opener:default` go in step 5, `updater:default` and `process:default` in step 7.
  The window permissions (`core:window:*`) stay.
- `pill.json` stays as it is.

### Configs

| Setting | Where | Fate |
|---|---|---|
| `plugins.updater.pubkey` (minisign key ID `7578F9FB33B16926`) | `tauri.conf.json` | Copied into `scribe_core::updates` in step 6 as a constant, with a test that the two are equal while the plugin block exists and that the key ID never changes after it goes. |
| `plugins.updater.endpoints` | `tauri.conf.json` (stable), `tauri.dev-flavor.conf.json` (`latest-dev.json`) | `Flavor::update_feed()` in step 6, with a test against both configs. |
| `plugins.updater.windows.installMode` `quiet` | `tauri.conf.json` | The installer arguments in `n8-update` (`/S /UPDATE`, `/R /ARGS ...`), pinned by a test against the plugin's own forms. |
| The e2e build's dead endpoint (`https://127.0.0.1:9/...`) | `tauri.e2e.conf.json` | Step 6: builds with the `e2e-audio` feature never check for updates; the config stays for the plugin until Phase 5. |
| `bundle.*`, `createUpdaterArtifacts`, `installer-hooks.nsh`, `tauri.unsigned-build.conf.json`, the Linux and macOS overlays | `app/src-tauri` | Stays: packaging. The hooks gain the `bin` wipe in Phase 4 (bridge spike, "What this means for the real switch"). |
| `productName`, `mainBinaryName`, `identifier` | the two base configs | Unchanged; `the_install_identity_is_stable` (`lib.rs:784`) keeps pinning them. |

### What the audit found on the way

- The in-app update never runs `Core::shutdown()`: `tauri-plugin-updater` starts the installer and calls `std::process::exit(0)` (`updater.rs:1050` in 2.14.1) after its `on_before_exit` hook, which is only `cleanup_before_exit()` and sends no `RunEvent::Exit` (`tauri-2.12.7/src/app.rs:1128`-`:1140`).
  So the status file is not set idle, `~/.scribe/control.json` stays behind, and the speech helpers are left for the Windows job object and the installer hook to stop (the hook stops only `whisper-server.exe`).
  Step 7's updater stops the engine first, then starts the installer.
- On macOS and Linux the update check reads the stable feed even in Scribe Dev, and compares against the engine crate's version, not the app's (`update_check.rs:18`, `:36`, `:59`; known since Phase 1, `CORE-SPLIT.md` "Known issues after step 2").
  Step 6 reads the flavor's feed and `Host::app_version()`.
- The sign-in entry the plugin writes on Windows is unquoted, `C:\...\Scribe.exe --minimized` (`auto-launch-0.6.0/src/windows.rs:77`), which Windows resolves by guessing at the first space when the user folder has one.
  `autostart::classify` already accepts quoted and unquoted entries; step 3 writes a quoted one from then on, and leaves an existing unquoted one alone.
- The release signs updates without `--app-version` (`release.yml:284`), so the signature does not say which version it is for and a verifier cannot refuse an older signed setup offered as a newer one (bridge spike, "Findings outside the bridge itself").
  Step 6 adds it; the plugin does not check the field, so this changes nothing for installed copies.
- An MSI install that updates through the feed gets the NSIS setup and ends up with a second copy (bridge spike, same section).
  Step 7's updater does not auto-install over an MSI copy and links to the download instead.
- The JavaScript `notifyOutsideApp` asks for notification permission on every call (`App.tsx:100`-`:103`), which on desktop always answers granted; it disappears with the plugin in step 5.
- Two stale comments: `hotkeys.rs:315` says the hotkey runtime is "kept in Tauri's managed state", and `CORE-SPLIT.md`'s step 6 row still says "in review: #176" though #176 is merged.
  Step 0 fixes both.

## Sharing with Pulse and N8 Tray

Pulse (`~/projects/desktop/pulse`) and N8 Tray's native shell (`~/projects/desktop/n8tray/native`, with its OS layer in `n8tray/crates/n8tray-platform`) already have native code for some of these pieces.
What each has, and whether Scribe can use it as is:

| Piece | Pulse | N8 Tray | Fits Scribe as is? |
|---|---|---|---|
| Single-copy guard | `pulse-platform/src/single.rs`: named mutex plus show and quit events, Windows only. | `n8tray-platform/src/single.rs`: named mutex plus show, hide and exit events, Windows only; elsewhere every copy is the first. | No. Scribe forwards whole command lines (`Scribe toggle`), on all three systems, and must speak the Tauri plugin's formats so old and new copies meet. The mutex and event-thread patterns are good references. |
| Sign-in entry | `pulse-platform/src/autostart.rs`: the Run value, Windows only, quoted. | `n8tray-platform/src/autostart.rs`: the Run value, a Linux `.desktop` file and a macOS LaunchAgent, with a marker line. | No. Scribe must write exactly where and how `auto-launch` wrote, keep reading `StartupApproved`, and already has its own rules. The Linux and macOS writers are good references. |
| Global hotkey | `pulse-platform/src/hotkey.rs`: `RegisterHotKey` on a listener thread with its own key parser, Windows only. | none | No. Scribe's engine names the `global-hotkey` types everywhere. The listener-thread design is the model for step 4 on Windows. |
| Notifications | `apps/native/src/notice.rs`: the tray icon's own balloon. | none yet (`native/src/shell.rs:170` logs instead) | No. The balloon needs the tray's window, which is Tauri's in Phase 2. Scribe keeps `notify-rust`'s toast with its app identifier. |
| Logging | none (no log file) | `tracing` with `tracing-appender`; `n8tray-core/src/logging.rs` is a rate limiter | No. Scribe keeps its log format and names. |
| Self-updater | none (manual GitHub releases) | `n8tray-core/src/update.rs` reads the Tauri feed; installing is Tauri's plugin | Nothing to reuse yet, and the same job for both. |

So the only piece the apps share in the same form is the updater: a feed in the Tauri format, a minisign key built into the app, an NSIS setup started with the same arguments, and a safety net for a release that cannot start.
Scribe needs it first (Phase 2 ships it), and N8 Tray needs it for its own switch, which also moves installed Tauri copies onto a native build.

The owner choice was where shared parts live: inside N8 Tray's repo first and moved out when Scribe starts using them, or a new repo from the start.
**Decided 2026-11-30: a new public repo, `n8watkins/native-kit`, holding only `n8-update`, created when the first updater lane (step 6) starts.**
The first option's own trigger, Scribe starting to use the code, is exactly Phase 2.
A crate kept in one app's repo would version with that app's releases and pull its whole workspace into the other's builds.
A small repo with its own CI on Windows, macOS and Linux, consumed by tag (`git = "https://github.com/n8watkins/native-kit", tag = "v0.1.0"`; release-kit tags `vX.Y.Z`, and the version is `n8-update`'s), keeps the updater's history and tests in one place for both apps.
Everything else stays where it is: Scribe's pieces in `scribe-desktop`, because their compatibility rules are Scribe's own, and Pulse's and N8 Tray's in their repos.
A piece moves into the kit only when a second app needs it in the same form.
The two other options, building `n8-update` inside N8 Tray's repo or keeping it in Scribe's workspace until N8 Tray needs it, were not taken.

## Rules every step keeps

The rules of `docs/CORE-SPLIT.md` still apply, in particular: the app's version comes from `Host::app_version()`; folders a step writes into or deletes from come from `core.backend().dirs()`; same events and payloads; `try_state::<Core>()`, never `state::<Core>()`; synchronous commands stay synchronous; never call the host while holding an engine lock; `Host::register_shortcut` is never called from the shell's main thread once its event loop runs; tests that build a Tauri mock app live in `app/src-tauri/tests/`.
Phase 2 adds these:

- **One piece per step, and the plugin goes in the same pull request as its replacement.**
  Two implementations of a process-wide thing (a global logger, the single-copy mutex, the hotkey event handler, which `global-hotkey` keeps in a process-wide static) must never run at once.
  The one exception is the updater plugin, kept as a fallback on purpose (step 7).
- **Byte-compatible with what is installed.**
  Every name, file format, registry value and message format the plugin used is written down in the step's section and pinned by a test that names the plugin's version and source line it was copied from.
  A step that changes one on purpose (only step 3's quoting) says so and tests that the old form is still read.
- **No new Tauri dependency anywhere**, and `crates/scribe-desktop/Cargo.toml` and `n8-update` name no `tauri` or `slint` crate (checked with `cargo tree -p scribe-desktop -e normal | grep -i tauri`).
  One name matches that grep and is not a Tauri crate: `tauri-winrt-notification`, the WinRT toast crate `notify-rust` uses on Windows (it is Tauri-maintained but depends on no Tauri crate), so the check is `grep -i tauri | grep -v tauri-winrt-notification`.
- **Tests run on all three systems.**
  The `scribe-desktop` tests run in the Windows backend job (`ci.yml`), the Linux job (`linux.yml`) and the macOS job (`macos.yml`).
  Tests that touch real system state use a test location (a registry key under `HKCU\Software\ScribeTest`, a temporary home, a test name for the mutex and the D-Bus name), never the real entry of an installed Scribe; the real places are exercised only by the end-to-end and installer jobs on throwaway runners.
- **No test touches the owner's PC.**
  Hands-on checks on the owner's Windows PC follow the `windows-testing` playbook.
  Until 2026-12-07 they ran on Scribe Dev, never on his stable install; since then a build reaches his PC only as a beta version, installed over his own copy through the beta channel once CI has passed (`docs/BETA.md`).
- **Windows-only code waits for Windows CI.**
  A Windows-target clippy does not work in WSL yet (`CORE-SPLIT.md`, "Checking Windows code locally"), so a step that changes Windows-only code is done only when the Windows backend job and the Windows end-to-end job pass.
- **The startup-order test follows the changes.**
  `lib.rs`'s startup-order and guard tests (`lib.rs:1068` onward) look for the plugin calls by text; each step updates them to the new calls and keeps the order they pin.

### Definition of done for every step

As `CORE-SPLIT.md`'s, plus:

- the step's plugin is gone from `app/src-tauri/Cargo.toml`, `lib.rs`, the capabilities and `app/package.json` (except the updater plugin in step 7), and `cargo tree -p app -e normal` no longer lists it;
- the step's compatibility tests pass on Windows, macOS and Linux CI;
- the Windows end-to-end job, the Linux and macOS install-and-launch jobs, the installer upgrade job (`installer-upgrade.yml`, which runs when the configs or hooks change; run it by hand otherwise) and the step's own new checks pass;
- the description says what a user of today's app could notice, and what the owner's try is (on a beta version since 2026-12-07, on Scribe Dev before).

## The steps

| Step | Lane | Replaces | Starts after | Runs alongside |
|---|---|---|---|---|
| 0 | `followups` | nothing (Phase 1 leftovers) | now | step 1 |
| 1 | `logging` | `tauri-plugin-log`; creates `scribe-desktop` | now | step 0, step 6 |
| 2 | `instance` | `tauri-plugin-single-instance` | 1 merged | 3, 4, 5, 6 |
| 3 | `autostart` | `tauri-plugin-autostart` | 1 merged | 2, 4, 5, 6 |
| 4 | `hotkeys` | `tauri-plugin-global-shortcut` | 1 merged | 2, 3, 5, 6 |
| 5 | `system` | `tauri-plugin-notification`, `tauri-plugin-opener` | 1 merged | 2, 3, 4, 6 |
| 6 | `update-core` | nothing yet: `n8-update`, `scribe_core::updates`, the update test job, the shadow check | now (its kit repo), 1 merged (its Scribe side) | 1 to 5 |
| 7 | `update-switch` | the updater and process plugins' job (the updater plugin stays as a fallback) | 5 and 6 merged | none |

**Merge order:** 0, 1, then 2, 3, 5, 4, then 6, then 7.
Steps 2 to 5 each own a different module of `scribe-desktop` and different methods of `TauriHost`, but all edit `app/src-tauri/src/lib.rs` (the plugin list and the startup tests), `app/src-tauri/Cargo.toml` and `Cargo.lock`, so they merge one at a time, each merging main into its branch first.
A lane whose `Cargo.lock` conflicts takes main's lock and lets Cargo redo its own change (`cargo check --locked` must then pass), never merging the lock by hand.
Hotkeys merge last of the four because they are the one replacement every dictation goes through, and the steps before them should already be on Scribe Dev.
Step 6 can be written alongside 2 to 5, since its Scribe files (`crates/scribe-core/src/updates.rs`, `update_check.rs`, `commands/shell.rs`, a new workflow) are its own, but it merges after them so its release carries the earlier replacements already tried.
Step 7 changes `App.tsx`, which step 5 also changes, and depends on step 5's notifications, so it comes last and runs alone.

### Which releases carry what

Until 2026-12-07 each step was published to Scribe Dev (`release.yml` with `flavor: dev`, `publish_dev: true`, from main) as soon as it was merged, and the owner tried it there first.
Since then (the owner's decision of 2026-12-07) a build goes out first as a beta version (`beta.yml`, `docs/BETA.md`), which the owner installs over his own copy, and a stable release follows his go word, given as his approval of the release run in GitHub (`docs/BETA.md`, "The owner's approval").
Stable releases go out only on the owner's word, and the grouping, decided 2026-11-30 (each release goes to the beta channel first, Scribe Dev before 2026-12-07), is:

1. **Release A:** steps 0 to 3 (logging, the single-copy guard, the sign-in entry).
   Low risk, and a failure in any of them leaves dictation working.
2. **Release B:** steps 4 and 5 (hotkeys, notifications and links).
   Hotkeys are the riskiest of the small pieces, so they ship in a release of their own scope.
3. **Release C:** step 6, the shadow updater.
   The plugin still installs; the native updater checks, downloads and verifies the same update in the background and logs the outcome.
   The C to D update is the first real-world run of the native download and signature check.
4. **Release D:** step 7, the native updater installs, with the plugin as a fallback.
   The D to E update is the first native install in the wild; from then on every update is one more.

As shipped: releases A, B and C went out together as v0.17.0 on 2026-12-07 (from `release/0.17`, steps 0 to 6, the native updater verifying only), and release D is v0.18.0 from main.

Phase 4 waits until the native updater (not the fallback) has installed at least two consecutive stable releases on the owner's PC, which the log shows (step 7), and one beta version installed over his real copy.
The gate named one Scribe Dev update until 2026-12-07, when the owner retired Scribe Dev for the beta channel.

### Step 0: `followups`

**Owns:** `crates/scribe-core/src/output.rs`, `crates/scribe-core/src/hotkeys.rs` (the comment at `:315` only), `docs/CORE-SPLIT.md`.

**Work:**

1. `paste_transcript_text` (`output.rs:398`) sends `scribe:output-started` before it checks `emit_events` (`:408`-`:414`), so a caller that asked for no events still gets one.
   Send it only when `emit_events` is set, as `finish_output` does (`:458`-`:480`); check the other two paths (`:495`, `:533`) and make all three agree.
   Add the `RecordingHost` test that pins it: with `emit_events` false, no `scribe:output-started` and no `scribe:output-failed`; with it true, exactly one of each as today.
2. `CORE-SPLIT.md`: step 6's row and the summary at `:10` say merged (#176), and the step 6 section's "it is in review as #176" becomes past tense.
3. The stale comment at `hotkeys.rs:315` ("kept in Tauri's managed state"): the `Core` holds it.

**Risk for today's users:** none noticeable; no window listens for `scribe:output-started` from a path that turns events off (check `App.tsx` and `PillApp.tsx` before relying on that).

**Done when:** the test passes on all three systems and "Definition of done for every step" holds.

### Step 1: `logging`

**Replaces:** `tauri-plugin-log`.

**Owns:** the new `crates/scribe-desktop` (its `Cargo.toml`, `src/lib.rs`, `src/logging.rs`), the workspace `Cargo.toml` only if it needs to (`crates/*` is already a member glob), `app/src-tauri/src/lib.rs` (the plugin registration and `run()`'s start), `app/src-tauri/Cargo.toml`, `Cargo.lock`, the three CI workflows' test commands if `--workspace` does not already cover the crate.

**The seam:** `scribe_desktop::logging::init(LogConfig) -> Result<LogGuard, LogError>`, called first in `run()`, before `install_panic_logger()` and before the Tauri builder.
`LogConfig` names the folder and the file name; the shell resolves them with `Paths::resolve(identifier, product_name)` and `Paths::log_dir()`, taking the identifier and product name from the context `tauri::generate_context!()` builds, created before the builder instead of inside `.build(..)` (the same values `TauriHost::new` checks at `tauri_host.rs:31`-`:44`).
`lib.rs` declares the modules steps 2 to 5 fill (`instance`, `autostart`, `hotkeys`, `notify`, `open`), empty, so their lanes do not edit the same `lib.rs` lines.

**Must match the plugin (2.10.2):**

- the folder: `Paths::log_dir()` (Tauri's `app_log_dir()`, already checked at startup);
- the file: `<product name>.log` (`Scribe.log`, `Scribe Dev.log`; `TargetKind::LogDir { file_name: None }` takes the app name, `tauri-plugin-log` `lib.rs:827`-`:835`);
- rotation at 5,000,000 bytes, keeping 5 files, the old file renamed `<name>_<YYYY-MM-DD>_<HH-MM-SS>.log` (`lib.rs:61`-`:62`, `:309`-`:319`), with the same collision suffix;
- the line format `[YYYY-MM-DD][HH:MM:SS][LEVEL][target] message` in local time, ending in a bare `\n` on every system (`timezone_strategy` replaces the default format of `lib.rs:464` with this one, level before target, at `lib.rs:515`-`:523`), and the same to stdout;
- levels: Info, Debug for `app_lib` and `scribe_core`.

Whether the lane writes the file itself or uses `fern` (the plugin's own base) is its choice; the rotation is the plugin's code either way, so it is written and tested here.
`diagnostics.rs:146` (`read_newest_log`) and `app/e2e/folder_mismatch.py` read these files and must keep working unchanged.

**What changes for users:** lines logged before Tauri's setup (the instance guard in step 2, a panic before setup) now reach the file; nothing else.

**Tests:**

- unit tests in `scribe-desktop` on a temporary folder: the file name per flavor, the line format against a sample line written by the plugin, rotation at the size limit, keeping exactly 5, the renamed file's pattern, a log folder that does not exist yet;
- a test that `diagnostics::read_newest_log` finds the newest file this logger writes;
- the Windows end-to-end job keeps passing (it copies `logs\*.log` and fails on a folder mismatch line, so it proves the folder);
- the Linux and macOS install-and-launch scripts keep reading the log.

**Risk for today's users:** a wrong folder or name makes "Open logs folder" and diagnostics show nothing, and the end-to-end jobs' log checks pass vacuously.
So the end-to-end job also asserts that the log file exists and contains "Scribe setup complete".

**Done when:** `tauri-plugin-log` is gone, the format tests pass on all three systems, the end-to-end job finds "Scribe setup complete" in `Scribe Dev.log`, and "Definition of done for every step" holds.

### Step 2: `instance`

**Replaces:** `tauri-plugin-single-instance`.

**Owns:** `crates/scribe-desktop/src/instance.rs` (and its platform files), the plugin registration and the second-launch handler in `app/src-tauri/src/lib.rs`, `app/src-tauri/Cargo.toml`, `Cargo.lock`, `app/e2e/windows/run.py` (the new second-launch checks).

**The seam:** `scribe_desktop::instance::acquire(identifier, on_second: impl Fn(SecondLaunch) + Send + 'static) -> Acquired`, called in `run()` right after the logger.
`Acquired::First(Guard)` is kept for the life of the process; `Acquired::Forwarded` means another copy got the command line, and `run()` returns at once, before Tauri builds anything.
`SecondLaunch { args, cwd }` arrives on the guard's own thread; the shell's handler keeps today's logic (`lib.rs:275`-`:298`): a remote command runs on the `Core` when it exists and is dropped with a log line before; a sign-in launch stays in the tray; anything else shows, unminimizes and focuses the main window, through the `AppHandle`, which the handler reaches through a cell filled in setup.

**Must match the plugin (2.5.5), so old and new copies meet:**

- Windows: the mutex `<identifier>-sim`, a hidden window of class `<identifier>-sic` named `<identifier>-siw`, and `WM_COPYDATA` with `dwData` = the plugin's NUL-separated tag, the data being the cwd then each argument, NUL-separated (`platform_impl/windows.rs:88`-`:160`, `:197`-`:215`); the receiver also accepts the legacy `|` form; the sender polls for the window (40 times 25 ms) and calls `AllowSetForegroundWindow` before sending, so the first copy may take the focus;
- Linux: the D-Bus name `<identifier>.SingleInstance`, the object path from it (dots to slashes, dashes to underscores), the interface `org.SingleInstance.DBus`, the method `ExecuteCallback(argv, cwd)` (`platform_impl/linux.rs:36`-`:110`);
- macOS: the socket `/tmp/<identifier with . and - as _>_si.sock`, cwd then `\0\0` then the arguments joined by `\0` (`platform_impl/macos.rs:63`-`:97`), and the stale-socket clean-up.

Scribe and Scribe Dev have different identifiers, so they never meet, as today.
Pulse's and N8 Tray's `single.rs` are the references for the Windows thread that owns the window; the protocol is the plugin's.

**Tests:**

- unit tests on every system with a test identifier: the first copy acquires, a second forwards its arguments and cwd exactly (spaces, quotes, non-ASCII, an empty argument), two copies starting at once end with one first copy;
- a compatibility test on each system that runs the plugin's sender code path against the new receiver, by building a tiny Tauri test binary with the plugin in `app/src-tauri/tests/` (the mock-app rule), or, if that is not practical, a byte-level test of the message against the plugin's source as quoted above;
- the Windows end-to-end job: with Scribe Dev running, `Scribe Dev.exe` again brings the main window forward; `Scribe Dev.exe toggle` starts a dictation the job then finishes; a second copy exits within a second and leaves one process;
- the Linux install-and-launch script: `scribe toggle` reaches the running copy over D-Bus.

**Risk for today's users:** a guard that fails open lets two copies run, fighting over the hotkeys, the database and the dictation-state port; one that fails closed makes Scribe never start.
So when the OS cannot answer (the mutex cannot be created, no session bus), the guard logs it and runs as the first copy, as the plugin does.

**Done when:** the plugin is gone, the second-launch checks pass on Windows and Linux CI, and "Definition of done for every step" holds.

### Step 3: `autostart`

**Replaces:** `tauri-plugin-autostart` (and `auto-launch`).

**Owns:** `crates/scribe-desktop/src/autostart.rs`, `TauriHost::launch_at_login` and `set_launch_at_login` and `autostart_plugin` (`tauri_host.rs:140`-`:172`), the plugin registration in `lib.rs`, `app/src-tauri/Cargo.toml`, `Cargo.lock`, and in `crates/scribe-core/src/autostart.rs` only its module comment and the registry write helpers if the lane moves them.

**The seam:** `scribe_desktop::autostart::{is_enabled, enable, disable}(&Entry)`, where `Entry` is the name (`Flavor::product_name()`), this exe, and the arguments (`SIGN_IN_FLAG` on Windows, none elsewhere).
The rules (`plan`, `classify`, `reconcile_at_launch`, `follow_windows_switch`) stay in `scribe_core::autostart` unchanged.

**Must match `auto-launch` 0.6.0 as the plugin drives it:**

- Windows: the value `<product name>` under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, and on enable the `StartupApproved\Run` value of the same name set to the 12-byte "on" value (`windows.rs:7`-`:12`, `:74`-`:95`); disable removes the Run value as the plugin does (read `windows.rs` for what it does to `StartupApproved` and do the same);
- Linux: `~/.config/autostart/<product name>.desktop` (the home folder, not `$XDG_CONFIG_HOME`, as the plugin did; or the AppImage path when Scribe runs from one, `tauri-plugin-autostart` `lib.rs:258`-`:262`), with the same keys;
- macOS: the LaunchAgent `~/Library/LaunchAgents/<product name>.plist` (the plugin's default launcher), the same plist body (`macos.rs:262`-`:305`).

The one intended difference: the Windows value is written quoted, `"<exe>" --minimized`, when Scribe writes it.
An existing unquoted entry is `Kind::Current` already (`autostart.rs:407`-`:421`) and is left as it is.

**Tests:**

- unit tests per system on a test location (a registry key under `HKCU\Software\ScribeTest`, a temporary autostart folder on Linux, a temporary LaunchAgents folder on macOS): enable writes exactly the plugin's entry (byte for byte, apart from the Windows quoting), disable removes it, an entry written in the plugin's form is read back as enabled;
- `autostart.rs`'s existing tests keep passing unchanged;
- the installer upgrade job: after the published v0.16.3 installs and its Run value is written in the plugin's form, the candidate's first launch keeps it (classified `Current`), and switching "Launch at startup" off and on writes the quoted form; launching the Run value's command line starts Scribe hidden in the tray;
- the Windows end-to-end job: the Dev build refuses a debug-build entry as today (`autostart_dev_build`), and a release-built Dev copy writes and removes `Scribe Dev`, never `Scribe`.

**Risk for today's users:** a wrong name or path leaves a second entry or an entry Scribe no longer recognizes, so Scribe starts twice or not at all at sign-in, and the user's own switch in Windows' Startup apps list stops being followed.
The upgrade job's checks are the guard.

**Done when:** the plugin and `auto-launch` are gone from `Cargo.lock`, `tauri_host::autostart_plugin` is gone, the checks above pass, and "Definition of done for every step" holds.

### Step 4: `hotkeys`

**Replaces:** `tauri-plugin-global-shortcut` (Scribe keeps `global-hotkey` 0.8, which the plugin wraps and the engine already names).

**Owns:** `crates/scribe-desktop/src/hotkeys.rs` (and its platform files), `TauriHost::register_shortcut`, `unregister_shortcut`, `is_shortcut_registered` (`tauri_host.rs:122`-`:138`), the plugin and its handler in `lib.rs` (`:324`-`:337`), `app/src-tauri/Cargo.toml`, `Cargo.lock`, the hotkey checks in `app/e2e/windows/run.py`.

**Must not touch:** the engine's hotkey logic (`crates/scribe-core/src/hotkeys.rs`), the Windows toggle-key and chord watchers, the Wayland portal path (`platform/linux`), none of which uses the plugin.

**The seam:** `scribe_desktop::hotkeys::HotkeyService::start(on_press: impl Fn(HotKey, GlobalHotKeyEvent) + Send + 'static)`, with `register`, `unregister` and `is_registered` callable from any thread.
On Windows the service owns a thread with a message loop and creates the `GlobalHotKeyManager` there, because `RegisterHotKey` binds a key to a window of the calling thread; calls are sent to that thread and answered.
On Linux (X11) `global-hotkey` already runs its own thread; the service is a thin wrapper.
On macOS the manager needs the main thread's run loop, so the service takes a "run this on the main thread" function from the shell (Tauri's `run_on_main_thread` today, `slint::invoke_from_event_loop` in Phase 3), which keeps the engine's rule that registrations never come from the main thread once the loop runs.
The service keeps the map from `global-hotkey`'s event ids to `HotKey`s and sets `GlobalHotKeyEvent::set_event_handler` once, which is why the plugin must go in the same pull request.
The shell's handler keeps today's guard: no `Core` yet, log and drop (`lib.rs:330`-`:333`).
Pulse's `hotkey.rs` listener thread is the model for the Windows thread.

**Tests:**

- unit tests of the service with a fake backend on all three systems: register, unregister and is-registered agree; a taken shortcut fails alone (`hotkeys.rs:2503` has the engine side); calls from many threads at once; press and release reach the handler with the right `HotKey`;
- the engine's `hotkeys.rs` tests keep passing unchanged (they run on `RecordingHost`);
- the Windows end-to-end job, which presses the default hotkeys and dictates through them (`app/e2e/windows/run.py`), plus a rebind in Settings followed by a press of the new key, and a key another program holds reported as taken;
- the Linux and macOS install-and-launch jobs start Scribe with hotkeys registered and log no hotkey failure.

**Risk for today's users:** every dictation starts from a hotkey, so a broken service is a broken Scribe; a registration on the wrong thread fails silently on Windows (the key does nothing).
Hence the full end-to-end run on Windows, the Scribe Dev try before release B, and the rule that this step merges last of steps 2 to 5.
The error text Settings shows for a taken key may read differently from the plugin's; keep it a plain sentence.

**Done when:** the plugin is gone, `cargo tree -p app -e normal` lists `global-hotkey` only through `scribe-core` and `scribe-desktop`, the Windows end-to-end job passes with the rebind check, and "Definition of done for every step" holds.

### Step 5: `system`

**Replaces:** `tauri-plugin-notification` and `tauri-plugin-opener`.

**Owns:** `crates/scribe-desktop/src/notify.rs` and `open.rs`, `TauriHost::notify`, `open_path`, `open_url` (`tauri_host.rs:98`-`:120`), `commands/shell.rs` (`open_release_page`, and new `notify` and `open_link` commands), the two plugins in `lib.rs`, the command list and its name test (79 names today), `capabilities/default.json`, `app/src/App.tsx` (`notifyOutsideApp` only), `app/src/views/Models.tsx` (the license link only), `app/src/backend.ts` (the two new command wrappers), `app/package.json` and `package-lock.json`, `app/src-tauri/Cargo.toml`, `Cargo.lock`.

**The seam:** `scribe_desktop::notify::show(&Sender, title, body)` and `scribe_desktop::open::{path, url}`.
`Sender` carries the identifier and whether this exe is an installed copy.

**Must match the plugin (2.8.1):**

- Windows: `notify-rust`'s toast with the app identifier as its AppUserModelID only when the exe is not under `target\debug` or `target\release` (`desktop.rs:506`-`:517`); the NSIS shortcut carries the same ID, which is what gives the toast Scribe's name and icon;
- macOS: `notify_rust::set_application(identifier)` (`desktop.rs:518`-`:524`, without the dev-mode Terminal case, since Scribe's dev runs are not packaged);
- Linux: `notify-rust` over D-Bus with the app name and the automatic icon, sent on one session connection kept open for the life of the process, because servers like GNOME's close a notification once its sender's connection goes away (`desktop.rs:540`-`:600`; the plugin also listened for clicks on that connection, which Scribe's notifications have none of).

Built as written: the two new commands live in a new `commands/system.rs`, so that step 6, which owns `commands/shell.rs`, never conflicts with this step there; `shell.rs` changes only in `open_release_page`, which called the plugin.

Opening uses the same calls as the opener plugin (`ShellExecuteW` "open" on Windows, `open` on macOS, the portal or `xdg-open` on Linux; read the plugin's source for its order).
The new `open_link` command accepts only `https://` URLs, and `open_release_page` keeps its GitHub-only check (`commands/shell.rs:48`).
Built as written, `scribe_desktop::open::link` is the one function for web links and refuses anything but `https`, so the release page and the GitHub sign-in page (`Host::open_url`) go through it too.
The opener plugin also installed a click handler in every page that sent `target="_blank"`, `mailto:` and `tel:` links to the system; it is gone with the plugin, so an external link in the window must call `openLink` (`app/src/backend.ts`), and `app/src/externalLinks.test.ts` fails when a source file has a raw link without it.
The `notify` command honors the notifications setting the way `notifyOutsideApp`'s callers do today (they check it before calling; keep that in the webview).

**Tests:**

- unit tests of the sender rules (installed copy or not, per system) and of `open_link`'s refusals (`http:`, `file:`, `javascript:`, a relative path);
- `RecordingHost` tests keep pinning the `Notify` and `OpenUrl` calls of `output::notify` and the engine's open paths;
- the frontend tests (`npm test`) with the plugins' mocks replaced by the commands' mocks;
- the Windows end-to-end job: a failed paste produces a notification (read through the log line `notify` writes once Windows has taken the toast), the `notify` command does too, `open_link` refuses everything but `https`, and "Open logs folder" opens a File Explorer window of the log folder (the job closes it);
- the Windows end-to-end job, last before the update scenario: a copy of the build outside `target\release`, with a Start menu shortcut carrying its identifier, sends a notification whose log line names the identifier as the sender, and Windows' notification history for that identifier holds it (the other notifications of the job log `as PowerShell`);
- the installer upgrade job: the Start menu shortcut of the published v0.16.3 setup and of the candidate carries the identifier notifications are sent as (an AppUserModelID Windows has no shortcut for is dropped without an error, so this is the link that keeps Scribe's name and icon on the toast);
- a Scribe Dev try on the owner's PC: notifications show "Scribe Dev" with its icon and follow Do Not Disturb.

**Risk for today's users:** notifications that lose Scribe's name or icon, or vanish because Windows no longer matches them to the Start menu shortcut; links that stop opening.

**Done when:** both plugins and both npm packages are gone, the capability entries are gone, and "Definition of done for every step" holds.

### Step 6: `update-core`

**Replaces:** nothing yet; builds the native updater and runs it beside the plugin.

**Owns:**

- the new repo `n8watkins/native-kit` with the crate `n8-update` (public, MIT, release-kit, CI on Windows, macOS and Linux), tagged `v0.1.0` (release-kit's form) before Scribe depends on it;
- `crates/scribe-core/src/updates.rs` (new) and `update_check.rs` (folded into it), `crates/scribe-core/Cargo.toml`, `Cargo.lock`;
- `app/src-tauri/src/commands/shell.rs` (`check_for_update` moves onto `updates`), the command list in `lib.rs`;
- `.github/workflows/release.yml` (only the signing step's `--app-version`);
- `.github/workflows/updater.yml` (new) and its scripts under `.github/scripts/updater/`.

**`n8-update` (mechanism, no app names):**

- `Feed::parse` reads the Tauri `latest.json` format (version, notes, pub date, `platforms.windows-x86_64.url` and `.signature`);
- version comparison with SemVer pre-releases (`0.16.4-57` for Dev);
- `download(url, limits, progress)`: HTTPS only (a loopback HTTP feed only in a build with the test feature), a size cap, a stall limit (the webview's 90 s), into a fresh temporary folder;
- `Downloaded::verify(release, Trust { public_key, signed_version, file_prefix })`: minisign, as `tauri-plugin-updater`'s `verify_signature` does (the bridge spike's `verify/` reimplements it line for line and is the reference), plus the signed version (`SignedVersion::Required`; `IfPresent` is for migration only) and, optionally, the signed file name's prefix, so Scribe (`Scribe_`) and Scribe Dev (`Scribe Dev_`), which share a key, never take each other's setup;
- the downloaded file is held open with read sharing only from download through verification to the start, every check reads it through that handle, and `launch()` verifies it again right before it starts the setup, so nothing can swap it in between;
- `Installer::nsis(verified, mode, current_version).restart_with(current_args)`: refuses a setup that is not strictly newer than the running version (by its signed version), requires a `.exe`, and uses exactly the plugin's argument forms (`/S /UPDATE`, `/S /UPDATE /R /ARGS <args>`, with its quoting, `updater.rs:1053`-`:1080`), started with `ShellExecuteW` "open" as the plugin does; a failed start removes the folder;
- `cleanup_stale(age)`: removes download folders an earlier run left (an app that exited mid-download);
- `StartGuard`: a counter file that a start increments and a healthy start resets, for step 7; `begin` runs after the single-instance lock (a launch that only forwards never counts), an error from it means "start normally", and `abandon` takes back a start that ends on purpose before it is healthy.

**`scribe_core::updates` (policy):**

- the feed per flavor (`Flavor::update_feed()`: stable `.../releases/latest/download/latest.json`, Dev `.../releases/download/dev/latest-dev.json`), checked against the configs by a test;
- the public key as a constant, checked against `tauri.conf.json` by a test, and its key ID `7578F9FB33B16926` pinned so it can never change by accident;
- the current version from `Host::app_version()`, never `CARGO_PKG_VERSION`;
- `check()` for every system, replacing `update_check::check_for_update` (which fixes the Dev feed and version bug on macOS and Linux);
- the shadow run: on Windows, at every launch (not a self-test run), a thread of its own first removes download folders older than a day, then, when automatic update checks are on, reads the same feed the plugin reads on its own (it does not wait for the webview's check, so it usually finishes before the plugin's install exits Scribe), downloads a newer version, verifies it with the signed version and this flavor's file name, logs `Update check (native): <version> verified` or the reason it failed, and deletes the file; it remembers the last verified version (`update-verified.txt` in the cache folder), so each version is downloaded once; it never starts an installer in this step;
- builds with the `e2e-audio` feature never check, replacing the dead endpoint in `tauri.e2e.conf.json` for the native updater;
- a `test-updates` feature (never in a release build, checked by `release.yml`'s "no test input" step) that lets a test build take its feed and key from the environment.

**`release.yml`:** the signing step adds `--app-version <version>` (`release.yml:284`), so every release from now on can be held to the version it was signed for; the plugin ignores the field, and the existing signature check in the release job keeps passing (`:332`).

**The update test job (`updater.yml`, Windows, on pull requests that touch the updater and nightly on main):**
It builds Scribe 0.98.0, Scribe 0.99.0 and Scribe Dev 0.98.0 with the `test-updates` feature, signs the 0.99.0 setup with a key made in the job (never the real one), serves a feed from the runner, and checks:

- **old to new through the plugin:** main's build (the plugin, with a test config pointing it at the runner's feed and the job's key) installs 0.99.0 as today; the same folder, one Installed apps entry, data untouched, the Run value intact, relaunched with `--minimized` when started at sign-in;
- **the shadow run:** 0.98.0 downloads and verifies 0.99.0, logs it, starts no installer, and keeps running; a second start does not download it again;
- **refusals, each leaving 0.98.0 running and unchanged with no installer started:** one byte changed in the setup, a signature by another key, a setup signed without a version, a feed announcing a version other than the signed one, Scribe Dev's setup offered to Scribe, a feed older than the running version, a missing file, a server that stops sending halfway (with the stall limit shortened by the test feature), a body larger than the cap; an `http:` feed in a build without the test feature is refused by the policy's unit tests run in the same job (a fourth full build would only repeat them);
- **Scribe Dev:** a Dev build reads only the Dev feed, and the stable feed changing does nothing to it;
- **old folders:** the start after the plugin's install removes download folders older than a day and keeps a fresh one.

`n8-update`'s own CI runs its unit tests (feed parsing, version order, the argument forms against the plugin's, signature checks against the bridge spike's fixtures) on all three systems.

**Risk for today's users:** none to the installing path, which is still the plugin's; a background download per found update (the size of one setup); a bug shows only in the log.

**Done when:** native-kit's `v0.1.0` is tagged with green CI, Scribe depends on it by tag, `update_check.rs` is gone, `updater.yml` passes every scenario above, `release.yml` signs with the version, and "Definition of done for every step" holds.

### Step 7: `update-switch`

**Replaces:** the job of `tauri-plugin-updater` and `tauri-plugin-process`; the updater plugin stays registered, unused unless the native path fails before it starts an installer.

**Owns:** `crates/scribe-core/src/updates.rs`, `core.rs` (holding the update state), `events.rs` (the new event), `crates/scribe-desktop` (the start guard's wiring), `app/src-tauri/src/lib.rs` (`run()`'s start guard, the exit path), `commands/shell.rs` (the update commands), `capabilities/default.json`, `app/src/App.tsx`, `components/UpdatesPanel.tsx`, `lib/updates.ts` and their tests, `app/package.json`, `package-lock.json`, `app/src-tauri/Cargo.toml`, `Cargo.lock`, `.github/workflows/updater.yml` and its scripts.

**Work:**

1. The update policy moves from the webview into the engine: the launch check, the six-hourly poll (`App.tsx:559`), "check automatically" and "install automatically" (`settings.rs:57`-`:66`), and the install itself.
   The webview shows the engine's state through a new event, for example `scribe:update-state` (`Idle`, `Available { version, notes }`, `Downloading { percent }`, `Installing`, `Failed { message }`), and three commands: `update_state`, `update_check`, `update_install`.
   The overlay, the chip, the notification and the Updates panel look and read as today.
2. Installing on Windows: download, verify with the signed version, then `Host::exit` with the installer recorded as pending; the shell's exit path runs `Core::shutdown()` and then starts the installer through `n8-update`, so the speech engine has stopped and released its files before the installer runs.
   The arguments are the plugin's: `/S /UPDATE /R /ARGS <this launch's arguments>`, so a copy started at sign-in comes back with `--minimized`.
3. The fallback: if the native path fails before the installer starts (check, download or verify), the engine logs `Update install (native) failed: <reason>; using the plugin`, and the shell runs the plugin's check and install from Rust.
   Every install logs which path installed it, and Diagnostics shows the last one, so the owner can tell when the fallback was needed.
   A Scribe Dev build has no fallback, so Dev proves the native path alone.
4. An MSI install (Scribe under `Program Files`, or the MSI's upgrade code `ADADDFC5-2E78-5900-BB3A-8E41A1CFDD54` registered) is never auto-installed over: the panel says a new version is out and links to the release.
5. The start guard (safe mode, decided 2026-11-30: after two failed starts in a row, the next start installs the newest version even with automatic installs off): `run()` counts the start before anything else, and the shell resets the count once setup is complete and the main window has answered once.
   On the third start after two that never got there, Scribe checks for an update before it builds any window and installs it even if "install automatically" is off, telling the user with a notification.
6. macOS and Linux: check and announce only, as today, through the same engine code.
   macOS and Linux keep the Tauri Scribe (decided 2026-11-30).
7. Updates wait until the current dictation ends (decided 2026-11-30).
   An update found or started while a dictation is running (recording, transcribing or pasting) is held, and the engine installs it when dictation is idle; the "Installing" state and the exit for the installer never start mid-dictation.
   PR #179 already made updates shut Scribe down cleanly (`Core::shutdown()` before the installer), so nothing is lost today once the installer runs, but a dictation in progress can still be cut off by it.
   This lives in the engine's update policy in this step, because the native install is what decides when to exit; it is not a fix in Release A, since the plugin's install path is the webview's and has no engine-side hook to hold it.
   The check and the download may continue during a dictation; only the install waits.
8. `@tauri-apps/plugin-updater` and `@tauri-apps/plugin-process` leave `package.json`, and `updater:default` and `process:default` leave the capabilities; `tauri-plugin-process` leaves `Cargo.toml`.

**Tests (`updater.yml` gains):**

- **new to newer, natively:** 0.98.0 with "install automatically" on finds 0.99.0 at launch, installs it and relaunches; the job asserts the same folder, one Installed apps entry at 0.99.0 from `n8builds.dev`, data and the Run value untouched, `status.json` reporting 0.99.0, the log line naming the native path, no `whisper-server.exe` or `scribe-parakeet.exe` left from 0.98.0;
- **while busy:** the same with a speech model loaded, so the installer meets no locked file (the bridge spike could not test a running old app);
- **the plugin's build to the native build:** main's build updates to 0.98.0 (the release that first carries step 7), then 0.98.0 updates natively to 0.99.0, which is the path every real install takes;
- **the fallback:** a test switch makes the native download fail, and the plugin installs 0.99.0, with the fallback logged;
- **the start guard:** a test switch makes 0.98.0 crash during setup twice, and the third start installs 0.99.0 with "install automatically" off;
- **the refusals** from step 6, now through the install path;
- **MSI:** an MSI-installed 0.98.0 offers the link and starts no installer;
- **dictation in progress:** an update found or started during a dictation installs only after the dictation ends, and the dictation's text is pasted first;
- `UpdatesPanel` and `App.tsx` tests against the new commands and event.

What CI cannot prove, and the owner's tries cover: the real signing key, the published feed, a non-elevated user's `/R` relaunch (GitHub's runners are elevated), SmartScreen and antivirus.

**Risk for today's users:** the highest of Phase 2.
An updater that breaks after it has replaced the plugin can strand users on that release.
That is why the plugin stays as a fallback in the Windows Tauri build until Phase 5 retires that build, why Release C proves the download and check first, why the Dev-flavored test builds run without the fallback, and why "How a broken updater is recovered" below exists.

**Done when:** the native path installs in every `updater.yml` scenario, the fallback and the start guard work in theirs, the webview no longer imports an updater or process package, and "Definition of done for every step" holds.

**Built as (#195):**

- The "dictation in progress" scenario runs in `e2e-windows.yml` (`app/e2e/windows/run.py`, `update_waits_for_the_dictation`), not in `updater.yml`, because only the end-to-end job has the test audio input that records a real dictation.
  The end-to-end build therefore also carries `test-updates`, and its update scenario goes through the native path.
- The install waits while the status is busy or while any dictation job is queued or running (`DictationWorker::has_work`), because a dictation's paste and save run in its stop job while the status already reads Ready.
- Files changed outside the "Owns" line, each needed by an item above: `crates/scribe-core/src/dictation_worker.rs` (the job counter, item 7), `crates/scribe-core/src/diagnostics.rs` (the last install's line, item 3), `app/src/backend.ts` (the dead `checkForUpdate` wrapper), `app/src-tauri/src/update_fallback.rs` (new, the plugin fallback, item 3), `app/e2e/windows/run.py` and `.github/workflows/e2e-windows.yml` (the scenario above).
- The fallback covers only failures to get the update (the network, the server, the size cap); an update the native path refused (its signature, its signed version or file, not newer) is never handed to the plugin, which also requires the signed version (`requireSignedVersion`).
  An automatic install that never learned of an update (an offline launch) goes back to idle instead of showing a failure.
- An exit for an update uses its own exit code (`updates::UPDATE_EXIT_CODE`); only that exit starts the setup, and it closes the dictation worker to new dictations first.
- Safe mode ignores both update settings, so a copy that cannot start is repaired once a fixed release is out; a Restart Manager close (`ENDSESSION_CLOSEAPP`) exits Scribe and, like a sign-out, never counts as a failed start.

## How a broken updater is recovered

From the least to the most work for a user:

1. **The native path fails before it starts an installer.**
   The plugin installs instead (step 7, item 3); the user sees nothing worse than a slower update, and the log says so.
2. **A release cannot start.**
   The start guard installs the next release on the third start (step 7, item 5), so publishing a fixed release repairs every copy that can still run `run()`'s first lines.
3. **A release starts but its update check or installer hand-off is broken, so neither path can install.**
   The Updates panel and the notification always carry a "Download from GitHub" link, and installing the new setup over the old one keeps the folder, the settings and the data (the installer upgrade job proves an install over an older version in the same folder).
   The fixed release's notes say so, and the README's install section points at the same setup.
4. **A broken release is still the latest.**
   Publish a fixed release at once; never move or delete the broken tag (release-kit forbids it), because `latest.json` follows the newest release.

5. **A broken beta version.**
   Only copies with "Get beta versions" on take it (`docs/BETA.md`).
   Publish the next beta (`rc.N+1`) or the final release, which every such copy takes as its next update; safe mode on a copy running a beta also reads the beta feed, so a beta that cannot start is repaired the same way.
   A stable release waits for the owner's go word (his approval in GitHub), so a beta's problem is found before it reaches every copy.

What is not recoverable without the user: an updater that installs a wrong or damaged setup.
The signature check (with the signed version), the version comparison that refuses an older feed, and the refusal scenarios are the guard against that.
The installer's `allowDowngrades: false` may add a second refusal; step 6's "feed older than the running version" scenario also runs the older setup by hand with `/S /UPDATE` and records whether the installer refuses it.

## What needs the owner

On 2026-11-30 the owner accepted every recommendation below ("I'm cool with your recommendations"), so each row is decided.
The last two rows are not decisions but things that happen as the releases land.

| What | Decided 2026-11-30 | Reply still needed |
|---|---|---|
| Where the updater crate lives | A new public repo `n8watkins/native-kit` with only `n8-update`, created when the first updater lane (step 6) starts (see "Sharing with Pulse and N8 Tray"). | none |
| The start guard (safe mode), which overrides "install automatically" after two failed starts (the plan's choice 5) | Yes: after two failed starts in a row, the next start installs the newest version even with automatic installs off. Built in step 7, so the safety net exists in the release before the Slint switch. | none |
| Updates and dictation | Updates wait until the current dictation ends: an update found or started mid-dictation is held until dictation is idle (step 7, item 7). | none |
| Releases | Four stable releases, each via the beta channel first (Scribe Dev until 2026-12-07), as grouped in "Which releases carry what": A (steps 0 to 3: small fixes, logs, the one-copy guard, start at sign-in), B (steps 5 and 4: notifications and links, then hotkeys), C (step 6: the new updater only checks, beside the old one), D (step 7: the new updater installs, the old one kept as fallback). | `release A` (and so on), when the owner is ready for each stable release |
| macOS and Linux | They keep the Tauri Scribe. | none |
| Scribe Dev tries | One per step, on the owner's PC, with Scribe Dev only (its own data and Ctrl+Shift+\`): step 1 "Open logs folder" shows today's log; step 2 a second start brings the window forward and `Scribe Dev toggle` dictates; step 3 "Launch at startup" on, sign out and in, Scribe Dev waits in the tray; step 4 dictation and a rebind from Settings; step 5 a notification shows "Scribe Dev" with its icon and a model's license link opens; steps 6 and 7 two Dev updates in a row, the second installed natively. Since 2026-12-07 (Scribe Dev retired) the tries run on a beta version over the owner's own copy. | the try's result, or `skip try` |
| Installs on the owner's stable copy | Let his own Scribe update through Releases C, D and E as any user's would, and send Diagnostics after each, which shows the path that installed it. | when each lands |
| Phase 4's gate | The native updater, not the fallback, has installed two consecutive stable releases on his PC and one beta version over his real copy (one Scribe Dev update until 2026-12-07, when the owner retired Scribe Dev for the beta channel). | `gate ok` |

Defaults taken (decided 2026-11-30 with the rest): the Windows sign-in entry is written quoted from step 3 on; releases are signed with their version from step 6 on; MSI copies get a download link, never an automatic install; the updater plugin stays as a fallback in the Windows Tauri build until Phase 5 retires that build (the Tauri shell itself stays for macOS and Linux for good).

## Risks

- **The updater is the one piece that must never break.**
  A stranded release needs every user to reinstall by hand.
  Shadow release, fallback, Dev without fallback, the start guard, the refusal scenarios and the download link are the layers against it; none replaces the others.
- **Compatibility formats are copied from plugin source, not from a spec.**
  A plugin update could change them (for example the single-instance message format changed between 2.x versions; the receiver accepts both).
  Each step pins the plugin version it copied from; removing the plugin also removes the risk that it changes under Scribe.
- **Hotkeys on three systems with three threading models.**
  A registration on the wrong thread fails silently on Windows and fails or crashes on macOS.
  The service hides the difference, and only the Windows end-to-end job and the macOS job prove it.
- **Windows-only code is proven only on Windows CI.**
  Local checks in WSL never compile it (`CORE-SPLIT.md`, "Checking Windows code locally").
- **The fallback can hide a broken native path.**
  The log line and Diagnostics make a fallback install visible, and the test jobs' Dev-flavored builds (no fallback) prove the native path alone.
- **What CI cannot reach.**
  The real key and feed, a non-elevated relaunch, SmartScreen and antivirus are proven only by real releases, which is why a beta version over the owner's own copy, and his stable installs, come before Phase 4.
- **Two shells for a while.**
  As the plan says, today's interface takes fixes only during Phases 2 and 3, and every replacement must work under both shells.
- **A second repo to keep.**
  `native-kit` adds a tag to bump for every updater fix; its CI must stay as strict as Scribe's, and Scribe's `updater.yml` runs against the tag Scribe pins.
