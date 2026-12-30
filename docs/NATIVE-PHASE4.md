# Phase 4: the switch (native from `0.22.0` on)

Phase 4 puts the native Slint shell (`native/`) in front of every Windows install in place of the Tauri app.
This file is the plan for that switch, what is built for it, and how to go back from it.
It gives order and scope only, with no time or effort estimates, by the owner's rule.

**Where it stands (2026-12-23).**
The installer, the data rule, the one-time backup and the release pipeline below are built and merged.
The first native beta, `0.22.0-rc.1`, is published (step 5 of "The order").
A normal release builds the native app: `native` is the default of `release.yml` and `beta.yml`.
`v0.21.2` is the last release whose Windows app is the Tauri one, and `0.22.0` is the first stable native one.
Releasing `0.22.0` (step 6) waits for the owner.

## What is prepared

The owner said "gate ok" on 2026-12-09 (`docs/NATIVE-PHASE3.md`, "The gates for Phase 4 and Phase 5").

| Pull request | What it holds | Proved on a runner |
| --- | --- | --- |
| #267 (merged) | The native exe gets today's version information, icon, an application manifest and the Visual C++ runtime linked in (`native/build.rs`, `native/windows/scribe.exe.manifest`; the names read from the Tauri configs), checked in the Windows build job (`native/scripts/exe-resources.ps1`). | The build job reads the built Dev exe; the installer job reads the stable exe it installs. |
| #269 `build/native-installer` | The native hooks (`native/installer/hooks.nsh`), the staging of the exe for `tauri bundle` (`native/installer/stage.ps1`), the `installed-data` switch (`native/src/data_folder.rs`, off by default; replaced by #299), the job `.github/workflows/native-installer.yml` with its scenarios (`native/installer/bridge.ps1`), and this plan. | Install over the newest release, NSIS and MSI, and in a folder shared with another tool; see the pull request. |
| #296 `proof/native-carry-over` | The carry-over scenario (`native/installer/carry-over.ps1`, `carry-over-plan.json`, `carry_over.py`, `carry-over-show.ps1`) and "What a user keeps at the switch" below. | A user's invented state in v0.20.0, shown by the native app page by page, the data unchanged, and v0.20.0 again over it. |
| #299 `feat/native-switch-on` | The installed copy is Scribe (`native/src/this_copy.rs`): one run-time rule in place of the `installed-data` feature, and with no flag the global hotkeys, the updater, the pre-rebrand migration, notifications as Scribe, and a one-time backup of the Tauri app's data (`crates/scribe-core/src/before_native.rs`), and one single-copy guard with the Tauri app. See "The data folder" and "A one-time backup at the switch". | In every installer scenario, the app the native setup or MSI updated, started plainly, says it is the installed copy with hotkeys and updates on and notifications as `com.natkins.scribe`; Windows refuses another program the hotkeys it holds (the seeded ones in the carry-over); the Start menu shortcut carries that AppUserModelID; and `before-native` holds a readable copy of the release's database, value for value. |

## The installer

- **Route A** (`docs/BUNDLE-BRIDGE.md`): `tauri bundle --bundles nsis,msi` on the native exe, staged as `target/release/Scribe.exe` beside a stand-in `Cargo.toml`, with a config derived from the real `app/src-tauri/tauri.conf.json` (`native/installer/stage.ps1`).
  Everything that names the product is the real config's: `productName`, `mainBinaryName`, `identifier`, `publisher`, the NSIS install mode and Start menu folder, the WiX settings, the icons.
  WebView2 is not installed (`webviewInstallMode` skip).
- **The speech engine still ships.**
  The native shell runs the same engine (`crates/scribe-core`), which finds `bin\windows\whisper-cli.exe`, `whisper-server.exe`, `whisper-vad-speech-segments.exe`, `scribe-parakeet.exe` and their DLLs beside the exe (`paths.rs`, `whisper.rs`, `voice.rs`, `parakeet.rs`), and `models\ggml-silero-v5.1.2.bin`.
  So the native setup ships the same ten engine files and the models folder, in today's layout; only `bin\windows\README.md`, a repository placeholder, is dropped.
