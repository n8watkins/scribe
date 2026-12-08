# Scribe's native shell

Scribe's Windows interface is moving from the Tauri web view to a native Slint app.
This folder is that app's shell: a binary that implements the engine's `Host` (`crates/scribe-core/src/host.rs`), starts the real engine with the desktop pieces of `crates/scribe-desktop`, and opens a Slint window.
There is no Tauri and no web view in it.

This is Stage 1a of Phase 3 (`docs/NATIVE-PHASE2.md` names the phases): the proof that the engine runs under a native shell.
It has one window that shows live engine state and nothing else.
The pill, the tray, the main window and every page are later stages.
Nothing here ships to users, and `release.yml` does not build it.

macOS and Linux keep the Tauri app.
The native shell is for Windows only; it compiles on Linux so that its tests run there.

## Layout

| Path | What |
|---|---|
| `Cargo.toml`, `Cargo.lock` | A Cargo workspace of its own, so Slint never changes the shipping app's lock file or features. The engine and the desktop pieces are path dependencies and stay members of the root workspace. The gallery (`gallery/`) is this workspace's second member and shares the lock file and `target/`; a command given `--manifest-path native/Cargo.toml` builds the shell alone, and a command run in `native/gallery` (or with `-p scribe-native-gallery`) builds the gallery. |
| `build.rs` | Compiles `ui/status.slint`, and fixes the version and flavor the shell reports. |
| `src/main.rs` | The program: the data folder check, the log, the single-copy guard, the window, the engine, the event loop, the exit path. |
| `src/data_folder.rs` | The rule that keeps the shell out of an installed Scribe's folders. |
| `src/host.rs` | `NativeHost`, the engine's `Host`. |
| `src/engine.rs` | Starts the engine in the Tauri shell's order, with no window, so tests start it headless. |
| `src/state.rs` | What the window shows, kept up to date from engine events. |
| `src/window.rs`, `src/win.rs` | The Slint window, and the Windows calls that show and hide it without taking the focus. |
| `src/shutdown.rs` | The engine's shutdown, run once and waited for at most 5 seconds. |
| `ui/status.slint` | The Stage 1a window. |
| `ui/proofs.slint`, `src/proof.rs` | The Stage 1c proof screen (`--proof-screen`): a History-like list, a search field and an editor on fixture rows, built from the kit. See "The Windows proofs" below. |
| `ui/shell.slint` | Exports both windows: a build script compiles one Slint file into the crate. |
| `scripts/proofs.ps1` | CI's keyboard, text entry, scaling and memory proofs on the proof screen. It refuses to run anywhere but a GitHub-hosted runner. |
| `ui/kit/`, `gallery/` | The widget kit (`ui/kit/README.md`) and its gallery: every control drawn headless, the golden pictures, and the comparison with today's window. |
| `scripts/smoke.ps1` | CI's run of the built exe. Never run it on a PC someone is using: it shows a window. |

## It runs only in a data folder of its own

Until the switch, the shell refuses to start in an installed Scribe's folders.
There it would open the user's real database, clips and models beside the shipping app.

- It needs `--data-dir <folder>` (or `SCRIBE_NATIVE_DATA_DIR`).
  Without one it exits with code 3 and the reason on stderr.
  A release build has no console on Windows, so the reason is also shown in a message box, unless nobody is there to close it: `--no-dialog`, `--exit-after-ms`, `SCRIBE_NATIVE_NO_DIALOG` or `CI` in the environment.
