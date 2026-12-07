# Parity between the Windows native app and the Tauri app

Scribe has two user interfaces over one engine.
The Tauri app (`app/` web frontend, `app/src-tauri` shell) is what ships today on Windows, macOS and Linux.
The Windows native app (Slint, no webview) is the planned replacement on Windows only; macOS and Linux keep the Tauri app (`docs/NATIVE-PHASE2.md`, `README.md` "Where Scribe runs").
Behavior in the shared core (`crates/scribe-core`, `crates/scribe-desktop`) reaches both apps automatically once each shell calls it; anything marked "both UIs" or "one UI only" must be changed in both apps, or recorded here as a gap in the same pull request.
To update this table, edit the row in the same pull request as the change (add a row for a new feature, change the cells and Status for a changed one); the pull request template asks the question.

**State on main (2026-12-07): the native app's windows are not in this repository yet.**
The only Slint code is the fixture-driven trial `spikes/slint-trial` (pill, history list, editor, tray; never packaged, no Scribe backend).
"Scribe Dev" (`docs/DEV_BUILDS.md`, `app/src-tauri/tauri.dev-flavor.conf.json`) is the Tauri app on a separate update feed, so it is not the native UI.
So in the "Windows native" column, "Not built" means no native screen exists, "Trial only" means only the spike has it, and "Core ready" means the engine does the work and the native shell only has to call it.
Other documents cover parts of this and are not copied here: `docs/SETTINGS-MAP.md` (every setting and its effects), `docs/NATIVE-PHASE2.md` (which framework pieces move to `scribe-desktop` and when), `docs/CORE-SPLIT.md` (the engine and shell seams), `docs/MICROPHONE-OFF.md` (microphone-off messages), `docs/install/*.md` (per-OS behavior), `spikes/slint-trial/RESULTS.md` (what Slint can and cannot do).

Status words: **Same** (one implementation, or both sides verified alike), **Differs** (say how), **Missing native** or **Missing Tauri** (say which side lacks it), **N/A** (cannot apply, say why), **Unverified** (cannot tell from the code; Notes says what would settle it).
"Same" on a shared-core row means one implementation of the behavior; it does not claim the native shell wires it yet, which the Windows native column says.