- **The old engine files go, by name only.**
  The installer does not own `$INSTDIR\bin`, whatever the spike's rule says (`docs/BUNDLE-BRIDGE.md`): the folder page and `/D=` take any folder (typing one does not add `\Scribe`), and `SCRIBE_ADOPT_OLD_INSTALL_DIR` can bring such a folder back, so Scribe can live in `D:\Apps` beside other tools that keep `D:\Apps\bin`.
  So `native/installer/hooks.nsh` names every file a Scribe build has shipped under `bin\windows` (the ten engine files, and `README.md`, the only one retired), and never deletes or stops anything by folder:
  - PREINSTALL stops the app (by process, not with the template's own check) and every engine exe by its full path in `bin\windows`, then sets each old file aside under a second name (`Scribe.exe.scribe-old`).
  - POSTINSTALL, once this build's files are written, deletes the files set aside and the retired ones (`README.md`).
  - A real uninstall deletes every listed file, then `bin\windows`, `bin` and the install folder, each only if that leaves it empty (`RMDir` without `/r`).
  - Each step does nothing when `$INSTDIR` is empty or a drive root.
  - A name a later build drops moves to the retired list, never out of the file; `native/installer/check-engine-lists.ps1` fails the job when the hooks' list, `stage.ps1`'s and `release.yml`'s (its build and its smoke test) differ.

  The job's shared-folder scenario installs the release with `/D=` into a folder holding another tool's files in `bin\` and `bin\windows\` and its program running from `bin\`; all of them must outlive the native update and the uninstall.
- **All of an update, or none of it.**
  The template's silent setup skips a file it cannot write and still records the new version: with `Scribe.exe` held open by another program (a virus scanner, say), the old app stayed while Installed apps named the new one.
  So the native setup first gives every old file a second name, which Windows refuses while another program holds the file, and waits up to 30 seconds for one that is held.
  If it stays held, or a new file cannot be written, every old file gets its name back, the Installed apps entry stays as it was, the setup ends with exit code 2 and the Scribe its updater closed is started again (`native/installer/hooks.nsh`, "ALL OR NOTHING").
  Scribe then says the update did not finish, and it can be installed again from General.
  A setup with its window open says what it waits for, then offers Retry and Cancel; a silent or passive one never asks.
  A program that has `Scribe.exe` open but lets it be renamed holds nothing up: Windows itself and Explorer do that for a few milliseconds now and then.
  The template's check for a running app ended the setup at once when it met one it could not close, so before the files are set aside the native setup closes Scribe itself, by process, and nothing else.
  A setup that failed leaves `%TEMP%\scribe-setup-failed.txt`: the step it reached, the file that was held and the programs that had `Scribe.exe` open.
  The MSI has none of this: Windows Installer handles files in use itself.
  The "held files" scenario of `.github/scripts/updater/native.ps1` proves it.
- **`scribe-mcp.exe` ships beside `Scribe.exe`.**
  Assistants keep that program open for hours, and Windows overwrites no running program, so an update renames the running one and writes the new one in its place (`native/README.md`, `native/installer/hooks.nsh`; `native/installer/scribe-mcp.wxs` for the MSI).
  Only when no rename works is it stopped, by its full path; one that still cannot be moved is a held file like any other (above).
- **The leftover WebView2 data folder.**
  Tauri 2 gives WebView2 the app's local data folder, so today's app keeps its WebView data in `%LOCALAPPDATA%\com.natkins.scribe\EBWebView` (the job finds it there after starting the real release).
  The native setup's POSTINSTALL stops only the WebView2 processes whose `--user-data-dir` names that folder, then removes that one folder, for this build's identifier only; the app's cache and logs beside it stay, and Scribe Dev's folder is never named.
  The MSI has no hooks, so an MSI copy keeps the folder (see the open decisions).
- **Shared hooks, one file.**
  `app/src-tauri/installer-hooks.nsh` ends each of its three hooks with an `!ifmacrodef SCRIBE_NATIVE_*` block; only `native/installer/hooks.nsh` defines those macros, before it includes the shared file.
  The Tauri build defines none, so `!ifmacrodef` drops the blocks and its installer is as before.
  The job proves it on the installer script `tauri bundle` generates, with its hooks include pointed once at main's file and once at this one: compiled by Tauri's own `makensis` the two setups are byte for byte the same (SHA-256), and preprocessed (`makensis /PPO`, with Tauri's plugins in the runner's `makensis` plugin folder, since preprocess-only mode does not run the script's `!addplugindir`) the two scripts are the same.
  It also checks that the file without those three blocks is main's, line for line, and that nothing the Tauri build reads defines such a macro.

## The data folder

One run-time rule decides it, with no build feature (`native/src/this_copy.rs`, `native/README.md`, "The installed copy, and every other copy"):

- **The installed copy** is the exe an installer put in place (`autostart::is_installed_copy`, Traybay's D47: `<product>.exe` in the NSIS or MSI install folder in the registry, per user or per machine), run plainly: no `--data-dir`, `--proof-screen` or `--frame-proof` on its command line. `SCRIBE_NATIVE_DATA_DIR` alone is ignored for it (logged as a warning).
  It runs in the installed Scribe's own folders for its flavor (`Paths::resolve`, exactly the Tauri app's; `native/src/data_folder.rs`, `installed`), and it is Scribe: the global hotkeys, the updater, the pre-rebrand migration, notifications as the bundle identifier and the one-time backup, all with no flag.
- **Every other copy** is a test copy and still refuses to run without a data folder of its own, checked as before; `--hotkeys` and `--updates` still turn those parts on for it.
  A run that names a data folder or a proof is a test copy before the registry is read, so the owner's trial copy (`--hotkeys --minimized` on a data folder of its own) is unchanged.

It is the rule the sign-in entry and the GitHub sign-in already used (`host::sign_in_for`).
The `installed-data` feature is gone: the installer job builds the exe exactly as a release would.

## What a user keeps at the switch

The owner asked that the native version get his old settings and replacements, for a seamless transition.
Everything the Tauri app keeps on Windows is listed below, with what the installed native copy does with it.
Settings, history and replacements are read and written by the same engine code in both apps (`crates/scribe-core`), in the same folders (`Paths::resolve`, `crates/scribe-core/src/paths.rs:51`; the native shell's `installed`, `native/src/data_folder.rs:156`), so the risk is in what lives outside the engine.

The proof is the carry-over scenario of the native installer job (`native/installer/carry-over.ps1`, the plan in `native/installer/carry-over-plan.json`).
It gives the newest release (v0.20.0) a rich, invented, non-default state, proves the release reads it back, updates it with the native setup, starts the native app as a person does, reads every page through UI Automation and the screen, quits it from its window, compares the data with what the release left, and then puts the release back over the data the native app left (the Rollback below).
The state is written into the release's own files in the release's own format (`native/installer/carry_over.py`): only named fields of the `app_settings` JSON the release wrote at its first start are changed, history rows go into its own `transcripts` table, replacements are appended to its own `replacements.txt`, and the GitHub sign-in goes into the credential store under the entry the release uses.
That is faithful because the release is then started on it and must keep every value: a field it could not read would be reset by the engine's lenient settings load (`crates/scribe-core/src/db.rs:61`) and the check after it would fail.
The released app has no interface to set these from a script (no remote command sets a setting, and its WebView2 has no debugging port in a release build).

| What | Where the Tauri app keeps it | The installed native copy | Verdict | Proved |
| --- | --- | --- | --- | --- |
| Every setting (66 keys) | One JSON row, `app_settings`, in `%APPDATA%\com.natkins.scribe\scribe.sqlite3` (`db.rs:20`, `:127`) | Same file, same engine code | Carried | 47 changed values kept in the data; 50 checks of the native window, every page with a changed setting, show them |
| A settings key no build knows | The same row | Kept unless a settings save happens; a save drops it in both apps (serde ignores unknown fields) | Same as today | Kept through both apps in the run (no save happened) |
| History, notes, their analysis | `transcripts` table | Same table | Carried | Four entries and a note shown on History and its Notes tab; rows identical |
| Saved clips | `%APPDATA%\...\clips\<id>.wav`, absolute path in the row (`dictation.rs:1080`) | Same folder | Carried | Clip and its link byte for byte |
| Failed recordings ("nothing heard") | `nothing-heard` folder in the data or cache folder (`nothing_heard.rs:89`) | Same folders | Carried (by construction) | Not seeded; the data folders are compared byte for byte by the other scenarios |
| Replacements | `%APPDATA%\...\replacements.txt` (`replacements_file.rs:25`) | Same file | Carried | Three replacements shown on Words; file byte for byte |
| Custom words, filler words | Settings | Same | Carried | Shown on Words |
| Downloaded models | `%APPDATA%\...\models\`, the `models` table | Same | Carried (by construction) | Not downloaded on the runner |
| Chosen model, language, translate, GPU | Settings | Same | Carried | Language, translate and GPU shown on Models & language; the model id kept in the data |
| Hotkey bindings | `settings.hotkeys` | Shown, kept and registered: the installed copy always takes the global hotkeys (`native/README.md`, "What only the installed copy does") | Carried | Two changed bindings shown on Hotkeys; while the native app runs, Windows refuses another program the seeded Ctrl+Alt+B and Open Scribe's Ctrl+Alt+F, and gives out the replaced default Ctrl+Alt+V (nothing is pressed) |
| Theme, custom colors, pill colors, pill style, pill position | Settings | Same (`window.rs:315`, `pill.rs:89`) | Carried | Custom theme chosen and the window drawn in it, the swatches in their colors, the pill style shown; the pill position kept in the data (the pill shows only while dictating) |
| Window size | Settings `windowWidth`, `windowHeight`, `windowSizeLogical` | Same (`placement::first_size`) | Carried | The window opens at the saved Large size; the position is not saved by either app |
| Microphone choice | `selectedMicId` | Same | Carried | Kept in the data; the runner has no microphone to show; no levels are stored by either app |
| Sounds, notifications, minimize to tray, developer settings | Settings | Same | Carried | Shown on General; the Developer page is in the sidebar |
| Local AI | Settings (`notesAnalysis*`) | Same | Carried | Switch, address, model and prompt shown |
| GitHub backup settings | Settings (`github*`) | Same | Carried | Repository, account and both switches shown |
| GitHub sign-in token | Credential Manager, target `github-access-token.com.natkins.scribe` (keyring's `<user>.<service>`; the service is the identifier, `crates/scribe-core/src/host.rs:85`) | The same entry when it is the installed copy run plainly (`native/src/host.rs:312`); `<identifier>.native` for every other copy | Carried | "Connected" and the account shown; the entry unchanged and no `.native` entry made |
| Launch at startup | `HKCU\...\CurrentVersion\Run`, value `Scribe` = `"<exe>" --minimized`, and `StartupApproved\Run` | Reads and writes the same value (`host.rs:258`, `autostart::is_installed_copy`) | Carried | The switch shown on; the Run and StartupApproved values unchanged |
| Update channel, automatic checks and installs | Settings (`betaUpdates`, `autoUpdateCheckEnabled`, `autoInstallUpdates`) | Shown, kept and acted on: the installed copy's updater runs with no flag, on the same settings and feeds (`scribe_core::updates`) | Carried | Shown on General; the app's log says updates are on; no real update is installed on the runner (the tested version is above every published one) |
| Skipped versions | None: Scribe has no "skip this version" | - | - | - |
| "What's new" seen | Settings table row `whats_new_seen_version` (`db.rs:29`) | Same engine code | Carried | The row is compared |
| First-run and dismissed flags | `modelSuggestionDismissed`, `devHotkeysSeeded` (settings); no other first-run state | Same | Carried | Kept in the data |
| WebView2 storage | `localStorage["scribe.theme"]` only (`app/src/App.tsx:272`, read by `app/index.html:13`): a copy of the theme setting for the first paint; no `sessionStorage` or IndexedDB | The setup deletes the WebView2 folder; the native app reads the theme from the settings | Nothing lost | The folder is gone and the custom theme is shown |
| Start menu and desktop shortcuts | Created by the setup | Kept, pointing at the native `Scribe.exe` | Carried | The NSIS scenarios |
| Taskbar pin | A copy of the Start menu shortcut, to the same `Scribe.exe` | Same path; neither app sets a process AppUserModelID of its own | Carried (expected) | Not checked: a runner cannot pin |
| Notifications' identity | Toasts as the installed app (AppUserModelID `com.natkins.scribe`) | The same AppUserModelID in the installed copy (`ThisCopy::notification_sender`), so Scribe's name, icon and the user's notification settings for it apply | Carried | The app logs that it sends as `com.natkins.scribe` and the Start menu shortcut carries that AppUserModelID; no toast is shown on the runner or seen by a person |
| Pre-rebrand data (`com.natkins.localdictate`) | Migrated at start | Migrated at start in the installed copy, once, by the same code (`scribe_core::rebrand`, `ThisCopy::start_options`) | Carried | `native/tests/startup.rs` with a pre-rebrand folder (copied in once, the old folder cleaned up); not run with a real pre-rebrand user's data |
| Install folder record, log, dictation-state file | `HKCU\Software\n8builds.dev\Scribe`, `%LOCALAPPDATA%\...\logs\Scribe.log`, `~\.scribe\control.json` | Same | Carried | The NSIS scenarios |
| A data folder chosen in Your data | `dataDir` setting, `data_hygiene::effective_data_dir` | Same engine code | Carried (by construction) | Not seeded |

Going back (the Rollback below) was run the way the runner can: the native copy uninstalled with the data kept and v0.20.0 installed again (a real rollback is an update to a later Tauri patch; the data path is the same).
v0.20.0 read everything the native app left: every value kept, no settings reset, no newer schema, the sign-in still there.
The schema version was 4 on both sides then.
Migration 5 (recording times and hotkey counts) came after: it only adds nullable columns, a table and a settings row, so an older release opens the database as it is, logs that it is newer, and reads and adds entries as before.
`carry-over.ps1` notes the upgrade and still checks that every value the release had is there after going back.

The job builds the native exe with the GitHub App's client id (the public repository variable `release.yml` builds with), so its GitHub backup page is a release's and can show the sign-in.
The runner's screen is set to 1920 x 1080 for the window checks: at the runner's 1024 x 768 the saved Large size is shrunk to the work area, as today's app does.
Seen on the way, outside the switch: v0.20.0 does not quit when its window is closed with Minimize to tray off (in both of its runs it was still running 45 s later and was stopped); its close handler only lets the main window close (`app/src-tauri/src/lib.rs:717`), and the pill window most likely keeps the app running.
The native app quits there, with exit code 0.

### A one-time backup at the switch (built, #299)

The installed native app's first start on the Tauri app's data copies the database and `replacements.txt` once, so a bad surprise can be undone (`crates/scribe-core/src/before_native.rs`, shared by both apps; called from `native/src/main.rs` after the single-copy guard and safe mode, before the engine opens anything).

- Where: `%APPDATA%\com.natkins.scribe\before-native\`: `replacements.txt` first, then `scribe.sqlite3`, made with SQLite's online backup API, switched to a single file, checked with `PRAGMA quick_check` and only then renamed into place. In that order, a copy whose database is in place always has its replacements too, so one a later start adopts is whole.
- The copy is read from a read-only connection, so the source is not written. When that cannot read it (a write-ahead log left by a Tauri app that was stopped, which a read-only connection cannot recover), it is read once more in the same start from a connection that can, before the engine starts; a test builds such a database and finds the last committed rows in the copy. While another program holds the database, it waits 100 ms between steps, 30 s in all.
- Once, in `native-switch.json` in the data folder: "taking" is written (flushed to the disk) before anything is copied, then "taken" with the version and the time, or "nothing-to-keep", "failed", "gave-up" or "removed".
  - A copy in `before-native` with a missing or "taking" state counts as taken: it is kept as it is, never copied over and never removed by a failed attempt, which removes only the files it wrote itself.
  - A state file that cannot be read or is not one this version knows stops the step: nothing is copied or removed.
- Never of data the native app wrote: before the native engine touches the data (the pre-rebrand migration, and `Database::open`, which migrates the schema), the installed copy records it (`native-switch.opened`, flushed to the disk), and once that is there no backup is ever taken; a start that finds it without a copy gives up. When the marker cannot be written, the state file records "gave-up" in its place (unless it already says taken, removed or nothing to keep, which never take one either). When neither can be written, the log says so; the data folder then takes no write at all, so the engine's own writes fail the same way.
- Size: the database's (history text and settings; a few MB for a heavy user); clips and models are not copied.
- Removed: at the first start at least 30 days after it was taken, whatever the version (there is no later-version condition), never earlier (a clock set back keeps it); only its own named files, and the folder only once empty.
- Privacy: the copy holds dictated history, so what leaves the history leaves the copy, in both apps (`db.rs` and `settings_store.rs` call it, so the Tauri app needs no change):
  - "Clear history", "Clear notes", "Last transcript", turning History off and "Remove now" remove the whole copy and record "removed".
  - Deleting one entry, editing one, and a restore with "Replace existing" delete those entries' rows from the copy (never an update, so an edited entry's old text is gone); the history and notes windows' trims run the same delete, with the same cutoff, in the copy, which also clears its last transcript when that is older than the window. So the copy keeps what the history keeps and still goes after 30 days.
  - Each edit runs with SQLite's secure delete and a `VACUUM`, so no deleted text stays in the file's free pages or in a journal beside it; the copy stays one file that passes `quick_check`. A copy that cannot be edited for any reason is removed whole and "removed" is recorded.
  - Cost: with no copy, one file check and no SQLite. A trim (which runs on every saved dictation) edits the copy only when the history itself just lost rows, and on a thread of its own, so the save never waits for it; the engine's shutdown waits for a trim still running. All edits of the copy, the start's step and "Remove now" take one lock, so they never overlap.
- Your data names it under "On this device" ("Backup from the update", with the day it was taken, its size and that it goes after 30 days, and a line saying clearing history removes it and deleted or edited entries leave it too) with "Remove now", which asks first in the page's danger dialog; the row is there only while a copy is kept.
- A failure never stops the start: it is logged by kind (never a path or file contents), tried again at the next start, and given up after three attempts.
- Proved: unit tests for each state and rule (`before_native.rs`); each whole removal asserting the files are gone (`db.rs`, `settings_store.rs`, `native/tests/switch_backup.rs` through the Your data page on the real engine); each row removal on a real copy, which keeps the newer rows, passes `quick_check`, has no journal beside it and holds none of the removed text in its bytes, a copy that cannot be edited removed whole, and no file made when there is no copy (`db.rs`); the engine started after a backup on a real database and the marker it writes (`native/tests/installed_copy.rs`), and every installer scenario, where the copy opens read-only, passes SQLite's check and, in the carry-over, holds the release's settings, history, schema and replacements value for value (`carry_over.py backup`).
- Not in this change: a second backup when the user goes back to the Tauri app and then switches again (the marker stops it); users who still have only pre-rebrand data (the migration runs after the backup step, so the step finds no database there and records "nothing-to-keep").

## The release pipeline at the switch

`release.yml` and `beta.yml` take an input, `windows_shell`: `native` (the default) or `tauri`.

| Run | Windows app |
| --- | --- |
| A release tag | Native. A push has no inputs, so nothing on the tag can ask for the other app. |
| Its rehearsal, on the `release/vX.Y.Z` branch release-kit pushes before the tag | Native, through the same gate as the tag. |
| A manual run with no choice made | Native. |
| A manual run on a branch with `windows_shell=tauri` | Tauri, signed with a throwaway key; it publishes nothing. |
| A manual run on a tag with `windows_shell=tauri` | Refused at the start. |
| A beta | The one chosen, native unless said otherwise; a Tauri one is refused once a native beta is out. |

Any other value, or an empty one, is refused by the gate before anything is built.
The gate also refuses the native app under a version before `0.22.0` (`docs/BETA.md`, "Once a native beta is out").

**macOS and Linux:** a release has no files for them, whichever Windows app it carries; `v0.21.2` was the last that did.
Both are paused, not ended (the owner's decision, 2026-12-13): the Tauri code and its tests stay, and `macos.yml` and `linux.yml` still build and test them when run by hand.
To bring them back, `release.yml` calls those two workflows again, `assemble` waits for them and adds their files, and `.github/release-downloads.md`, the README and the install guides name the new release.

With `native` the Windows build is as follows.

1. **`build-windows`**, after "Build reviewed whisper.cpp source with Vulkan" (unchanged; it already writes the ten engine files into `app/src-tauri/resources/bin/windows`):
   - Keep the frontend, Rust format, clippy and backend test steps: they cover the engine the native shell links.
   - Add the native checks: `cargo fetch` and the lock check, `cargo fmt`, `cargo clippy` and `cargo test` for `native/Cargo.toml` (as `native-proofs.yml`'s shell job).
   - Build the native exe: `cargo build --manifest-path native/Cargo.toml --locked --release -p scribe-native`, with `SCRIBE_NATIVE_FLAVOR=stable` and `SCRIBE_NATIVE_VERSION=<version>` (the beta version for a beta).
   - Replace "Build installers" (`npm run tauri -- build`) with `native/installer/stage.ps1 -Resources app/src-tauri/resources` and `tauri bundle --bundles nsis,msi` from the staged folder (`--bundles nsis` only for a beta, as today).
   - "Check the build has no test input": run it on `native/target/release/*.exe` as well (the `e2e-audio` feature's `SCRIBE_E2E_AUDIO_WAV`, and the update test markers).
   - "Check the build has the production updater config": run `check-updater-config.ps1 -Mode release` on the staged `Scribe.exe`; the native exe carries the production key as the engine's `updates::PUBLIC_KEY`, which a test keeps equal to `tauri.conf.json`'s.
   - Add `native/scripts/exe-resources.ps1 -Flavor stable -Version <version>` on the staged exe.
   - "Stage and validate release candidate" is unchanged: the setup is still `Scribe_<version>_x64-setup.exe` and the MSI `Scribe_<version>_x64_en-US.msi`.
   - Keep `app/src-tauri/tauri.conf.json`'s `version` as the single version (release-kit bumps it); `stage.ps1` reads everything else from it.
2. **`smoke-install`**: unchanged in what it runs: the native shell takes the Tauri app's `--self-test-transcribe <audio> <result>` (`Args::self_test`, the engine's shared `self_test`), with the same JSON and exit codes, the window hidden and no update check.
   Otherwise it starts as the installed copy does, as the Tauri app's self-test does: it takes the global hotkeys and adds the tray icon and the pill.
   The launch check still waits for the engine's "Update check (native): skipped" line in `logs\Scribe.log`, and for a native build also for the native shell's start line ("started (native shell") as the installed copy.
3. **A new required job, the bridge**: `native/installer/bridge.ps1` against the candidate's own setup and MSI, over the published Tauri release (a beta has no MSI, so its MSI scenario is skipped).
   `assemble` waits for it, so nothing is signed or published without it (`docs/NATIVE-PHASE3.md`, risk 7).
   It takes `-NoMsi` for a beta; any other build must give `-Msi`.
4. **`assemble`**: its condition names results.
   - It runs only for a stable build, when the Windows build and both install tests passed and the bridge passed (or was skipped in a Tauri build); `.github/scripts/beta/release-jobs.test.mjs` tries every job's condition for each kind of run.
   - It stops when the setup, the MSI or the SBOM is missing.
   - The gate refuses a manual run on a tag that picks another `windows_shell` than the tag push's (`.github/scripts/beta/release-inputs.mjs`); a tag has one concurrency group whatever the inputs.
5. **Signing (`sign-real`, `sign-throwaway`)**: the same steps; their condition now names `build-windows` and `assemble` succeeding, since the skipped bridge of a Tauri build would otherwise skip them (as `feed` and `publish` already did).
   `tauri signer sign --app-version <version>` signs any file; the spike proved the plugin's check accepts a native setup signed this way.
6. **`feed`**: unchanged in shape.
   `latest.json` keeps one entry, `platforms."windows-x86_64"`, with the native setup's URL and its signature.
   - Today's Tauri copies (the plugin fallback, `requireSignedVersion` on) take it: they look for `windows-x86_64-nsis`, then `windows-x86_64`, and accept a signature whose trusted comment names the feed's version.
   - Today's native updater (in the Tauri build since v0.18.0) takes it the same way (`updates.rs`: `windows-x86_64-nsis`, then `windows-x86_64`; the file name must start `Scribe_`; the version in the signature must match).
   - The native app's own updater (on in the installed copy since #299) reads the same feed with the same key and runs the setup with the same `/S /UPDATE /R /ARGS` arguments.
   - So the bridge release needs no feed change and no second entry; a `windows-x86_64-msi` entry stays out (MSI copies link to the release page, `updates.rs` `ManualReason::Msi`).
7. **`publish`**: unchanged.
8. **`beta.yml`**: calls `release.yml` with `flavor: beta`, so it builds the native setup with the same change; nothing else.

### Rollback

What can be done when a native `0.22.0` turns out bad, in the order to consider it:

1. **A native `0.22.1` that fixes it.**
   This is the normal answer: every copy is offered it at its next check, and a copy that cannot start takes it in safe mode after two failed starts.
2. **Make `v0.21.2` the "latest" release again** (the owner, on GitHub).
   The stable feed follows "latest", so copies still on the Tauri app stop being offered `0.22.0`.
   It moves nobody back: Scribe never installs an older version.
3. **A user goes back by hand**, by reinstalling `v0.21.2` (`docs/BETA.md`, "Going back to the release").
   While `0.22.0` is "latest", that copy installs it again unless "Install updates automatically" stays off.
4. **A Tauri `0.22.1` for everyone.**
   It is possible but not ready, and it is the last resort.
   A release tag builds the native app and nothing on the tag can ask for the other one, so it first needs a pull request that puts the default back to `tauri` in `release.yml`, `beta.yml` and `release-inputs.mjs`, with their tests.
   It must stay in `0.22.x`: `native-beta.mjs` passes a Tauri patch of a minor whose `X.Y.0` was released and refuses a Tauri `0.23.0`.
   `check-sbom.ps1` compares crate counts lock file by lock file, so the missing native crates do not look like a loss.
   **The updater putting a Tauri setup over a native install has never been tested**: the carry-over scenario uninstalls the native copy first, and the bridge job does not run for a Tauri build.
   Test that once before relying on it.

Until Phase 5 the Tauri Windows build stays buildable from the same commit (`npm run tauri -- build`).

## The order

1. The prepared pull requests merge after "gate ok" (given 2026-12-09); merging them releases nothing.
2. The lanes that end the native shell's "before the switch" list merge: launch at startup (#265), start-up and updates (the native updater installs, safe mode, the start counter), and #299, which makes the installed copy Scribe with no flag (hotkeys, updates, toasts under the real name, the pre-rebrand migration, the one-time backup).
3. #299's run-time rule (above) has replaced the `installed-data` feature.
4. `release.yml` changes as above, in one pull request, with a manual run of Release (throwaway key, publishes nothing) attached.
   A native beta may go out while stable builds are still Tauri, because a Tauri build of its version or of a newer minor is then refused (`docs/BETA.md`, "Once a native beta is out").
   Tauri patches of the older minor (`0.21.3`) stay possible and never reach a copy on the beta.
5. A beta (`0.X.0-rc.1`) built by `beta.yml`, which the owner installs over his own copy through "Get beta versions" (`docs/BETA.md`); he checks Task Manager (no WebView2 process), the memory, dictation, and that his Run value, shortcuts, history and settings are kept.
6. The switch of the default to `native`, then the stable release, `0.22.0`, behind his approval of the run in GitHub (`docs/BETA.md`, "Cutting a stable release" and "The owner's approval").

## Decisions

These stand at their defaults unless the owner says otherwise (2026-12-09).

| Decision | Default | Why |
| --- | --- | --- |
| Where the WebView2 folder is deleted | In the setup (built here), for NSIS installs; the native shell does nothing. | The setup runs once, after the old app has stopped; the shell would need a first-start step in `main.rs`, which three other lanes own. Traybay deletes it in the shell at each start until it is gone. |
| MSI copies and the WebView2 folder | Leave it (about the size of a browser profile) for MSI copies. | The MSI has no hooks, and MSI copies never update through the feed. If wanted, the native shell's first start can remove it later. |
| `smoke-install` transcription | Add a `--self-test-transcribe` flag to the native shell. | One flag keeps the release's end-to-end check as it is today. |
| The single-copy guard between a Tauri and a native copy | One guard (built, #299). | The installed native copy takes the Tauri app's guard (the bare identifier, `ThisCopy::single_copy_name`), so a Tauri copy and the installed native copy never run at once on one database and one set of hotkeys, and a launch goes to whichever runs. A test copy keeps a guard per data folder. |
| Pin the MSI UpgradeCode | Pin `bundle.windows.wix.upgradeCode` to `ADADDFC5-2E78-5900-BB3A-8E41A1CFDD54`. | It derives from `productName` alone today; pinning keeps it if the name ever changes. |
| An MSI copy updated through the feed | Unchanged (it gets a download link). | `docs/BUNDLE-BRIDGE.md`, "Findings outside the bridge itself". |

## What cannot be proved before the switch

- Signing: the job builds and installs unsigned setups; the updater signature of a native setup was proved by the spike with a throwaway key, and the real key is used only by `release.yml`'s approved job.
- The real updater flow end to end (a published Tauri copy downloading the native setup from the real feed) needs a release signed with the real key: the beta over the owner's copy is that proof.
- `/R` relaunch for a non-elevated user (`RunAsUser`), SmartScreen, Authenticode and antivirus: the runner is elevated, and no build is Authenticode-signed today either.
- Interactive and per-machine runs: every scenario is a silent per-user NSIS run or a quiet MSI run.
- Install folders beyond the job's: the default folder, Program Files for the MSI, and one shared folder (`C:\SharedApps`, with another tool's files and program under `bin`). Not run: a drive root or an empty `$INSTDIR` (the hooks skip every step there, checked by reading the script only), a folder on another drive, a network folder, or an NSIS folder with spaces in its path.
- Whether `RMDir /r` follows junctions: the only recursive delete left is the WebView2 folder's (`%LOCALAPPDATA%\com.natkins.scribe\EBWebView`), and no scenario puts a junction in it.
- The voice detector tool: the newest release (v0.20.0) predates `whisper-vad-speech-segments.exe`, so the tested setup lacks it (`stage.ps1 -AllowMissing`) until a release ships it; its model is in the tested setup.
- The installed copy being Scribe (#299), on a real desktop: a hotkey pressed and a dictation started by it (the job only asks Windows who holds the keys), a toast seen with Scribe's name and icon (the job checks the identifier sent as and the shortcut's), a real update installed by the native updater, and a real pre-rebrand user's data (only test folders).
- The uninstaller's own exit code: it hands over to its copy in `%TEMP%`, as from Installed apps, so the job checks what it leaves, not its code.

## Follow-ups after #299

Not in #299, each its own change:

- A second backup when a user goes back to the Tauri app and then switches again: the native marker stops it today.
- Users who still have only pre-rebrand data (`com.natkins.localdictate`): their first native start backs up nothing, since the migration runs after the backup step.
- The stale `<identifier>.native` credential a test copy may have left in Credential Manager is not removed.
- A "what's new" on the first native start.