- It refuses a folder that is, is inside, or holds any folder of an installed Scribe or Scribe Dev: the data, cache and log folders, the install folder, the pre-rebrand folders (`com.natkins.localdictate` and `.dev`), and `~/.scribe`.
- On Windows it refuses anything but a plain path on a drive letter: a network share (also when a link or a mapped drive leads to one), a device path, a `\\?\` path that is not a disk, and a `:` after the drive letter (a file stream).
  Each of those can name an installed Scribe's folder in a spelling the comparison does not see through.
- `.` and `..` are applied to the path first, and links are resolved as far as the path exists, so another spelling of a refused folder is refused too.
- The check runs before anything is written, the log included.
- Everything goes under the one folder: `data/`, `cache/`, `logs/` and `home/`.
  The home folder is redirected too, so the dictation-state discovery file (`~/.scribe/control.json`) of an installed Scribe is never touched.
- The single-copy guard uses a name made from the data folder, so a test copy never meets an installed Scribe or another test copy.

`src/data_folder.rs` tests the rule, and `tests/refusal.rs` runs the built program against it.

## What it leaves out before the switch

Each of these would act on the installed Scribe or the user's system instead of this copy's folder.

- **Global hotkeys** are off unless the shell is started with `--hotkeys`.
  With them on, a test copy would take or answer the keys of the installed Scribe, and on Windows the engine's key watchers would start real dictations.
- **The sign-in entry** is never read or written.
  The entry is named after the product, so writing it would point the installed Scribe's entry at this copy.
- **Updates** are never checked or installed, and the start counter and safe mode are off.
  A test copy must never run a real signed setup over the real install.
- **The pre-rebrand data migration** is not run: it reads the real data folder.

Still shared with an installed Scribe, because the engine does not go through `Paths` for them: the GitHub token in the system's credential store, and the microphone.
The window can start neither a dictation nor a GitHub action.
Only `--hotkeys` or a remote command (`toggle`) sent to the running copy starts a dictation.

## The 19 `Host` calls

Real means the call does on this shell what it does on the Tauri shell.
Partial means it works for the one window Stage 1a has.
Stub means a clearly named function that does nothing or refuses.

| # | Call | State | What it does here |
|---|---|---|---|
| 1 | `emit` | Real | Every event goes to the shell's state (`state.rs`), which the window follows. Later screens read the same events. |
| 2 | `paths` | Real | This copy's folders, all under the data folder. |
| 3 | `flavor` | Real | Fixed at build time: Dev unless `SCRIBE_NATIVE_FLAVOR=stable`. |
| 4 | `update_tray_status` | Partial | The status word is shown in the window. The tray is Stage 2. |
| 5 | `update_engine_summary` | Partial | The speech-model line is shown in the window. The tray is Stage 2. |
| 6 | `sync_settings` | Stub (`sync_settings_stub`) | There is no tray menu yet, so there is no "Launch at startup" tick to set. |
| 7 | `open_dashboard` | Partial | Brings the one window to the front. The route is ignored: there are no pages yet. |
| 8 | `toggle_dashboard` | Partial | Hides the one window when it is in front, else brings it to the front. |
| 9 | `main_window_logical_size` | Real | The window's inner size, kept up to date by the window itself. |
| 10 | `app_version` | Real | Fixed at build time: `SCRIBE_NATIVE_VERSION`, else the engine crate's version. |
| 11 | `exit` | Real | Asks the event loop to end; the exit path then runs `Core::shutdown`. Callable from any thread. |
| 12 | `open_path` | Real | `scribe_desktop::open::path`. |
| 13 | `open_url` | Real | `scribe_desktop::open::link` (`https` only). |
| 14 | `notify` | Real | `scribe_desktop::notify::show`, under this shell's own name (`<identifier>.native`), never an installed Scribe's. |
| 15 | `register_shortcut` | Real with `--hotkeys` | `scribe_desktop::hotkeys`. Without `--hotkeys` it refuses with the reason. |
| 16 | `unregister_shortcut` | Real with `--hotkeys` | As 15. |
| 17 | `is_shortcut_registered` | Real with `--hotkeys` | As 15; `false` without it. |
| 18 | `launch_at_login` | Stub (`launch_at_login_stub`) | Always `false` before the switch. |
| 19 | `set_launch_at_login` | Stub (`set_launch_at_login_stub`) | Always refuses before the switch. |

Twelve are real (three of them only with `--hotkeys`), four are partial and three are stubs.

## Known gaps

- **A data folder the user chose in an installed Scribe is not refused.**
  Settings can move future data to a custom folder (`settings.data_dir`, `data_hygiene::effective_data_dir`).
  That folder is known only from the installed app's database, and the shell does not open that database, not even to read it: opening a live SQLite file can create files beside it, and the installed app's data is exactly what this copy must not touch.
  So do not pass such a folder as `--data-dir`.
- **The GitHub credential is shared with the installed app.**
  The engine names it after the flavor's identifier (`crates/scribe-core/src/note_sync.rs`, `core.flavor().identifier()`), not after the data folder, so a native Dev copy reads and would overwrite Scribe Dev's token.
  This must be solved before any stage that lets the user sign in to GitHub or set a repository.
- **The GPU probe writes a fixed file in the system's temporary folder**, `scribe-gpu-probe.wav` (`crates/scribe-core/src/gpu.rs`), outside the data folder and shared with an installed Scribe that probes at the same moment.
- A second launch that arrives while the first copy is still starting is dropped with a log line.
  The Tauri shell queues such launches until setup is done.
- Notifications are sent under a name of this shell's own and never as an installed copy, so on Windows they show as PowerShell's, without Scribe's name and icon.
  That is on purpose until the switch.
- Closing the window quits the shell, because there is no tray to go to yet.
- The exe has no icon, version details or manifest of its own yet.
- An update's setup is never started.
  If the engine ever hands one over, the shell logs an error and exits with a failure.

## Build and test

Run every build and test through `devguard slot -- <command>` on the owner's PC.

```
cargo fmt --manifest-path native/Cargo.toml --check
cargo clippy --manifest-path native/Cargo.toml --locked --all-targets -- -D warnings
cargo test --manifest-path native/Cargo.toml --locked
cargo build --manifest-path native/Cargo.toml --locked --release
```

`native/Cargo.lock` was made from the root `Cargo.lock` (copy it over, then let Cargo drop what the shell does not use and add Slint), so the engine runs on the same dependency versions here as in the shipping app.
Remake it the same way when the root lock moves; a fresh resolve would drift (it pulled a newer `rustls` with `aws-lc-sys`, which the shipping app does not use).

A release bumps the engine crate's version, which `native/Cargo.lock` records.
Run `cargo fetch --manifest-path native/Cargo.toml` first when `--locked` refuses for that reason; it updates only that entry.
CI does the same, then fails if the lock differs from the committed one in anything but the version lines of `scribe-core` and `scribe-desktop`.
Having release-kit bump `native/Cargo.lock` with the other version files (`.release.json`) would make that step unnecessary.

The tests run headless: the data folder rule, the built program's refusal, the host, the window on Slint's testing platform, and a start-up of the real engine in a temporary folder (`tests/startup.rs`), with no microphone and no model download.

Windows-only code (`src/win.rs` and the Windows halves of `scribe-desktop` and the engine) compiles only on Windows.
CI's "Native shell (Windows)" job builds and tests it, then runs the release exe on the runner with `scripts/smoke.ps1`.

To build for Windows from WSL, the target folder must be on the Windows drive:

```
cargo.exe build --release --locked --manifest-path <\\wsl.localhost\...\native\Cargo.toml> --target-dir <C:\...\target>
```

Never start the built exe on the owner's desktop outside a hands-off window.

## The Windows proofs

Stage 1c (`docs/NATIVE-PHASE3.md`) proves on a hosted Windows runner what the Slint trial left open.
The workflow is `.github/workflows/native-proofs.yml`, "Native proofs (Windows)", with two jobs.

- **Window** builds the release exe and runs `scripts/proofs.ps1` on the proof screen with real synthesized keys and mouse (SendInput), reading the window back through UI Automation: keyboard reach of the list, text entry in the editor, the window at 100, 125, 150 and 200 percent, a change of scale while it is open, and memory with the window never opened, open and closed.
  It writes `report.json`, pictures and the accessibility tree as the `native-proofs-window` artifact, and fails when a check fails.
- **Look** builds today's app with WebView2's debugging port, attaches the gallery's capture to its real window, draws the kit in the fonts WebView2 drew, and measures every pair (`gallery/web/capture.mjs --cdp`, `measure.mjs`); the artifact is `native-proofs-look`.
  It is a comparison, not a gate: the fonts come from the runner's Windows image, so its pictures are not golden pictures.
  The golden pictures stay the Linux ones, drawn in bundled fonts.

`gallery/web/proofs-page.mjs` builds the owner's page from the two artifacts of a run (`gh run download <run id>`).

The proof screen's keyboard path is also tested headless on every platform (`tests/proof.rs`).
`tests/proof_picture.rs` writes a picture of the screen from the real backend; it needs a display, so it is ignored unless asked for, and on Linux it runs on a virtual display (`xvfb-run`), never on a desktop someone is using.

To have the open proof window told its scale changed, as a move to another monitor tells it, write the new DPI (`144` for 150%) to `proof-dpi.txt` in the data folder; the window reads and deletes the file.

## Options

| Option | What it does |
|---|---|
| `--data-dir <folder>` | The folder this copy keeps everything in. Required. |
| `--hotkeys` | Registers the global hotkeys. |
| `--exit-after-ms <n>` | Quits through the usual exit path after this long, for runs with nobody at the keyboard. Implies `--no-dialog`. |
| `--no-dialog` | Never shows a message box (a refusal is then on stderr and in the exit code only). |
| `--proof-screen` | The Stage 1c proof screen is this copy's window. Closing it destroys the window and leaves the shell running; `show` from a second launch opens it again; with `--minimized` it starts closed. |
| `toggle` and the other remote commands | Passed to the running copy of the same data folder, as with the Tauri app. |

Build-time settings: `SCRIBE_NATIVE_FLAVOR` (`dev` or `stable`) and `SCRIBE_NATIVE_VERSION` (a Dev build's own version).
