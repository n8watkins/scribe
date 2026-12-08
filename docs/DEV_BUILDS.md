# Scribe Dev (retired)

Scribe Dev was a second app (`Scribe Dev`, identifier `com.natkins.scribe.dev`) with its own data and its own update feed, `releases/download/dev/latest-dev.json`, built and published by the Release workflow with `flavor: dev` and `publish_dev`.
On 2026-12-07 the owner retired it in favor of the beta channel ("we're dropping dev, so we can drop dev and move to beta in the same release").
A separate app could not rehearse an update over a real install; a beta version is the real Scribe, installed over the user's own copy when they opt in.
Stable and beta versions are described in [BETA.md](BETA.md).

## What changed

- The Release workflow no longer builds or publishes Scribe Dev: its `flavor` and `publish_dev` inputs and its "Publish dev channel build" job are gone.
- Nothing new is written to the `dev` pre-release.
  The release and its files (`latest-dev.json` naming `0.16.4-75`, the `0.16.4-75` setup, its signature, MSI, SBOM and checksums) stay on GitHub until the owner decides to delete them; deleting a release needs his word.
- The `tauri:dev-flavor` npm script, which built a local Scribe Dev, is gone.

## What is still there, and why

The engine still knows the Dev flavor (`Flavor::Dev` in `crates/scribe-core/src/host.rs`), and `app/src-tauri/tauri.dev-flavor.conf.json` still exists, because two CI jobs build a Dev-flavored test copy that is never published:

- the Windows end-to-end job (`.github/workflows/e2e-windows.yml`, `app/e2e/windows/run.py`) drives a Scribe Dev build with the test audio input, its own data folders, its own hotkey defaults and `~/.scribe/control.dev.json`;
- the update test job (`.github/workflows/updater.yml`) builds Scribe Dev 0.98.0 to prove a Dev copy reads only its own feed, and signs a setup under Scribe Dev's file name to prove Scribe refuses it.

Removing the flavor touches the identifiers, folders, hotkey defaults, log names, single-instance names, discovery files, the CLI and the MCP server, and both jobs above; that is more than a deletion, so it is a follow-up of its own (below).

The proof that the native updater installs with no fallback stays: the update test job's "new to newer" and beta scenarios require the log line `Update installed (native)`, the end-to-end job's update scenario installs a Dev-flavored setup (which has no fallback), the engine test `scribe_dev_has_no_fallback` stays, and on the owner's PC Diagnostics shows which path installed each update.

## A copy of Scribe Dev that is already installed

The owner has Scribe Dev 0.16.4-75.
It keeps working as it does today: it reads `latest-dev.json`, which still names 0.16.4-75, so it says it is up to date and never updates again.
It uses its own data (`%APPDATA%\com.natkins.scribe.dev`, `%LOCALAPPDATA%\com.natkins.scribe.dev`) and its own hotkey (Ctrl+Shift+\`), so it never touches stable Scribe.
If the `dev` release is ever deleted, its checks fail quietly ("Could not read the latest release" in General, Updates) and it still runs.

What to do: uninstall it (Windows Settings, Apps, Installed apps, Scribe Dev, Uninstall).
Its data folders stay after an uninstall and can be deleted by hand once nothing in them is wanted.
To try new versions early, turn on "Get beta versions" in stable Scribe instead.

## Follow-up: remove the Dev flavor from the code

One pull request, after the end-to-end job runs on stable Scribe:

- `app/e2e/windows/run.py`, `app/e2e/windows/fake_installer.cs` and `.github/workflows/e2e-windows.yml`: drive a stable build (its identifier, folders, hotkey defaults and `control.json`); the job's update scenario then installs a stable-named setup.
- `.github/workflows/updater.yml`, `.github/scripts/updater/run.ps1`: drop the Dev build and its scenario; keep the refusal of a setup signed under another product's file name with any other name.
- `crates/scribe-core/src/host.rs` (`Flavor`), `paths.rs`, `updates.rs` (the Dev feed, `scribe_dev_has_no_fallback`), `settings.rs` and `settings_store.rs` (`dev_hotkeys_seeded`, kept readable in saved settings), `hotkeys.rs`, `autostart.rs`, `status_file.rs`, `state_server.rs`, `dictation_state.rs`, `diagnostics.rs`, `gpu.rs`, `whisper*.rs`, `model_manager.rs`, `note_sync.rs`, `github_oauth.rs`, `release_notes.rs`, `replacements_file.rs`, `self_test.rs`, `test_audio.rs`, `output.rs`, `data_hygiene.rs`, `core.rs`.
- `crates/scribe-desktop`: `logging.rs`, `notify.rs`, `autostart.rs`, `instance/*.rs`, its tests.
- `app/src-tauri`: `lib.rs`, `tauri_host.rs`, `tray.rs`, `update_fallback.rs`, `commands/{hotkeys,shell,sync}.rs`, `tests/{models,tauri_host}.rs`, and `tauri.dev-flavor.conf.json` itself.
- `app/src`: `App.tsx` (the Dev title bar), `backend.ts` and `views/Developer.tsx` (Scribe Dev's "Load production defaults" hotkeys).
- `cli/src/{discovery,config,main}.rs`, `cli/README.md`, `integrations/mcp-server/src/{discovery,config,index}.ts`, its test and README: stop looking for `control.dev.json`.
- Docs that describe the Dev flavor as the test vehicle: `docs/NATIVE-PHASE2.md` (steps 1 to 7 as built), `docs/V1_WINDOWS_QA_CHECKLIST.md`, `docs/integrations/dictation-state-contract.md`, `docs/SETTINGS-MAP.md`, `docs/CORE-SPLIT.md`.
- `.github/workflows/installer-upgrade.yml`: drop `tauri.dev-flavor.conf.json` from its paths.
- The `dev` pre-release on GitHub: delete it on the owner's word.
