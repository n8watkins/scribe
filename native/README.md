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
| `Cargo.toml`, `Cargo.lock` | A Cargo workspace of its own, so Slint never changes the shipping app's lock file or features. The engine and the desktop pieces are path dependencies and stay members of the root workspace. |
| `build.rs` | Compiles `ui/status.slint`, and fixes the version and flavor the shell reports. |
| `src/main.rs` | The program: the data folder check, the log, the single-copy guard, the window, the engine, the event loop, the exit path. |
| `src/data_folder.rs` | The rule that keeps the shell out of an installed Scribe's folders. |
| `src/host.rs` | `NativeHost`, the engine's `Host`. |
| `src/engine.rs` | Starts the engine in the Tauri shell's order, with no window, so tests start it headless. |
| `src/state.rs` | What the window shows, kept up to date from engine events. |
| `src/window.rs`, `src/win.rs` | The Slint window, and the Windows calls that show and hide it without taking the focus. |
| `src/shutdown.rs` | The engine's shutdown, run once and waited for at most 5 seconds. |
| `ui/status.slint` | The Stage 1a window. |
| `ui/kit/`, `gallery/` | The widget kit and its gallery, owned by another lane. |
| `scripts/smoke.ps1` | CI's run of the built exe. Never run it on a PC someone is using: it shows a window. |

## It runs only in a data folder of its own

Until the switch, the shell refuses to start in an installed Scribe's folders.
There it would open the user's real database, clips and models beside the shipping app.

- It needs `--data-dir <folder>` (or `SCRIBE_NATIVE_DATA_DIR`).
  Without one it exits with code 3 and the reason on stderr.
- It refuses a folder that is, is inside, or holds any folder of an installed Scribe or Scribe Dev: the data, cache and log folders, the install folder, and `~/.scribe`.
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
| 14 | `notify` | Real | `scribe_desktop::notify::show`, sent as the flavor's identifier. |
| 15 | `register_shortcut` | Real with `--hotkeys` | `scribe_desktop::hotkeys`. Without `--hotkeys` it refuses with the reason. |
| 16 | `unregister_shortcut` | Real with `--hotkeys` | As 15. |
| 17 | `is_shortcut_registered` | Real with `--hotkeys` | As 15; `false` without it. |
| 18 | `launch_at_login` | Stub (`launch_at_login_stub`) | Always `false` before the switch. |
| 19 | `set_launch_at_login` | Stub (`set_launch_at_login_stub`) | Always refuses before the switch. |

Twelve are real (three of them only with `--hotkeys`), four are partial and three are stubs.

## Known gaps

- A second launch that arrives while the first copy is still starting is dropped with a log line.
  The Tauri shell holds such launches until setup is done.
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

The tests run headless: the data folder rule, the built program's refusal, the host, the window on Slint's testing platform, and a start-up of the real engine in a temporary folder (`tests/startup.rs`), with no microphone and no model download.

Windows-only code (`src/win.rs` and the Windows halves of `scribe-desktop` and the engine) compiles only on Windows.
CI's "Native shell (Windows)" job builds and tests it, then runs the release exe on the runner with `scripts/smoke.ps1`.

To build for Windows from WSL, the target folder must be on the Windows drive:

```
cargo.exe build --release --locked --manifest-path <\\wsl.localhost\...\native\Cargo.toml> --target-dir <C:\...\target>
```

Never start the built exe on the owner's desktop outside a hands-off window.

## Options

| Option | What it does |
|---|---|
| `--data-dir <folder>` | The folder this copy keeps everything in. Required. |
| `--hotkeys` | Registers the global hotkeys. |
| `--exit-after-ms <n>` | Quits through the usual exit path after this long, for runs with nobody at the keyboard. |
| `toggle` and the other remote commands | Passed to the running copy of the same data folder, as with the Tauri app. |

Build-time settings: `SCRIBE_NATIVE_FLAVOR` (`dev` or `stable`) and `SCRIBE_NATIVE_VERSION` (a Dev build's own version).