| Feature | Windows native | Tauri (macOS, Linux, Windows stable) | Lives in | Status | Notes |
| --- | --- | --- | --- | --- | --- |
| Dictation pipeline (record, transcribe, filler, replacements, output, save) | Core ready | Works | Shared core | Same | `scribe-core/src/dictation.rs`, `dictation_worker.rs`; flow in `SETTINGS-MAP.md`. |
| Speech engines and model catalog, download, delete, keep-loaded | Core ready | Works | Shared core | Same | `model_manager.rs`, `whisper_server.rs`, `parakeet.rs`. Whisper cannot stay loaded on macOS and Linux (runs once per dictation); that is per OS, not per UI. |
| Live transcription, split on pause | Core ready | Works | Shared core | Same | `incremental.rs`. |
| Silence trim, auto-stop, minimum and hard-stop lengths | Core ready | Works | Shared core | Same | `audio.rs`, `settings.rs`. |
| Custom words (Whisper prompt, budget) | Core ready | Works | Shared core | Same | `prompt_budget.rs`; limit mirrored in `app/src/lib/promptBudget.ts`, a copy the native UI must also show. |
| Filler word removal | Core ready | Works | Shared core | Same | `filler.rs`. |
| Replacements file (`replacements.txt`, hot reload, skipped-line report) | Core ready | Works | Shared core | Same | `replacements_file.rs`, `text_replace.rs`. |
| History database, search, retention, combine | Core ready | Works | Shared core | Same | `db.rs`, `data_hygiene.rs`; screen is a separate row. |
| Notes (hold toggle key, tap Q), note retention | Core ready | Works on Windows; "Windows only" per install guides | Shared core | N/A | Chord is `cfg(windows)` in `scribe-core/src/hotkeys.rs`; `docs/install/macos.md` and `linux.md` say Windows only. The native app is Windows only, so no gap. |
| File transcription | Core ready | Works | Shared core | Same | `file_transcribe.rs`; screen is a separate row. |
| Export (Markdown, CSV, JSON) and import | Core ready | Works | Shared core | Same | `export.rs`, `import.rs`. |
| GitHub backup, sign-in, restore | Core ready | Works | Shared core | Same | `github_backup.rs`, `github_oauth.rs`, `note_sync.rs`. Opening the sign-in page needs the open-link piece below. |
| Local AI: transform selection, note analysis | Core ready | Works | Shared core | Same | `selection_transform.rs`, `note_analysis.rs`. |
| Start and stop sounds, error sound | Core ready | Works | Shared core | Same | `sounds.rs` (cpal, no webview needed). Hand-listening on Bluetooth and monitor speakers is untested per owner notes. |
| Microphone choice, fallback, record and play test | Core ready | Works | Shared core | Same | `audio.rs`, `test_audio.rs`; screen is a separate row. |
| Microphone-off detection, error cue, notification, event | Core ready | Works | Shared core | Same | `mic_check.rs`, `docs/MICROPHONE-OFF.md`. Muted and privacy-switch checks are Windows code (`platform/windows/mic_state.rs`), so on macOS and Linux only the Missing and Silent reasons are reachable: Unverified there, no native gap. |
| GPU acceleration probe and card choice | Core ready | Works on Windows only | Shared core | N/A | `gpu.rs` probe returns "not probed" off Windows (bundled whisper binaries are Windows only). |
| Paste, type out, copy, clipboard restore | Core ready | Works | Shared core | Same | `output.rs`, `platform/windows.rs`, `platform/windows/clipboard_loan.rs`. Elevated-app block is Windows logic in the core. |
| Paste permission prompts (macOS Accessibility, Wayland portal) | N/A | Works | One UI only (Tauri) | N/A | Native is Windows only, which needs no permission (`output.rs` line 971). Commands in `app/src-tauri/src/commands/output.rs`, UI in `OutputSettings.tsx`. |
| Linux X11 and Wayland insert, portal shortcuts, grant store | N/A | Works | Shared core | N/A | `platform/linux/*`; native app is not planned for Linux. |
| macOS paste and focus layer | N/A | Works | Shared core | N/A | `platform/macos.rs`; native app is not planned for macOS. |
| External state, status file, state server, CLI and MCP clients | Core ready | Works | Shared core | Same | `state_server.rs`, `status_file.rs`, `docs/integrations/dictation-state-contract.md`. |
| Self-test and diagnostics text | Core ready | Works | Shared core | Same | `self_test.rs`, `diagnostics.rs`; the Copy diagnostics button is in the About row. |
| Global hotkeys (register, press and release, conflicts) | Core ready | Works | Shared core | Same | `scribe-desktop/src/hotkeys.rs` and `hotkeys/windows.rs`, rules in `scribe-core/src/hotkeys.rs`. Tauri registers through `TauriHost`; native shell must supply its own host. |
| Hold-to-talk Ctrl+Win and modifier-only keys | Core ready | Windows only | Shared core | N/A | `cfg(windows)` in `scribe-core/src/hotkeys.rs`; guides say Windows only. |
| Linux Wayland GlobalShortcuts dialog and panel | N/A | Works | One UI only (Tauri) | N/A | `commands/hotkeys.rs` (`bind_portal_shortcuts`), `WaylandShortcuts.tsx`; Linux only. |
| One running copy, `Scribe toggle` and remote commands | Core ready | Works | Shared core | Same | `scribe-desktop/src/instance*.rs`, `remote_command.rs`; Tauri also focuses the main window on a second launch (`app/src-tauri/src/lib.rs`, `process_second_launch`). The native shell must do its own window focus. |
| Start at sign-in | Core ready | Works | Shared core | Same | `scribe-desktop/src/autostart.rs`, rules in `scribe-core/src/autostart.rs`. Settings toggle is a UI row below. |
| Notifications (toasts) | Core ready | Works | Shared core | Same | `scribe-desktop/src/notify.rs`; Tauri's webview also asks through a command (`app/src/lib/notifyOutside.ts`). |
| Open files and links | Core ready | Works | Shared core | Same | `scribe-desktop/src/open.rs`; Tauri webview opens only `https` links. |
| Log file | Core ready | Works | Shared core | Same | `scribe-desktop/src/logging.rs`. |
| Start-failure guard and safe mode | Core ready | Works | Shared core | Same | `scribe-desktop/src/start.rs`, `session.rs`. |
| Update check, download, verify, install (Windows) | Core ready; no screen | Works, with the plugin as fallback on stable | Shared core, plus UI | Differs | Engine in `scribe-core/src/updates.rs`. Tauri keeps `tauri-plugin-updater` as a fallback (`app/src-tauri/src/update_fallback.rs`), which the native app will not have. Installs from the MSI link to the release instead. |
| Update screens: panel in About, overlay, "What's new" banner | Not built | Works | One UI only (Tauri) | Missing native | `UpdatesPanel.tsx`, `UpdateOverlay.tsx`, `ReleaseNotes.tsx`. |
| Update on macOS and Linux | N/A | Manual download | Shared core | N/A | `manual_reason` returns `Platform` off Windows; README says so. |
| Moving a Tauri install onto the native app | Not built | N/A | Installer and updater | Unverified | Proven only in a spike (`spikes/bundle-bridge/RESULTS.md`); settle by a real update from a stable install to a Scribe Dev native build. |
| Main window shell: custom title bar, sidebar, 14 pages | Trial only (test rig, stock widgets) | Works | One UI only | Missing native | `app/src/App.tsx`, `lib/navigation.ts`; spike `ui/main.slint`. Owner wants the same look screen by screen. |
| Minimize to tray on close, saved window size | Not built | Works | One UI only | Missing native | `app/src-tauri/src/lib.rs` (CloseRequested), `window_size.rs`. |
| Home: status, current setup strip, fix links | Not built | Works | One UI only | Missing native | `views/Dashboard.tsx`, `components/SetupStrip.tsx`. |
| First run and onboarding | Not built | No wizard; Home prompts "Download a model" | One UI only | Missing native | Nothing separate exists on either side; the Home prompt is the whole first-run flow (`SETTINGS-MAP.md`). |
| History screen (search, date filter, sort, expand, combine, editor) | Trial only (2,000-row list, editor) | Works | One UI only | Missing native | `views/History.tsx`; spike `ui/main.slint`, `src/app.rs`. |
| Transcribe a file screen | Not built | Works | One UI only | Missing native | `views/Transcribe.tsx`. |
| Dictation page (recording, silence, live, GPU) | Not built | Works | One UI only | Missing native | `views/Audio.tsx`. |
| Words page (custom words, replacements, filler) | Not built | Works | One UI only | Missing native | `components/CustomWords.tsx`, `Replacements.tsx`, `views/Settings.tsx`. |
| Microphone page (device, record test, play test) | Not built | Works | One UI only | Missing native | `views/Audio.tsx`. |
| Models and language page | Not built | Works | One UI only | Missing native | `views/Models.tsx`. |
| Hotkeys page (rebind, press or release, conflicts) | Not built | Works | One UI only | Missing native | `views/Hotkeys.tsx`. |
| Local AI page | Not built | Works | One UI only | Missing native | `views/Settings.tsx`, `TransformSelectionPanel.tsx`. |
| GitHub backup and export page | Not built | Works | One UI only | Missing native | `views/Sync.tsx`. |
| Your data page (retention, clips, logs, window size, clear history) | Not built | Works | One UI only | Missing native | `views/DataPrivacy.tsx`. |
| Appearance (themes, custom colors) | Not built | Works | One UI only | Missing native | `views/Themes.tsx`, `lib/customTheme.ts`. |
| General settings (startup, tray, notifications, sounds, Open Scribe hides) | Not built | Works | One UI only | Missing native | `views/Settings.tsx`. |
| About, release history, Copy diagnostics | Not built | Works | One UI only | Missing native | `views/About.tsx`, `ReleaseNotes.tsx`, `CopyDiagnostics.tsx`. |
| Developer page (hotkeys, window resolution, production defaults) | Not built | Works when turned on | One UI only | Missing native | `views/Developer.tsx`; decide whether the native app needs it. |
| Floating pill (dot, bar, text; states; drag; position; colors; no focus) | Trial only (13 states, near pixel copy) | Works | One UI only | Differs | Today `app/src/PillApp.tsx`, `pill.css`; spike `ui/pill.slint`, `src/pill.rs`. Text anti-aliasing differs by up to 2% of pixels; wrapped text sits 1 px lower (`RESULTS.md`). Not wired to the engine, no settings. |
| Tray icon and menu (Start, Stop, Paste, Open Scribe, History, Settings, Launch at startup, Quit; status tooltip) | Trial only (tray icon, no real menu) | Works | One UI only | Missing native | `app/src-tauri/src/tray.rs`; spike `src/main.rs`. |
| Platform wording variants in copy | N/A | Works | One UI only (Tauri) | N/A | `app/src/lib/platform.ts` (`forPlatform`); native is Windows only. |
| Error messages shown to the user | Core ready for the text; no screens | Toasts and inline errors | Shared core text, UI display | Unverified | Codes and messages come from the core (`error.rs`, `MicOff`), but Tauri also writes some copy in the frontend (`components/feedback.tsx`, `lib/*`). Settle by listing every string in `app/src` that is not from a `CommandError` and checking the native text for each. |
| Accessibility: screen reader, input methods, keyboard use | Unverified | Works (browser engine) | One UI only | Unverified | Spike checklist says people have not tried these in Slint (`RESULTS.md`); settle by those hands-on checks on the real screens. |
| Memory use | About 2 MB idle, 7 to 11 MB with window (trial) | About 200 MB with the window open (`README.md`) | One UI only | Differs | Native is the reason for the port; trial figures are from `RESULTS.md`, not the real app. |
| Windows installer, MSI, SmartScreen notes | Not built | NSIS and MSI | Build | Differs | `docs/install/windows.md`; native packaging is only a spike (`spikes/bundle-bridge`). |

## Known gaps

These are the rows marked Differs, Missing native or Unverified.
No gap is fixed by the pull request that adds this file.

Missing native, all of the real native screens:

- Main window shell and the 14 pages (Home, History, Transcribe a file, Dictation, Words, Microphone, Models and language, Hotkeys, Local AI, GitHub backup, Your data, Appearance, General, About) and the opt-in Developer page.
- Minimize to tray on close and the saved window size.
- Tray menu (only the icon exists in the trial).
- Update screens (panel, overlay, "What's new").
- First-run flow (none on either side, so a decision, not a port).

Differs:

- Floating pill: close copy only in the trial, not connected to the engine.
- Updater: the native app has no plugin fallback.
- Memory (a goal, not a bug) and Windows installer packaging.

Unverified:

- Moving an installed Tauri copy onto the native app.
- Error messages: whether the Tauri frontend holds copy the core does not.
- Accessibility and input methods in Slint.
- Microphone-off reasons on macOS and Linux (Tauri only).
