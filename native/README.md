# Scribe's native shell

This is Scribe's native Windows app, built with Slint, which takes the place of the Tauri app and its web view.
This folder is the app's shell: a binary that implements the engine's `Host` (`crates/scribe-core/src/host.rs`), starts the real engine with the desktop pieces of `crates/scribe-desktop`, and opens a Slint window.
There is no Tauri and no web view in it.

It has every page, the floating pill, the tray icon and the update screens, all on the real engine; what differs from the Tauri app is in `docs/PARITY.md`, and how it was built is in `docs/NATIVE-PHASE3.md`.

**It is what Scribe's stable release ships on Windows from `0.22.0` on.**
`v0.21.2` is the last stable release with the Tauri app, and the first native beta was `0.22.0-rc.1` (`docs/BETA.md`).
`release.yml` and `beta.yml` build the native app unless they are started by hand with `windows_shell=tauri`; the switch, and the way back from it, are in `docs/NATIVE-PHASE4.md`.

It is for Windows only, and compiles on Linux so that its tests run there.
The macOS and Linux versions are the Tauri app, and are paused.

## Layout

| Path | What |
|---|---|
| `Cargo.toml`, `Cargo.lock` | A Cargo workspace of its own, so Slint never changes the shipping app's lock file or features. The engine and the desktop pieces are path dependencies and stay members of the root workspace. The gallery (`gallery/`) is this workspace's second member and shares the lock file and `target/`; a command given `--manifest-path native/Cargo.toml` builds the shell alone, and a command run in `native/gallery` (or with `-p scribe-native-gallery`) builds the gallery. |
| `build.rs` | Compiles `ui/shell.slint`, and fixes the version and flavor the shell reports. On Windows it gives the shell's exe (only) what tauri-build gives today's `Scribe.exe`: the version information (product name and publisher read from the Tauri configs, version), the app icon, an application manifest (`windows/scribe.exe.manifest`: Common Controls v6, per-monitor DPI awareness v2, `asInvoker`) and the Visual C++ runtime linked in. `scripts/exe-resources.ps1` checks the built exe for all of it in CI. |
| `src/main.rs` | The program: the data folder check, the log, the single-copy guard and the launches held while it starts, the start guard and safe mode, the window, the engine, the launch update check, the event loop, the exit path. |
| `src/data_folder.rs` | The rule that keeps the shell out of an installed Scribe's folders. |
| `src/host.rs` | `NativeHost`, the engine's `Host`. |
| `src/engine.rs` | Starts the engine in the Tauri shell's order, with no window, so tests start it headless. |
| `src/state.rs` | What the window shows, kept up to date from engine events. |
| `src/window.rs`, `src/win.rs` | The main window: built when it opens and destroyed when it closes, where it goes on screen, its theme, its pages, search and dialogs, and what closing it does. The Windows calls that show and hide it (and the pill) without taking the focus, the monitors' work areas, the subclass that keeps the pill's tool window style when winit rewrites it, and the pill's click-through while a full-screen app is in front, as today's pill. |
| `ui/frame/`, `src/nav.rs`, `src/settings_search.rs`, `src/placement.rs` | The main window's frame (`frame.slint`: the title bar, the sidebar, the search, the dialogs, and in `slots.slint` the update screens' places, filled with Stage 5's "What's new" line, an "Update v…" button and the full-window update screen, which keeps the keyboard inside it); its pages and routes, its settings search, and its size and place. The tests hold every page reachable and every setting findable by search. |
| `ui/pill.slint`, `src/pill.rs`, `src/pill_window.rs` | The floating pill: what it shows, decided from the engine's events as `app/src/PillApp.tsx` decides it (`pill.rs`, no toolkit), and its window, sized, placed, shown and hidden as the Tauri pill's (`pill_window.rs`). |
| `ui/listening-mark.slint`, `src/mark_window.rs` | The mark of all-day listening: a small round window that always says what the microphone is doing. It is static, so it costs nothing while nothing changes; its one timer takes "Recording room" away after ten seconds. Golden pictures: `tests/listening-mark-goldens/`. Nothing shows it until all-day listening has its pages. |
| `ui/listening-question.slint`, `src/question_window.rs` | The card with what all-day listening asks (the guest check, the call question, "Are you still here?"), beside the mark, for when Scribe's window is closed. Its words and answers are the Timeline's (`scribe_core::ambient::shown`). It is never activated, waits while a full-screen app is in front, and goes as soon as the question is over; only "Are you still here?" stays a moment after a touch of the PC answered it, for the click that was on its way. Nothing in it moves meanwhile. Golden pictures: `tests/listening-question-goldens/`. |
| `src/floating.rs` | What the pill, the mark and the card share as small windows over other apps: made off the screen, moved and sized through Windows, a drag that ends where the button went up, and staying out of the way of a full-screen app. |
| `src/wave.rs`, `src/place.rs` | The pill's waveform (fed the engine's microphone levels) and where it and the mark go on screen, from the Slint trial. |
| `src/tray_menu.rs`, `src/tray.rs` | The tray menu's items and what each does (`tray_menu.rs`, tested on every system), and the Windows tray icon (`tray.rs`, the `tray-icon` crate the Tauri tray uses). |
| `src/tray_picture.rs` | The tray icon's picture: a plain microphone, white on a dark taskbar and dark on a light one, drawn at the exact size Windows asks for. `win.rs` (`taskbar_look`, `watch_taskbar`) reads the taskbar's theme and scale and has the icon drawn again when Windows says that they changed; nothing polls. Golden pictures: `tests/tray-goldens/` (`tests/tray_pictures.rs`). The app's own icon stays the blue one. |
| `src/shutdown.rs` | The engine's shutdown, run once and waited for at most 5 seconds, after a quit has taken the windows off the screen and waited at most 5 seconds more for the GitHub backup page's work (`run_after`, `quit_wait`; none at the end of the Windows session; closing to the tray never waits), and what the exit does after it (`after_engine_stopped`: the start guard, an update's setup, a restart in place). |
| `ui/proofs.slint`, `src/proof.rs` | The Stage 1c proof screen (`--proof-screen`): a History-like list, a search field and an editor on fixture rows, built from the kit. See "The Windows proofs" below. |
| `ui/shell.slint` | Exports every window: a build script compiles one Slint file into the crate. |
| `scripts/dictation.ps1` | CI's hands-off dictation through the pill and the tray, with the test-only audio input (`--features e2e-audio`). It refuses to run anywhere but a GitHub-hosted runner. See "The Windows proofs" below. |
| `scripts/proofs.ps1` | CI's keyboard, text entry, scaling and memory proofs on the proof screen. It refuses to run anywhere but a GitHub-hosted runner. |
| `scripts/frame.ps1` | CI's proofs of the main window's frame with real keys and mouse. It refuses to run anywhere but a GitHub-hosted runner. |
| `ui/kit/`, `gallery/` | The widget kit (`ui/kit/README.md`) and its gallery: every control drawn headless, and the golden pictures. `gallery/web/icons.mjs` writes the kit's icon files. |
| `ui/update/`, `src/update_view.rs` | Stage 5, the update screens: the Updates card of General, the full-window update screen and the "What's new" line (`ui/update/*.slint`, in `shell.slint`'s compile unit since the frame places them; `src/lib.rs` names their part `update_ui`). `update_view.rs` maps the engine's `UpdateSnapshot` to what they show, in today's words (`show_in_frame` for the main window), and sends the user's actions to the engine's commands through the `UpdateEngine` trait (`CoreUpdates` on the real `Core`; a proof run's `FixtureEngine`, which needs no network; fakes in the tests); `update_view/fixtures.rs` has every state. Golden pictures: `tests/update-goldens/` (`tests/update_pictures.rs`). Keyboard and accessibility: `tests/update_screens.rs`; the full-window screen's Tab walk in the main window: `tests/update_trap.rs`. Release notes with **bold**, `code` and links are laid out word by word (`ui/update/flow.slint`; the words and where lines may break come from `update_view::words`; `docs/NATIVE-PHASE3.md`, "Rich release notes"), with golden pictures at 100, 125 and 150 percent. In real windows: `src/bin/scribe-update-proof.rs`. See `docs/NATIVE-PHASE3.md`, "Stage 5 results". |
| `ui/pages/`, `src/pages.rs`, `src/pages/` | Stage 4, the pages. `ui/pages/host.slint` shows the open page in the frame's page area (`PageHost`, by `PageKind`) and a page's own pop-up over the window (`PageOverlays`). One page each: `ui/pages/<page>.slint` with its global (`HistoryData`), and `src/pages/<page>.rs` with `engine.rs` (what it asks of the engine: a trait, the real engine's answers, the Tauri command bodies they copy), `model.rs` (what it shows, no toolkit), `show.rs` (onto Slint, controls back), `fixtures.rs` (invented data, a fixture engine for the proofs) and `tests.rs`. History is the first (`docs/NATIVE-PHASE3.md`, "Stage 4, History"); its proofs are `tests/history.rs` (headless), `tests/history_engine.rs` (the real engine), `tests/history_pictures.rs` with `tests/history-goldens/` (golden pictures, one scene also at 125 and 150 percent) and `scripts/history.ps1` (Windows). |
| `scripts/proof-kit.ps1` | What the main window's Windows proofs share (`frame.ps1`, `history.ps1`): the Windows calls, the report, keys and mouse, the shell, UI Automation, pictures and memory. |
| `scripts/smoke.ps1` | CI's run of the built exe. Never run it on a PC someone is using: it shows a window. |
| `scripts/stage6.ps1` | CI's Stage 6 checks over every page (`$STAGE6_PAGES`, one line a page): the whole Tab round and back, the focus drawn, Escape and dialogs, names, live regions and their announcements, headings, High Contrast (on History, and with `-ContrastEveryPage` on every page), and the lost-keys sequence. The end-to-end half is `app/e2e/windows/run.py --native-data-dir`. See `docs/NATIVE-PHASE3.md`, "Stage 6 results". |

## The installed copy, and every other copy

One rule decides, once at start and before anything is written, whether this copy is Scribe (`src/this_copy.rs`, `ThisCopy`):

- **The installed copy** is the exe an installer put in place, run plainly.
  It is `<product>.exe` (`Scribe.exe` or `Scribe Dev.exe`) in a folder an installer recorded for the product (`scribe_core::autostart::is_installed_copy`: the NSIS or MSI install folder in the registry, per user or per machine, Windows only), and its command line names no data folder and no proof: no `--data-dir`, no `--proof-screen`, no `--frame-proof`.
  `SCRIBE_NATIVE_DATA_DIR` alone never makes it a test copy: for the installed exe it is ignored, with a warning in the log, so a variable left in the environment cannot move the installed Scribe off the user's data. An empty value never counts.
  It is the rule the sign-in entry and the GitHub sign-in already used (`host::sign_in_for`), now shared by every switch-time gate.
- **Every other copy is a test copy**: a development build, a copied or portable exe, a CI runner's artifact, and any run with a data folder of its own or a proof, even of the installed exe.
  A run that names a data folder or a proof is a test copy before the registry is read.

No build feature takes part: a release build and a development build follow the same rule.
`src/this_copy.rs` and `src/data_folder.rs` test it both ways.

The installed copy runs in the installed Scribe's own folders for its flavor, exactly as the Tauri app resolves them (`Paths::resolve`), and is Scribe in every way listed in "What only the installed copy does" below.
A test copy behaves as every copy did before the switch: the next section, and its flags (`--hotkeys`, `--updates`).
So a developer's build and the owner's trial copy (started with `--hotkeys --minimized` on a data folder of its own) are unaffected.

## A test copy runs only in a data folder of its own

A test copy refuses to start in an installed Scribe's folders.
There it would open the user's real database, clips and models beside the installed app.

- It needs `--data-dir <folder>` (or `SCRIBE_NATIVE_DATA_DIR`).
  Without one it exits with code 3 and the reason on stderr: first in plain words (this copy is not the one an installer put in place, so it did not open the user's data, and Scribe can be installed again from the releases page), then the developer's hint with the flag.
  A release build has no console on Windows, so the reason is also shown in a message box, unless nobody is there to close it: `--no-dialog`, `--exit-after-ms`, `SCRIBE_NATIVE_NO_DIALOG` or `CI` in the environment.
- It refuses a folder that is, is inside, or holds any folder of an installed Scribe or Scribe Dev: the data, cache and log folders, the install folder, the pre-rebrand folders (`com.natkins.localdictate` and `.dev`), and `~/.scribe`.
- On Windows it refuses anything but a plain path on a drive letter: a network share (also when a link or a mapped drive leads to one), a device path, a `\\?\` path that is not a disk, and a `:` after the drive letter (a file stream).
  Each of those can name an installed Scribe's folder in a spelling the comparison does not see through.
- `.` and `..` are applied to the path first, and links are resolved as far as the path exists, so another spelling of a refused folder is refused too.
- The check runs before anything is written, the log included.
- Everything goes under the one folder: `data/`, `cache/`, `logs/` and `home/`.
  The home folder is redirected too, so the dictation-state discovery file (`~/.scribe/control.json`) of an installed Scribe is never touched.
- The single-copy guard uses a name made from the data folder, so a test copy never meets an installed Scribe or another test copy.
  The installed copy uses the Tauri app's own name (the bare identifier), so the two never run at once and a launch goes to whichever runs (`ThisCopy::single_copy_name`).

`src/data_folder.rs` tests the rule, and `tests/refusal.rs` runs the built program against it.

## What only the installed copy does

Each of these acts on the user's system or as the installed Scribe, so the installed copy does it with no flag, and a test copy only when asked or never.
The installed copy logs which it is right after its start line: "This is the installed copy: global hotkeys on, updates on, notifications as com.natkins.scribe" (a test copy says "This is a test copy" and what its flags turned on).

- **Global hotkeys**: the installed copy always registers them, as the Tauri app does (`ThisCopy::hotkeys`); it can never be in the hotkeys-off state, so Home's "Started without --hotkeys" line never shows there (`tests/installed_copy.rs`).
  A test copy registers them only with `--hotkeys`.
  With them on, a test copy would take or answer the keys of the installed Scribe, and on Windows the engine's key watchers would start real dictations.
- **Updates**: the installed copy's updater acts as the Tauri app's does, with the same settings (beta channel, automatic checks, automatic installs) and the same feeds (`scribe_core::updates`, shared): the launch check and its install when "Install updates automatically" is on, the check every six hours (`updates::spawn`), safe mode after two starts in a row that never got healthy (a check, a download and a setup before any window, `scribe_desktop::start::StartRecord::run_safe_mode`), the Updates card's Install, and starting an update's setup at exit (`updates::launch_pending_logged`, then a restart in place if it does not start).
  A test copy does all that only with `--updates`: it must never run a real signed setup over the real install.
  Without it, the Updates card's Install button is refused before anything is downloaded, and the card says "Installing updates is off in this copy. Start it with --updates to install." (`update_view::CoreUpdates::new`).
  A setup handed over anyway at exit is never started: the shell logs it and exits with a failure.
  The card's own checks (its button and the check when the window comes to the front, as today's) read the feed either way; they install nothing.
  The start counter itself always runs on Windows (`cache/start-count`, in this copy's folder), as does the watch for the end of the Windows session; with too many failed starts in a test copy without `--updates`, the shell logs that safe mode is off and starts normally.
  The Tauri app's plugin fallback for a failed native install is not in this shell.
- **The pre-rebrand data migration** runs in the installed copy as in the Tauri app (`scribe_core::rebrand`, shared; `ThisCopy::start_options`): it looks for `com.natkins.localdictate` (or `.dev`) next to the data folder, copies it in once (the migration's own marker keeps it from running again) and the clean-up thread then removes the old folder.
  A test copy runs it only with `--updates`, because its clean-up deletes a folder; there the old folder is looked for inside the folder this copy was given (the rule above refuses a folder that holds a real one).
  Its log lines name the folders by kind ("the old data folder"), never by path, and an update's setup (at exit or in safe mode) is logged by its file name only; the Tauri app's lines keep the full paths.
- **Notifications** go out as the installed Scribe: the AppUserModelID is the bundle identifier (`com.natkins.scribe`, or `.dev`), the one the Tauri app sends as and the installer's Start menu shortcut carries, so Windows shows them with Scribe's name and icon under Scribe's notification settings (`ThisCopy::notification_sender`).
  A test copy sends under a name of its own (`<identifier>.native`), never as an installed Scribe, so on Windows its toasts show as PowerShell's.
- **The sign-in entry** (Launch at startup) is written only by the installed copy (`host::sign_in_for`).
  A test copy never reads the entry at start, on tray hover or on window focus; but in a release build a click on "Launch at startup" still lets the engine read the `Run` and `StartupApproved` values (`autostart::apply`) before the host refuses.
  The entry is named after the product, so writing it would point the installed Scribe's entry at this copy.
  The installed copy writes the Tauri app's value (`HKCU\...\CurrentVersion\Run`, named `Scribe` or `Scribe Dev`, `"<exe>" --minimized`) at its own exe, runs `autostart::reconcile_at_launch` at start (which rewrites an entry whose program is gone, and leaves one that starts another existing exe alone until the user turns the setting on), re-reads Windows' Startup apps switch on tray hover and window focus (`tray_menu::follow_windows_switch`), and never removes a value that starts another existing program; one whose program is gone is removed when turned off, as the Tauri app does (`scribe_desktop::autostart::SignInEntry`).
- **The backup at the switch** (`scribe_core::before_native`, shared by both apps): the installed copy's first start on data the Tauri app last wrote copies the database (through SQLite's online backup, from a read-only connection, or once more from one that can recover a write-ahead log a stopped Tauri app left; checked with `PRAGMA quick_check`, one self-contained file) and, before it, `replacements.txt` to `before-native\` in the data folder (`%APPDATA%\com.natkins.scribe\before-native\`), once, before the engine opens anything.
  `native-switch.json` beside it records what happened: taking (written before anything is copied), taken (with the version and the time), nothing to keep (no database yet), failed (with the number of attempts), given up, or removed.
  A copy already there with no "taken" recorded counts as taken and is never copied over or removed by a failed attempt; and once the native engine has touched the data (`native-switch.opened`, written before the migration and `Database::open`; "gave-up" in the state file when the marker cannot be written) no backup is ever taken.
  A failed backup never stops the start: it is logged by kind (never a path or file contents) and tried again at the next start, at most three times in all.
  The backup is removed at the first start at least 30 days after it was taken, whatever the version, never earlier (a clock set back keeps it); only its own named files go, and the folder only once it is empty.
  It holds dictated history, so what leaves the history leaves it, in both apps (the engine's database code does it): "Clear history", "Clear notes", "Last transcript" and turning History off remove the whole copy; deleting, editing or restoring over an entry deletes that entry's row from it, and the history and notes windows trim it the same way (on a thread of their own, so a save never waits), each with secure delete and a `VACUUM` so no removed text stays in the file. A copy that cannot be edited is removed whole.
  Your data names it under "On this device" with the day it was taken, its size, what reaches it from the history, and "Remove now", which asks first.
  A test copy never takes it.

A test copy of this shell never reads, refreshes or deletes the installed Scribe's GitHub sign-in.
The engine keeps the token in the system's credential store under `Host::credential_service`: the plain identifier (the Tauri app's entry) in the installed copy, which is meant to use the app's own entry, and `<identifier>.native`, an entry of its own, in every other copy (see "Switching over: the GitHub sign-in" below).
Sharing one entry between two running apps would break both: GitHub's refresh tokens are single-use, so each app's refresh would sign the other out.

Still shared with an installed Scribe: the microphone.
In a test copy a dictation starts from the tray menu's "Start Dictation", `--hotkeys`, or a remote command (`toggle`) sent to the running copy; it records the microphone, as an installed Scribe's does.

## The 20 `Host` calls

Real means the call does on this shell what it does on the Tauri shell.
Stub means a clearly named function that does nothing or refuses.

| # | Call | State | What it does here |
|---|---|---|---|
| 1 | `emit` | Real | Every event goes to the shell's state (`state.rs`), which the window follows. Later screens read the same events. |
| 2 | `paths` | Real | This copy's folders, all under the data folder. |
| 3 | `flavor` | Real | Fixed at build time: Dev unless `SCRIBE_NATIVE_FLAVOR=stable`. |
| 4 | `update_tray_status` | Real | The tray tooltip's status word ("Scribe Dev - Recording"), also shown in the window. |
| 5 | `update_engine_summary` | Real | The tray tooltip's speech-model line, also shown in the window. |
| 6 | `sync_settings` | Real | The tray menu's "Launch at startup" check mark follows the stored setting. |
| 7 | `open_dashboard` | Real | Opens the main window in front, on the route's page (Home when none is named). |
| 8 | `toggle_dashboard` | Real | Closes the main window to the tray when it is in front, else opens it in front on Home. |
| 9 | `main_window_logical_size` | Real | The open window's inner size, kept up to date by the window itself; none while it is closed. |
| 10 | `app_version` | Real | Fixed at build time: `SCRIBE_NATIVE_VERSION`, else the engine crate's version. |
| 11 | `exit` | Real | Asks the event loop to end; the exit path then runs `Core::shutdown`. Callable from any thread. |
| 12 | `open_path` | Real | `scribe_desktop::open::path`. |
| 13 | `open_url` | Real | `scribe_desktop::open::link` (`https` only). |
| 14 | `notify` | Real | `scribe_desktop::notify::show`: as Scribe (the bundle identifier, the AppUserModelID of the Start menu shortcut) in the installed copy; under this shell's own name (`<identifier>.native`) in a test copy, never an installed Scribe's. |
| 15 | `register_shortcut` | Real in the installed copy, and in a test copy with `--hotkeys` | `scribe_desktop::hotkeys`. A test copy without `--hotkeys` refuses with the reason. |
| 16 | `unregister_shortcut` | As 15 | As 15. |
| 17 | `is_shortcut_registered` | As 15 | As 15; `false` in a test copy without `--hotkeys`. |
| 18 | `launch_at_login` | Real in the installed copy | Whether the `Run` value starts this exe and Windows' Startup apps switch is on (`SignInEntry`); `false` in any other copy. |
| 19 | `set_launch_at_login` | Real in the installed copy | Writes this exe's `Run` value, or removes it when it starts this exe; any other copy refuses (`SIGN_IN_REFUSED`). |
| 20 | `credential_service` | Real | The plain identifier in the installed copy (the sign-in entry is allowed: the exe is the installed Scribe and the run is not a test copy's, `sign_in_for`); `<identifier>.native` in every other copy, the GitHub sign-in's own entry, never the installed Scribe's. |
| 21 | `show_file` | Real | `scribe_desktop::open::show_file`: Explorer with the file selected ("Show file" in History). |

All twenty-one are real; three in a test copy only with `--hotkeys`, and two only in the installed copy.

### Switching over: the GitHub sign-in

`NativeHost::credential_service` follows the same installed-copy rule as the launch-at-startup entry (`sign_in_for`, tested in `host.rs`): the installed Scribe (this exe, run plainly, no data folder of its own, no proof) gets the plain identifier, the entry the Tauri app has always used; every other copy gets `<identifier>.native`.
So at the switch, a user who is signed in with today's app opens the native Scribe already signed in: the page reads the same entry, and its refresh token carries on.
Nothing is copied or asked.

Switch checklist for this entry (not built yet, to do at the switch):

- Delete the stale `<identifier>.native` entry a test copy may have left, once and best-effort, through the credential store's delete (never read, never copied over the plain one: that token belongs to a test copy, and the plain entry holds the user's real sign-in).
- Test it with a fake credential store: the plain entry is untouched, the `.native` one is gone, and a failed delete is only logged.
- Until the Tauri app is uninstalled, the two apps must not both run as the installed Scribe: GitHub's refresh tokens are single-use, so two apps refreshing one entry sign each other out.

## Known gaps

- **A data folder the user chose in an installed Scribe is not refused.**
  Settings can move future data to a custom folder (`settings.data_dir`, `data_hygiene::effective_data_dir`).
  That folder is known only from the installed app's database, and the shell does not open that database, not even to read it: opening a live SQLite file can create files beside it, and the installed app's data is exactly what this copy must not touch.
  So do not pass such a folder as `--data-dir`.
- **The GPU probe writes a file outside the data folder**: a moment of silence, `scribe-gpu-probe-<process id>.wav` in the system's temporary folder (`crates/scribe-core/src/gpu.rs`), deleted when the probe ends.
  The process id keeps it apart from the file of an installed Scribe that probes at the same moment.
- A test copy's notifications are sent under a name of its own and never as an installed Scribe, so on Windows they show as PowerShell's, without Scribe's name and icon.
  That is on purpose; the installed copy's go out as Scribe, but no real toast from it has been seen by a person (the installer scenarios check the identifier it sends as and the shortcut's, not the toast on a screen).
- **The backup at the switch is taken once.**
  A user who goes back to the Tauri app and then updates to the native one again gets no second backup (the state file and the native marker say so).
  A user whose only data is a pre-rebrand folder has no database at the first start, so nothing is backed up; the migration copies the old folder rather than moving it.
  If an attempt fails and the engine then starts, no later attempt is made: it would back up data the native app has already written.
- A settings search lands on the page and says which setting it went to, but does not scroll to the setting.
- History does not show the kept "Nothing heard" recording; "Transcribe anyway" is only on its notice (`docs/PARITY.md`).
- History's Notes tab has no "Sync to GitHub" yet, and its clips play through the shell's own player (`src/pages/history/player.rs`), since the engine plays only its cues.
- The main window remembers its place and size only while the shell runs, as today's (which hides its window and keeps it); a new start opens it at the size saved in Appearance, centered, as today.
- Ticking the tray's "Launch at startup" (or General's switch, the same `settings_store::set_launch_at_startup`) is refused in any copy that is not the installed Scribe, and the tick goes back.
  The installed copy's writes are tested on a fake registry only; nothing has run them on Windows.
  The re-read of Windows' Startup apps switch (tray hover, right button down, the window coming to the front) runs only in the installed copy, so in a test copy the tick is never re-read.
- The pill saves its position after a drag only.
  The Tauri pill also saves it after it moved itself to grow upward (Tauri reports those moves too), so the two can start a later run a few pixels apart.
- The pill has no hover tooltip ("Click to stop - drag to move"): a Slint window has none of its own. The words are the pill's accessible description instead.
- When the engine cannot copy a transcript, the Tauri pill writes the text with the web view's clipboard; this one logs the failure.
- While the tray menu is open, the UI thread is in the menu's own loop, so a dictation started then (a hotkey, `toggle`) shows the pill only once the menu closes; the dictation itself runs.
  Today's app was not checked for the same.
- Cargo builds `scribe-native.exe`; `installer/stage.ps1` stages it as `Scribe.exe` (the `mainBinaryName`, which the sign-in entry, the shortcuts and an update's restart name).
- The session watch is tested with fakes and on Linux only (`scribe-desktop`'s `start` tests, `tests/start_and_exit.rs`): no run has survived a real Restart Manager close.
  The start guard, safe mode, the launch update check and the setup hand-off run on a real Windows install in `.github/workflows/native-updater.yml` (`.github/scripts/updater/native.ps1`), which builds this shell with `--features test-updates`; `updater.yml` does the same for the Tauri app.
  An update that arrives during a dictation is not run on a real install for this shell.
- The start is healthy (the counter goes back to zero) once setup is done and the event loop has run once, where today's waits for the main window's page to ask the engine for the update state; a sign-in start with the window hidden counts in both.

## Showing an error on a page

Show every refused command (a `CommandError`) through `friendly_error::friendly_message` (`src/friendly_error.rs`), wherever today's page calls `commandErrorMessage`.
It gives the friendly text of the error's code (for the codes `FRIENDLY` lists), else the engine's message, else the code.
Do not write a page-local version or show `error.message` yourself, and do not copy the texts: they live once in `FRIENDLY`.
The tests fail when an engine error has neither a sentence there nor a message of its own, or when two codes share a sentence.
Where a page shows a raw message on purpose, say so in `docs/PARITY.md`.
Log the error's code, not its message.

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

CI runs the same tests with [cargo-nextest](https://nexte.st), `cargo nextest run --locked` in `native/`, and the doctests with `cargo test --doc`.
nextest runs tests of different files at the same time, each test in a process of its own, so a `static` lock does not keep two tests apart.
It cannot list a program with a `main` of its own (`harness = false`: `pill_resolution` and `transcribe_drop`), so those are left out in `native/.config/nextest.toml` and run with `cargo test` in a step of their own; a new one needs both (`.github/scripts/nextest-config.test.mjs` checks it).
A test that uses something the machine has once (the clipboard, the focus, a real hotkey, the sound system, the screen's resolution, a fixed port, a file outside its own temporary folder), or that asserts on a second or two of real time, needs an entry in `native/.config/nextest.toml`.
Put such a test in `native/tests/`: the names in that file are checked against the programs there, and any other name is refused.
Nothing is retried: a test that fails now and then gets its cause fixed.

The tests run headless: the data folder rule, the built program's refusal, the host, the window on Slint's testing platform, and a start-up of the real engine in a temporary folder (`tests/startup.rs`), with no microphone and no model download.

Windows-only code (`src/win.rs` and the Windows halves of `scribe-desktop` and the engine) compiles only on Windows.
The "Native shell (Windows)" job (`.github/workflows/native-proofs.yml`) checks the lock, formatting and clippy and runs the tests; the "Native shell, release build and smoke (Windows)" job builds the release exe once and runs it on the runner with `scripts/smoke.ps1`.

To build for Windows from WSL, the target folder must be on the Windows drive:

```
cargo.exe build --release --locked --manifest-path <\\wsl.localhost\...\native\Cargo.toml> --target-dir <C:\...\target>
```

Never start the built exe on the owner's desktop outside a hands-off window.

## The Windows proofs

Stage 1c (`docs/NATIVE-PHASE3.md`) proves on a hosted Windows runner what the Slint trial left open.
The workflow is `.github/workflows/native-proofs.yml`, "Native proofs (Windows)"; Dictation is Stage 2's, Frame Stage 3's and Pages Stage 4's.
Which of them a run has is under "How the native checks run" below.
The release exe is built once, by the "Native shell, release build and smoke (Windows)" job, and every proof below except Dictation downloads it (the `native-release` artifact).
Only the nightly run, and one started by hand without `quick`, builds it as a release does.
Every other run uses the quick build, without link-time optimization, which takes most of a release build's time: the same code, but not the size, speed and memory of the exe users get.

- **Window** runs `scripts/proofs.ps1` on the proof screen with real synthesized keys and mouse (SendInput), reading the window back through UI Automation: keyboard reach of the list, text entry in the editor, the window at 100, 125, 150 and 200 percent, a change of scale while it is open, and memory with the window never opened, open and closed.
  It writes `report.json`, pictures and the accessibility tree as the `native-proofs-window` artifact, and fails when a check fails.
  It then draws every update screen in a real window (`scribe-update-proof`), the `native-proofs-update-windows` artifact.
- **Dictation** builds the release exe with the test-only audio input (`--features e2e-audio`, as the Windows end-to-end job builds the Tauri app), puts the CPU build of whisper.cpp beside it and the default speech model in `SCRIBE_MODEL_DIR`, and runs `scripts/dictation.ps1`: the shell starts as at sign-in, the tray icon and its menu are read through Windows and UI Automation, dictations run from a second launch's `toggle` and from the tray menu with a WAV clip in place of the microphone, the pill is watched, clicked, copied from and dragged with real mouse input while a stand-in app (`app/e2e/windows/target.ps1`) keeps the focus and receives the pasted words, the marks of all-day listening are shown with made-up states (`--show-listening=paused`, which only this test build knows) on the screen, the tray icon and its menu, clicked, dragged and hidden under a full-screen app, each of its questions stands on its card, answered by a click while the window in front never changes, and the shell's memory is sampled at idle, while the pill animates, and idle again after.
  It also clicks Copy audio in History and reads the real clipboard back: the file list, the "Preferred DropEffect", the file's bytes, a paste by Explorer, and the same file still there after the next dictation's paste.
  It writes `report.json`, pictures of the pill, the tray icon and its menu, the pill's accessibility tree and the logs as the `native-proofs-dictation` artifact, and fails when a check fails.
  The icon is found where a person finds it: on the taskbar, or under "Show Hidden Icons", which the run opens with a click (Windows puts a new app's icon there, and reports that arrow's place for it, so `Shell_NotifyIconGetRect` cannot be clicked on).
  It is right-clicked there and the menu's items are clicked; the menu is read through Windows (`MN_GETHMENU`).
  Only when the taskbar shows no button for the icon is the menu opened with the message Windows sends the icon's window for a right click, and the report says so; the first menu check accepts only a real right-click.

- **Frame** runs `scripts/frame.ps1` on the main window with real keys and mouse, read back through UI Automation and the screen: the title bar (drag, double click, minimize, maximize, the close button's hover, a resize from the edge), every sidebar entry by keyboard and by mouse, the settings search, the dialogs, closing to the tray with the memory before, open and after, reopening where and how it was, a window last on a monitor that is gone, a start that takes no focus, 100, 125 and 150 percent, and High Contrast.
  It writes `report.json`, pictures, accessibility trees and logs as the `native-proofs-frame` artifact, and fails when a check fails.

- **Memory over round trips** ("Native proofs, memory over round trips (Windows)") runs `scripts/round_trips.ps1`: 40 round trips across every page, each page opened by proof request (`page <label>`) with no UI Automation client on the window, sampling the private working set, the commit and the Rust heap (the `heap` request, `src/heap.rs`) every 5 trips, then the window closed.
  It fails when the private working set, the commit or the Rust heap grows more than its measured limit from trip 10 to trip 40, or the closed window keeps more than 8 MB.
  With `-Reader`, a second shell makes the same trips with one UI Automation walk each trip, which keeps the accessibility tree built as a screen reader does; that series' memory is report only.
  It runs nightly and by hand only, always both passes: its limits are for the exe a release ships, which no other run builds.
  Each sample also counts the font files mapped into the shell, one view per blob Slint's font cache keeps.
  The artifact is `native-proofs-round-trips`.

- **Pages** run `scripts/<page>.ps1` on each page with real keys and mouse on its fixture engine; for History: every behavior of today's page, every control reached by Tab and in view, 5,000 entries timed with the window answering Windows throughout, and memory with the page open, left and closed.
  Several pages share a machine, and the job's name says which ("Native proofs, pages home, words (Windows)", or "Native proofs, history page (Windows)" for one alone).
  `scripts/pages.ps1` runs them one after the other, each in a process of its own with a limit of 20 minutes.
  The script's own limit (`-LimitSeconds`) is three minutes shorter, a little more than the longest check takes, so a slow page still writes its report.
  A page that fails or hangs does not keep the next one from running, and each page that failed has an error of its own on the run's page, with its failed checks.
  `report.json`, pictures, accessibility trees and logs are in a folder per page in the `native-proofs-pages-<n>` artifact.

How the app looks is checked by golden pictures alone, drawn headless in bundled fonts: each page's in the shell job (`tests/<page>_pictures.rs`, one scene also at 125 and 150 percent) and the kit's in the gallery job.
No check compares the native app with the Tauri app; the ones that did are described in `docs/NATIVE-PHASE3.md`, "The comparisons ended".

The proof screen's keyboard path is also tested headless on every platform (`tests/proof.rs`).
`tests/proof_picture.rs` writes a picture of the screen from the real backend; it needs a display, so it is ignored unless asked for, and on Linux it runs on a virtual display (`xvfb-run`), never on a desktop someone is using.

To have the open proof window told its scale changed, as a move to another monitor tells it, write the new DPI (`144` for 150%) to `proof-dpi.txt` in the data folder; the window reads and deletes the file.

## How the native checks run, and how to add a page's checks

GitHub gives the account 20 machines at a time for all its projects, so a run has only the jobs its change needs, and nothing a pull request proved is proved again after the merge.
A `changes` job (`.github/scripts/native-ci.mjs`, tested by `native-ci.test.mjs`) reads the event and the changed files and lists the run's jobs.

| Job | Draft pull request | Ready pull request | Push to main | Nightly |
| --- | --- | --- | --- | --- |
| Native shell: lock, formatting, clippy, tests, the pages' golden pictures, the no-Tauri check | yes | yes | yes | yes |
| The kit's golden pictures | yes | yes | yes | yes |
| Release build and smoke | no | yes, the quick build | no | yes |
| Pages, Stage 6 | no | for the pages it changes; for every page on a shared change | no | yes, every page |
| Window, Frame | no | on a shared change | no | yes |
| Dictation, End to end | no | on a shared change, and on one to `crates/` | no | yes |
| Memory over round trips | no | no | no | yes |
| Native installer (its own workflow) | no | when its `paths` change | no | no |
| Native updater (its own workflow) | no | when its `paths` change | when its `paths` change, a shorter list | yes, in a run of its own |

A push to main that came from no pull request has the jobs of a ready one with a shared change instead.
A run started by hand has the nightly run's jobs, and the installer and the updater can be started by hand too.

By what a pull request changes:

- **Only documents no code reads:** nothing runs, neither the native jobs nor the app's.
  The list is `DOCUMENTS` in `native-ci.mjs`: `README.md`, `FAQ.md`, `AGENTS.md`, `RELEASING.md` and `SECURITY.md` at the root, this file, and the Markdown under `docs/`.
  `CHANGELOG.md` and `docs/MICROPHONE-OFF.md` are not on it, because code compiles them in, and neither are the pictures under `docs/media/slint/`.
  The web demo's workflow still runs for this file: it goes by path, and its path is all of `native/`.
- **A page's own files:** that page's proof, and Stage 6 for that page.
  They are `ui/pages/<page>.slint` or `ui/pages/<page>/`, `src/pages/<page>.rs` or `src/pages/<page>/`, `src/bin/scribe-<page>-*.rs`, `tests/<page>.rs`, `tests/<page>_*.rs`, `tests/<page>-*/` (its golden pictures) and `scripts/<page>.ps1`.
  They may come with the lines that wire a page in, and still run only that page: the registration files (`REGISTRATION_FILES` in `native-ci.mjs`: `ui/pages/host.slint`, `ui/shell.slint`, `src/pages.rs`, `src/window.rs`, `gallery/web/icons.mjs`), and new names under `NATIVE_PAGES` with nothing else in the workflow changed.
  The rule is by path, not by what the lines say: the registration files are trusted to hold only a page's wiring when a page's own files come with them.
- **A shared change:** every proof but the memory one, every page included.
  Shared is anything else under `native/` (the kit, its icons included, the frame, `src/` outside one page, the Cargo files, `scripts/proof-kit.ps1`, the rest of the gallery), the registration files without a page's own files beside them, a name removed from `NATIVE_PAGES`, any other change to the workflow, `native-ci.mjs`, and the end-to-end runner and its fixtures (`NATIVE_READS`).
  A kit change can alter every page, the frame and the pill; put the kit changes a page needs in a pull request of their own, landed first, and the page's pull request then runs only its page.
  The `changes` job's log says which files made everything run.
- **The speech engine** (`crates/`, its Markdown aside): the two proofs on the real engine, Dictation and End to end, beside what the rules above add.
- **Anything else** (`app/`, other Markdown under `native/`, and `native/web-demo/`, which `web-demo.yml` builds and tests): no proof in a real window.

When GitHub gives no list of the changed files, or one shorter than its own count of them, everything counts as changed.

By the run:

- **A push to main** proves nothing again that the pull request it came from proved.
  It has the shell's job and the kit's, which save the caches every pull request starts from, and its "Native checks" passes only when the newest "Native checks" on that pull request passed.
  A merge can come before that one has ended (release-kit merges a release's pull request once the required checks pass), so main's waits for it, up to an hour.
  A commit that came from no pull request was proved by nobody, so its run has every proof but the memory one, unless nothing native changed.
  So a green "Native checks" on a commit of main says that its proofs passed, on the pull request or on main.
  A red one that names the pull request means that they did not pass there: fix the fault, or run the proofs on main by hand with `gh workflow run native-proofs.yml -R n8watkins/scribe --ref main -f quick=true`.
  If the pull request's check passes later (its failed jobs run again, or a newer round of it ends), run main's failed job again.
  A later run on main never cancels an earlier one.
- **An update that merges by itself** (`auto-merge.yml`) does not wait for its proofs, because GitHub does not require them, and it starts no run on main, because GitHub starts none for a merge made with a workflow's token.
  The nightly run is what proves it.
- **The nightly run** is due at 08:41 UTC on main, but GitHub may start a scheduled run hours late.
  It does everything, on the exe as a release builds it.
  Only it, and a run by hand, has the memory proof and the two long repeats: the memory job's second pass (`round_trips.ps1 -Reader`) and the High Contrast round on every page (`stage6.ps1 -ContrastEveryPage`).
  On other runs the High Contrast round is on one page: History, which has the most kinds of controls, or, on a pull request for other pages only, the first of those.
  Stage 6's report lists every page left out as "nightly", left to the nightly run, never as passed.
  Both jobs then read their own report, and "Native checks" fails the run when either report does not show that its repeat ran (`native-ci.mjs extra`, `NIGHTLY_EXTRAS`).
  "Native updater" has a nightly run of its own, due at 10:13 UTC.
- **What only the nightly run finds:** a fault in the window, the frame, a page or Stage 6 that comes from `crates/` alone; one that a page's own change causes elsewhere; one in an update that merged by itself; one in the memory or the speed of the optimized exe; and two pull requests that pass alone and break something together.
  No workflow opens an issue when it is red.
  So look at the newest nightly run before a beta or a release (`docs/BETA.md`): neither runs any of these proofs itself.
- **By hand**, on any branch, drafts included: `gh workflow run native-proofs.yml -R n8watkins/scribe --ref <branch>` does what the nightly run does.
  Use it to try a fix for a nightly failure before the fix lands.
  With `-f quick=true` it does what a ready pull request with a shared change does.
- **A draft pull request** has the shell's job and the kit's only; the rest runs once it is marked ready for review, and on every push after that.
  The other heavy workflows (Native installer, Native updater, Windows end-to-end, Updater, Installer upgrade) skip drafts too.
  Open a pull request as a draft while work is in progress, and mark it ready when you want the full checks.

"Native checks" is the one result to read for all these jobs.
It fails when a job on the run's list failed, was cancelled or did not run.
A draft's is called "Native checks (draft, no proofs)", so a pull request that was a draft until now has no passed "Native checks" before its proofs have ended.
One against another branch than main is called "Native checks (not against main)", because it looks only at what the pull request adds to that branch.
Pointing such a pull request at main starts no new round, so close and reopen it then.
A round canceled before it knew its jobs leaves "Native checks (canceled)".
On a pull request that is ready for review it also fails when its proofs, or a job of another workflow that skips drafts, were left out as a draft's, because GitHub shows a skipped job as passed.
That happens when a push lands seconds after "Ready for review": its event still says draft, and its run replaces the ready one (#364 was all green that way, without one proof in a real window).
The native workflows therefore ask GitHub whether the pull request is still a draft, and the message says what to run again.
It does not say whether "Native installer" and "Native updater" passed, which are checks of their own.
GitHub waits for none of the three before a merge (main requires only the commit message check and four jobs of `ci.yml`), so wait yourself for each of them that ran.

In CI (`ci.yml`), a pull request that changes only `native/`, the native workflow and the native documents skips the app's jobs (a skipped job passes its required check); the Rust audit still runs when `native/Cargo.lock` changes.

Rust caches are one per system, `shared-key: native`, saved from main only (by the shell job on Windows, which on main also builds the release profile into it, and by the kit job on Linux), so a new pull request starts warm.
The quick build has a cache of its own, `shared-key: native-fast`, because the two `CARGO_PROFILE_RELEASE_*` values that make it quick are part of a cache's key.
"Native updater" saves it on main, after a Rust update by its nightly run at the latest; "Native installer" and the quick builds here only read it, so all three workflows must set the same values (`native-ci.test.mjs` compares them).

Two workflows of their own install the app: "Native installer" (`native-installer.yml`) and "Native updater" (`native-updater.yml`).
Both use the quick build, and only the app, not the proof programs.
So the installer job proves the setup and the MSI, the move from the old releases and the first start, but not the optimization users get.
That is proved by the `bridge` job of `release.yml`, which `beta.yml` runs too: it installs the exact release candidate, fully optimized, over the old releases before anything is published (a beta has no MSI, so the MSI part is only in a stable release).

To add a page's checks (one page per pull request):

1. Add the page's name on its own line under `NATIVE_PAGES` at the top of `native-proofs.yml`; that is the only change to the workflow (any other change to it runs everything).
2. Name the page's files as above, so a change to them runs only this page; wire it in through the registration files only, and land any kit, frame or Cargo change it needs in an earlier pull request of its own.
3. `scripts/<page>.ps1` takes `-Exe`, `-Out` and `-LimitSeconds`, as `history.ps1` does.
   Write it with the helpers in "Helpers every page proof uses" below (`Check-All`, `Tab-To`, `Wait-Shown`), not copies of them.
4. `tests/<page>_pictures.rs` holds the page's golden pictures: its scenes at 100 percent, and one scene that shows most of the page at 125 percent (1120 x 760 logical px) and 150 percent (960 x 660), as `words_pictures.rs` does.
5. Before writing `scripts/<page>.ps1`, read the next section, and before asking for review, its checklist.

## What Windows does differently (read before writing a page's proof)

The first seven page lanes (#232 Appearance, #233 Microphone, #234 Dictation, #235 General, #236 About, #237 Your data, #238 Words) each failed their Windows proof at least once on something the headless tests cannot see.
Each lesson below says what the CI log showed, why, and the fix to copy.
A place is given as `file:line` on the lane's branch at the commit named; once a lane merges, the same code is on main a few lines away.
Lessons 6 to 10, 20 to 24 and 27 came from comparing a page with the Tauri app (the "look"), which ended (`docs/NATIVE-PHASE3.md`, "The comparisons ended").
They stay as history, with their numbers, because the scripts cite lessons by number; the helpers and files they name (`Compare-Boxes`, `Box-Check`, `Today-Pictures`, `Not-Compared`, `frame-capture.mjs`, `today-baseline.ps1`, `look-gate.ps1`) are gone.

### Helpers every page proof uses

The fixes below that every page needs are helpers now; call them instead of copying a lane's code.
`scripts/proof-kit.ps1` has them, after "helpers every page proof uses", and `scripts/proof-kit.selftest.ps1` proves the ones that need no window in the shell job, as `scripts/pages.selftest.ps1` does for `scripts/pages.ps1`.

- `Named-Text <text>`: the text with each `\uXXXX` escape (backslash, u, four hex digits) turned into its character, so a script names "Export" and an ellipsis in ASCII (lesson 1).
- `Tab-To $h <name>`, `ShiftTab-To $h <name>` and `Tab-Path $h <count>`: one key at a time with the focus read between; they give every stop, and `Tab-To` throws with the whole path when it never gets there (lesson 13).
- `Wait-Shown $h { param($w) [bool](<test>) } <what> [seconds]`: `$true` once what a change shows is there, within 10 seconds by default, else `$false` (lesson 19).
  The test must give exactly one bool; an exception counts as not yet and the last one is logged, and when every attempt threw, it is thrown.
- `Check-All <id> <title> ([ordered]@{ <fact> = <bool or @(bool, string)> }) [context] [proof]`: the evidence and the verdict from the same facts, so nothing is shown and not counted (lesson 5).
- `Request <line>` hands the shell one `--frame-proof` request through `Request-Write` (written beside `frame-request.txt` and moved in) and waits on `Request-Taken` (`File.Exists`, never `Test-Path`) until the shell has taken it (lesson 26).
- `Live-Named $h <name>`, `Uia-Elements $h` and `Live-Heard $h { <action> }`: what a screen reader reads that the managed client cannot, through UI Automation's COM client: an element's live setting (off, polite, assertive), every element's heading level and FullDescription (where `accessible-description` lands, lesson 3), and the LiveRegionChanged events heard while the action ran, as Narrator hears them.
- `Mouse-Away` parks the pointer where it hovers nothing, and `frame.ps1`'s `Steady-Edges` looks at an edge mismatch twice (lesson 25).

Every parameter and local in these helpers starts with `pk`: PowerShell's names have no case and a script block runs in the scope of the helper that calls it, so a block reading `$Out` or `$h` gets the page's.
Call the helpers by position.
Do not define a function with one of these names in a page script: it replaces the helper for that page (General's branch has its own `Tab-To`, which first presses Ctrl+K and Escape and gives the focused element, not the path).

### Windows PowerShell 5

**1. A non-ASCII character in a script (Your data).**
- Symptom: `FAIL K names: missing: Exportâ€¦, Choose backupâ€¦`, and a Tab-order loop that never meets its last stop and runs on into the frame (run 48186224233).
- Cause: the runner's `powershell.exe` is Windows PowerShell 5.1, which reads a `.ps1` without a byte order mark in the system code page, so a UTF-8 "…" becomes three other characters.
- Fix: keep every script ASCII, comments included, and build the character: `$EXPORT = "Export" + [char]0x2026` (`your_data.ps1:76`, c4765c1).

**2. Variable names have no case (Dictation).**
- Symptom: none; the box check passed while comparing nothing, and only a review found it.
- Cause: the script's `$BOXES` list and `Run-Look`'s `$boxes` results are one variable in PowerShell, and a function sees its callers' variables (`proof-kit.ps1` warns about this above `$KEYS`).
- Fix: name script-wide lists so no local can match them (`$BOX_NAMES`), and put the number compared in the verdict: `$compared -eq $BOX_COUNT` (`dictation_page.ps1:270` and `:356`, c5333ae).

### UI Automation

**3. A Slint accessible description is not in HelpText.**
- Symptom: `the Data row's description: ''` (Your data, run 48186224233), `More showed the rest: False` (Words, run 48166940587), `said as ''` (Dictation, run 48166525546).
- Cause: Slint's `accessible-description` reaches Windows as UI Automation's FullDescription, per the Dictation lane, and the managed client `proof-kit.ps1` loads (`System.Windows.Automation`) predates that property, so HelpText is empty and FullDescription cannot be read.
- Fix: prove the description headless (`accessible_description()` in `tests/<page>.rs`), and on Windows prove what a person sees change: the "More" link that was clicked is gone and the other stays (`words.ps1:183`, 9b4c06f), or a picture of the opened text (`microphone.ps1:279`, 02c988b).

**4. A chosen tab is read as selected, not checked (Dictation).**
- Symptom: `Insert at cursor chosen: False` while the click had saved the choice (run 48166525546).
- Cause: UI Automation reads a tab item's chosen state through SelectionItem, and `accessible-checked` alone sets the Toggle state.
- Fix: `accessible-item-selectable: true; accessible-item-selected: self.on;` beside `accessible-checked` (`ui/kit/choices.slint:234`, c5333ae), with `accessible_item_selected()` in the headless test.

**5. A fact in the evidence that is not in the verdict (Appearance).**
- Symptom: none; "Keep the current size" being off at a preset was written in the evidence and the check passed whatever it said, until review.
- Cause: `Check` prints whatever string it is given; only the `Verdict` expression decides.
- Fix: every value named in the evidence is in the `Verdict` expression, or the evidence says why not (`appearance.ps1:226`, 9174414); read a disabled control through `.Current.IsEnabled` (`appearance.ps1:220`).

### Slint on a real display

**6. Elements scrolled out of view are not in the tree.**
- Symptom: `unmeasured: ... pill row 2` (Appearance, run 48185689263) and `not measured: row Auto-stop pause (ms), row Split on pause, ...` (Microphone, run 48187181093).
- Cause: Slint leaves what a scroll area hides out of the accessibility tree the native boxes are read from, while Chromium measures every element.
- Fix: excuse a missing native box only when today's box lies below the window's bottom, `if (-not $nb2 -and $t -and ($t[1] + $t[3]) -gt $Height) { continue }` (`microphone.ps1:461`, 02c988b), and list excused boxes in the report; excusing by name (`appearance.ps1:340`) hides a box that should have been there.

**7. A 1 px border in whole logical pixels (Microphone, Dictation).**
- Symptom: `Segmented 0 -4.16/-0.50/-0.01/0.51` at 150% (Dictation, run 48187576616); Microphone's badge and disclosure the same way (02c988b).
- Cause: WebView2 draws a 1 CSS px border as one device pixel at 125% and 150%; `1px` in Slint is 1.25 or 1.5 device pixels, and each option adds its own.
- Fix: `Theme.hairline` for the border and in every size and padding that counts it: `padding: 3px + Theme.hairline`, `preferred-width: label.preferred-width + 16px + 2 * Theme.hairline` (`ui/kit/choices.slint:202` to `:228`, 16f4fc5).

**8. Baselines at 125% (About).**
- Symptom: `about-boxes-125: worst edge 1.13 device px (releases release 2)` (run 48166859870).
- Cause: Chromium rounds the font's ascent and descent in device pixels when two texts share a baseline, so at 125% the date sat 1.2 px lower than `Theme.css-baseline` puts it.
- Fix: compute the baseline at the device scale, `Baseline.of(size, line)` (`ui/pages/about.slint:124`, 3670ccf).

**9. An edge that is the text's own width (Microphone, Words).**
- Symptom: `worst edge 3.01 device px (advancedSummary)` at 150% (Words, run 48166940587).
- Cause: a `width: fit-content` summary ends where its text ends, and today's hinted Segoe UI draws the same words narrower as the scale grows (75.2, 74.1, 73.5 CSS px) while Slint's unhinted text keeps one width.
- Fix: compare left, top and bottom, report the right, and write which edges were compared: `$edges = if ($k -eq "advancedSummary") { @(0, 1, 3) } else { @(0, 1, 2, 3) }` with `compared = $edges` in the box's report (`words.ps1:405`, 9b4c06f; `microphone.ps1:479`), plus a line in `docs/PARITY.md`.

**10. Rows that wrap in the Compact window (Appearance).**
- Symptom: `appearance-boxes-custom-150: worst edge 26.02 device px`, every top under the custom fields 52 px apart (run 48166445718).
- Cause: at 960 x 660 the custom fields wrap onto a second row, and today's code chip wraps its text onto three lines (a fault of today's page), so everything below moves.
- Fix: compare a wrapped item's top only on the first row, `if ([math]::Abs($t[1] - $g.customFields[0][1]) -lt 0.5) { @(0, 1, 2) } else { @(0, 2) }` (`appearance.ps1:353`, d451a5a), excuse the edges below with the reason, and record today's fault in `docs/PARITY.md`.

**11. Look at the 150% picture yourself (Words, Your data).**
- Symptom: no check failed; the Compact picture lost the second line of a description ending in "More".
- Cause: the kit's `FlowText` drew a wrapped line ending in a link through `FlexboxLayout`, about 117 px down and out of sight.
- Fix: both lanes fixed `ui/kit/layout.slint` separately (Words fc3fa5a, Your data in #237); before a kit fix, search the open pull requests for the same file, and land a kit fix in a pull request of its own.

**12. One element per word in a long list (About).**
- Symptom: the About page's release notes took about 280 MB on Windows.
- Cause: the rich notes build one element per word, and the list built every release.
- Fix: build only the items in view (`ui/pages/about.slint`, e839382), and record the Tab-order difference in `docs/PARITY.md`.

### Keys and focus

**13. Keys sent in a burst (About).**
- Symptom: `Open Microphone: a click opened 'Microphone', 2 Tabs and Space 'About'` (run 48166859870).
- Cause: `Press "Tab" @() 3` sends the keys faster than the window moves its focus.
- Fix: one key at a time with `Focused` between, the path kept for the evidence, and the focused name asserted before the key that activates (`about.ps1:208`, 22be613 and 4ed12ed); `Tab-To` throws with every stop it went through (`general.ps1:119`, 740a341).

**14. In the General card, as in Chromium, a scroll area is a Tab stop only when nothing inside it takes the focus.**
- Symptom: `with an update on offer, Tab from Developer settings went Release notes, release, Install v0.20.0, Check for updates` (run 48196969728), where today's page goes `release`, Install.
- Cause: the notes box took a Tab stop whenever its notes scrolled; Chromium (checked in 148) makes a scrolling region a Tab stop only when it holds nothing focusable, so a box with a link in it is passed over and Tab goes to the link.
- Fix: the General card's `NotesBox` sets `stop-with-links: false`, so it is a stop only while its notes scroll and hold no link; the full-window update screen keeps the box as a stop, as it walks its own stops round (`native/ui/update/notes.slint`, 7d61455). With the box no stop, the keys a focused link leaves (the arrows, Page Up and Page Down, Home, End) reach a focus scope around the scroll area and scroll it, as Chromium scrolls a focused link's scrolling region; without that, the lines between the links could not be reached by keyboard (`native/tests/update_screens.rs`). Expect the order Chromium gives rather than the one the shell happened to give.

**15. After a key opened a page from About, keys do nothing on the next About (About, not solved).**
- Symptom: `2 Tabs went TabItem 'Setup' > TabItem 'Setup' and Enter opened 'About'` after Space (run 48197068257) and after Enter (runs 48208640016 and 48218186076) had opened a page from a Setup button; the first visit works.
- What is known: the app is the foreground window, Right on the open tab does not change it, and the picture shows About still open with no focus ring after the Tabs (48218186076), so the page did not change behind a stale UI Automation answer. A click still works. Not seen headless, where Slint's own focus is asserted on each button.
- Cause: see lesson 29. Moving the page change out of the key handler (d972c2c) did not help.

**16. Shift+Tab is never `Key.Backtab` on Windows (found in review of #241).**
- Symptom: a key handler that steps back on `Key.Backtab` passes headless and does nothing on Windows.
- Cause: winit on Windows sends Shift+Tab as `Key.Tab` with `modifiers.shift`, while the headless tests send `Key::Backtab`.
- Fix: accept both, `let back = event.text == Key.Backtab || event.modifiers.shift;` (`ui/pages/history.slint:591` on main), and in a headless test hold Shift (`"\u{10}"`) and then send Tab, as Windows does.

### Fixtures and timing

**17. A fixture scene set after the page opened (Microphone).**
- Symptom: `FAILED H failing: the check stopped: nothing to click` (run 48187181093).
- Cause: the page reads the fixture's state when it opens, so a request sent after `page Microphone` changes nothing on screen.
- Fix: send the scene's request first, then open the page, then wait for what the scene shows (`microphone.ps1:363`, 87e908c).

**18. A fixture that only records leaves the page busy (General).**
- Symptom: `Tab never reached 'Install v0.20.0'` (runs 48166531038 and 48189548609).
- Cause: the fixture update engine records an install and never moves on, so the button stays busy, disabled and out of the Tab order for the rest of that shell's run.
- Fix: press the one-way action last in each check, and run the next check in a fresh shell (`general.ps1:238` to `:258`, 529c13c).

**19. A count of calls without a "before" passes on an earlier check's call (Microphone).**
- Symptom: `choose-mouse: ... saved selectedMicId=usb: True; the line says it: False` (runs 48187181093 and 48197026094), then `saved selectedMicId=usb: False` once the count was fixed (run 48209043104).
- Cause: the "saved" half counted any `set selectedMicId=usb` in the journal, and the keyboard check before had made one; the click itself saved nothing, because the kit `DropDown`'s open list has an unfocused `FocusScope` over its rows that swallows the press (fixed in #234).
- Fix: count only the calls made after the action (`$before = Count-Calls ...`, then `Heard $call ($before + 1)`, `microphone.ps1:155`), and when the save is missing, look for the product fault before changing the check.

**20. The native fixture's data must be today's capture's (Appearance).**
- Symptom: the custom scene differed in about 18% of its pixels (run 48166445718).
- Cause: the native look used the default custom colors, today's capture the ones in `gallery/web/appearance-scenes.mjs`.
- Fix: a proof request that sets the same data before the page opens: `Request "appearance-custom #1a1410 ..."` (`appearance.ps1:290`, 4f757e4), which brought it to about 8%.

### Today's pictures (`frame-capture.mjs`, `today-baseline.ps1`)

**21. A reload drops the page's size (Your data).**
- Symptom: the "today's app's pictures" job found today's page at the window's own 960 x 660 after a reload (run 48166875636).
- Cause: `page.reload()` can drop the CDP `Emulation.setDeviceMetricsOverride`.
- Fix: one `reload(scenario, extraMock)` that asks for the size again, used by every scene loop (`frame-capture.mjs`).

**22. A page's capture block that can fail every page's baseline (Appearance, Words, About, Your data).**
- Symptom: the "today's app's pictures" job fails, and with it every page's look, for one page's capture error; each of the four lanes found it in review and fixed it separately.
- Cause: a page's block in `frame-capture.mjs` ran on every capture, with no flag and no `try`, so its exception ended the whole script.
- Fix: `await capturePage("<page>", <its flag>, fn)` (`gallery/web/capture-page.mjs`): only the page's own flag gates it, so a page captured at 125% passes its flag beside `--only-history`; a failure is tried once more, and a second one is written to `<page>/capture-failed.txt`, which the page's `-Look` reports through `Today-Pictures` and which keeps the baseline job from caching those pictures.
  The four lanes chose three file names (`capture-error.txt`, `error.txt`, `capture-failed.txt`) and About wrote none; `capture-failed.txt` is the one.

**23. No pictures of today's page at 125% (Appearance, Words, Your data).**
- Symptom: the 125% look fails with no pictures, or worse, passes with nothing compared.
- Cause: the 125% capture pictures History only (`--only-history`); General and About add themselves on their branches.
- Fix: return with a note only when the scale is 125 and there are no pictures; at 100% and 150% missing pictures or a failure file are a failed check (`your_data.ps1:286` to `:296`, af91a6e; `appearance.ps1:268`, 9174414).
  `words.ps1` does the same since #238, through proof-kit's `Today-Pictures`: a note only at 125% with no `words` folder, and at 100% and 150% a missing folder or geometry, or `capture-failed.txt`, fails the look check and every box check with the reason.

**24. Today's closed `details` still has boxes (Microphone).**
- Symptom: rows reported unmeasured in the default scene, where the Advanced section is closed.
- Cause: Chromium keeps zero-size boxes, or boxes under the summary, for a closed `details`' rows; the native page does not build them.
- Fix: skip today's boxes of zero width or height, and those below the summary in the closed scene (`microphone.ps1:464` to `:466`, 87e908c).

### The screen around the window

**25. Something passes over the window's edge for a moment (Frame, General).**
- Symptom: `frame-edges` failed on six white pixels at the maximized window's right edge, which the same state did not show minutes later (run 48223317283); in a General run, the "Show desktop" tooltip covered the maximized window's bottom-right corner.
- Cause: the pointer was parked on "Show desktop", at the screen's bottom-right corner, whose tooltip comes up over the window; other passing things (a notification's slide) show for a moment.
- Fix: `Mouse-Away` parks the pointer on the empty left part of the taskbar (360, 1056), which raises no tooltip and lies below every window's client area; and `Steady-Edges` (`frame.ps1`) looks again 1.5 s after an edge mismatch, keeps both pictures, writes a note when only the second look passes, and fails when both do.

### The request file

**26. "the run stopped: Access is denied" between two scenes (History, Your data).**
- Symptom: a page's whole run, or one scale of its look, stopped with `Access is denied at proof-kit.ps1:305 char:62`, the `Test-Path` in `Request`'s wait, with no check failed before it (run 48217455090, History at 125%; run 48253344167, Your data at 100%, the scene before `restore-replace`).
- Cause: the shell deletes `frame-request.txt` as soon as it has read it; for a moment the file is "delete pending", and Windows PowerShell's `Test-Path` throws "Access is denied" on a file in that state instead of answering. A race of a few microseconds per request, so it hits one run in many, on any page.
- Fix: `Request-Taken` asks `[IO.File]::Exists`, which never throws; `Request-Write` writes the line beside the file and moves it in, so the shell never reads a line half written, and answers `$false` while the old request's deletion is still pending, which `Request` waits out (as main's first fix, from the Dictation lane, did for the write). `proof-kit.selftest.ps1` holds a file in the delete-pending state and proves both answer without throwing.

### The gate

**27. A look that compared nothing passed (Words at 125%).**
- Symptom: Words' look at 125% wrote "no pictures of today's words page at 125%" and "0 checks", and the job passed: the gate in `native-proofs.yml` only failed checks that were there.
- Cause: a report with no check had nothing to fail, whether the page was not pictured at that scale on purpose or the look ran nothing.
- Fix: the gate is `scripts/look-gate.ps1` (`Look-Failures`), which fails a report with no check unless the page called `Not-Compared <why>` (proof-kit; `Today-Pictures` calls it at 125% for a page `today-baseline.ps1` does not capture there). A page captured at 125% passes `-pkAllScales` to `Today-Pictures`, so missing pictures fail. `proof-kit.selftest.ps1` proves both. Pages still not pictured at 125%: Appearance and Your data.

### A fixture's journal

**28. Two calls heard at once run together on one line (Microphone).**
- Symptom: `input` and `choose-keys` failed on calls the shell's log shows the fixture heard (`Heard "microphones"`, `set selectedMicId=default`), and `choose-mouse` on its save (run 48273472925).
- Cause: the page lists the devices on a thread of their own, so a device read and a save reach the fixture at the same moment; `writeln!` on a `File` writes the text and the line break separately, so the journal got `settingsmicrophones`.
- Fix: write each line in one `write_all`, one call at a time (`microphone/fixtures.rs` `write_journal`, test `calls_heard_at_once_on_two_threads_keep_a_line_each`); a fixture whose engine is called from more than one thread needs the same.

### Keys the runner holds back

**29. After a key opened an empty placeholder page, the keys sent next never reached the app (About).**
- Symptom: About's Setup check failed in nine runs (48197068257 to 48343051132), always at the same step.
  The first visit's Tab and Enter worked, and Enter opened the empty "Models & language" placeholder.
  From the next visit on, Tab moved nothing and Enter opened nothing, for the rest of the check (84 presses over 5 minutes in 48343051132).
  The app was the foreground window with the keyboard focus the whole time, and clicks still worked.
  The very next check's keys worked at once.
- What is known: the evidence ruled out FilterKeys, StickyKeys and ToggleKeys, a held modifier, a menu loop, mouse capture, a new process and Slint's own focus.
  A keyboard hook on the app's UI thread (`WH_KEYBOARD`, before winit) never counted one of those keys.
  A 1.5 s press did no better than a short one.
  The system key state read "up" in one run and "down" in two, so the logs cannot say where the key was lost.
  This is not a runner that drops keys now and then: it never hit the checks before and after it, or any other page's proof.
  No other proof presses Enter into an empty placeholder page and then goes on with keys; "Open General" by Enter, into a built page, does not cause it.
- Cause: not named. The keyboard Enter into the empty placeholder is ruled out as the trigger on its own: in run 48403732761 a Tab sent after that Enter arrived at once. That run's Setup check walked the built pages by keyboard first, and every key arrived with none sent again. Only the old order was ever seen to fail. That order went keyboard into the placeholder, then mouse into the Microphone and Hotkeys placeholders, then keys again. Which step of it held the keys back is not known.
- What the proof does now: the Setup check walks Hotkeys and Microphone (built pages) by keyboard before Models and language. It sends each key at most three times and counts it only when its effect shows (the focus moved, the page opened). The evidence says how many presses were sent again. A Tab after the placeholder visit is reported in a note, not judged. The three buttons are also pressed by mouse and by UI Automation's Invoke.
  The hook and the counters the earlier attempts added are gone.
  `focus-report` keeps the open page and Slint's focus, because UI Automation can lag behind a page change.

### Before asking for review

Two independent code reviews of the seven pages found these faults more than once; check each before marking the pull request ready.

- Saves and other queued actions outlive the page: a job holding only a `Weak` to the controller drops them when the page closes (Appearance 9174414, About 4ed12ed, Words 724f61d, Your data af91a6e).
  A confirmed delete also starts at once, never behind slow work, takes only what was there at the confirm, and is counted in `Outstanding` so that a quit waits for it (`tests/history_closing.rs`).
- No file dialog and no clipboard write on the UI thread or on the page's single job thread: a dialog gets a thread of its own, as today's `on_dialog_thread` (Your data af91a6e, Words 724f61d).
- Labels live once: no Rust label constant repeated as a Slint literal; pass it in, or keep it in one of the two.
- Every fact in a check's evidence is in its verdict (lesson 5).
- A pop-up that closes leaves no half-typed draft visible behind it (Appearance's palette, 9174414).
- Every control is reached by keyboard and has a name a person would say; no generated or empty accessible name.
- `Pressable` acts on a key's first press only: a held Space or Enter repeats, and a repeat reached the danger dialog the first press had opened (Your data af91a6e).
- A test never waits a fixed number of milliseconds for a background call; it waits for the expected state, with a timeout.
- A "does not do X" assertion is one the keys or clicks the test sent could actually have triggered; otherwise it proves nothing.

## Options

| Option | What it does |
|---|---|
| `--data-dir <folder>` | The folder this copy keeps everything in, which makes it a test copy. Required by every copy but the installed one (see "The installed copy, and every other copy"). |
| `--hotkeys` | A test copy registers the global hotkeys. The installed copy always does, with or without it. |
| `--updates` | A test copy's updater acts on this computer, as the Tauri app's does: the launch check and install, the six-hourly check, safe mode, the Updates card's Install, and starting an update's setup at exit; also the pre-rebrand migration, whose clean-up deletes the old folder. The installed copy always does all that, with or without it. See "What only the installed copy does". |
| `--exit-after-ms <n>` | Quits through the usual exit path after this long, for runs with nobody at the keyboard. Implies `--no-dialog`. |
| `--no-dialog` | Never shows a message box (a refusal is then on stderr and in the exit code only). |
| `--minimized` | The sign-in flag, as the Tauri app's: the window stays hidden, and the tray is all there is until the window is asked for. |
| `--frame-proof` | The main window also takes requests from `frame-request.txt` in the data folder (a theme, a size, a page, a dialog, an update state, a "What's new" card, a History scene and state; `window::REQUEST_FILE` lists them), for `scripts/frame.ps1` and `scripts/history.ps1`. Its update screens run on the fixture update engine (`update_view::fixtures::FixtureEngine`), never the network, which writes the commands it hears to `update-calls.txt`; its History page on the fixture History engine and player (`pages::history::fixtures`), never a real history, which write theirs to `history-calls.txt`. |
| `--unfinished-pages` | A test copy's sidebar also has the pages still being built (`nav::unfinished`: Timeline, under Use after History, and Listening, under Dictation setup after Microphone). The installed copy ignores it, and without it nothing opens such a page: no menu entry, search result, route or `page` request. |
| `--proof-screen` | The Stage 1c proof screen is this copy's window. Closing it destroys the window and leaves the shell running; `show` from a second launch opens it again; with `--minimized` it starts closed. |
| `toggle` and the other remote commands | Passed to the running copy of the same data folder, as with the Tauri app. |

Build-time settings: `SCRIBE_NATIVE_FLAVOR` (`dev` or `stable`) and `SCRIBE_NATIVE_VERSION` (a Dev build's own version).

No build feature decides where a copy runs: the installed copy, found at run time, runs in the installed Scribe's own folders (`src/this_copy.rs`, `src/data_folder.rs`, `docs/NATIVE-PHASE4.md`).
The native installer's files are in `installer/`: the hooks the native setup adds to today's (`hooks.nsh`), the staging for `tauri bundle` (`stage.ps1`) and the scenarios over the published releases (`bridge.ps1`).
`build-mcp.ps1` builds `scribe-mcp.exe`, the program assistants start, which ships beside `Scribe.exe`.
An assistant can keep it open during an update, so the setup (`hooks.nsh`) and the MSI (`scribe-mcp.wxs`) rename the running one to `scribe-mcp-old.exe` (or `-old-2` to `-old-5` while that name is in use) and write the new one beside it.
When another program holds that file, or any other the setup replaces, the setup waits up to 30 seconds and then fails with the old version whole (`docs/NATIVE-PHASE4.md`, "All of an update, or none of it").
The next install deletes the old ones that ended, and an uninstall stops and deletes them all; `assistant-scenarios.ps1` runs these cases on Windows.
